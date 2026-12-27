mod models;
mod processor;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{delete, get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use tokio::sync::RwLock;

use crate::models::{
    EngineConfigPayload, HireStaffPayload, InjectOfferPayload, OfficeState, PublishResult,
    UpdateAutoSchedulePayload, UpdatePublishConfigPayload, UpdateStaffPayload,
};

const INDEX_HTML: &str = include_str!("../web/index.html");
const FIREBASE_CONFIG_JSON: &str = include_str!("../firebase-applet-config.json");
const OWNER_EMAIL: &str = "daehan2207@gmail.com";

#[derive(Clone)]
struct AppContext {
    office: Arc<RwLock<OfficeState>>,
    http: reqwest::Client,
    firebase_api_key: String,
    telegram_bot_token: Arc<RwLock<String>>,
    wp_app_password: Arc<RwLock<String>>,
    last_schedule_tick: Arc<RwLock<Option<Instant>>>,
    token_cache: Arc<RwLock<HashMap<String, (String, Instant)>>>,
}

#[derive(Deserialize)]
struct LookupResponse {
    users: Option<Vec<LookupUser>>,
}

#[derive(Deserialize)]
struct LookupUser {
    email: Option<String>,
    #[serde(rename = "emailVerified")]
    email_verified: Option<bool>,
}

#[tokio::main]
async fn main() {
    let cfg: serde_json::Value =
        serde_json::from_str(FIREBASE_CONFIG_JSON).expect("valid firebase-applet-config.json");
    let firebase_api_key = cfg["apiKey"]
        .as_str()
        .expect("apiKey in firebase-applet-config.json")
        .to_string();

    let tg_token = std::env::var("TELEGRAM_BOT_TOKEN").unwrap_or_default();
    let tg_chat = std::env::var("TELEGRAM_CHAT_ID").unwrap_or_default();
    let webhook_url = std::env::var("PUBLISH_WEBHOOK_URL").unwrap_or_default();

    let ctx = AppContext {
        office: Arc::new(RwLock::new(OfficeState::new(
            !tg_token.is_empty(),
            tg_chat,
            webhook_url,
        ))),
        http: reqwest::Client::new(),
        firebase_api_key,
        telegram_bot_token: Arc::new(RwLock::new(tg_token)),
        wp_app_password: Arc::new(RwLock::new(String::new())),
        last_schedule_tick: Arc::new(RwLock::new(None)),
        token_cache: Arc::new(RwLock::new(HashMap::new())),
    };

    // 백그라운드 비동기 AI 사무실 프로세서 루프
    let bg_ctx = ctx.clone();
    tokio::spawn(async move {
        loop {
            // 무인 스케줄러 체크
            let should_pull = {
                let guard = bg_ctx.office.read().await;
                if guard.running
                    && guard.auto_schedule.enabled
                    && guard.auto_schedule.published_today < guard.auto_schedule.daily_limit
                {
                    let last = bg_ctx.last_schedule_tick.read().await;
                    match *last {
                        None => true,
                        Some(inst) => {
                            inst.elapsed() >= Duration::from_secs(guard.auto_schedule.interval_minutes.max(1) * 60)
                        }
                    }
                } else {
                    false
                }
            };
            if should_pull {
                *bg_ctx.last_schedule_tick.write().await = Some(Instant::now());
                let _ = pull_next_offer_from_feed(&bg_ctx).await;
            }

            let (sleep_ms, published_id) = {
                let mut guard = bg_ctx.office.write().await;
                let pub_id = guard.tick();
                (guard.speed_ms, pub_id)
            };
            if let Some(camp_id) = published_id {
                dispatch_external_publish(&bg_ctx, &camp_id).await;
            }
            tokio::time::sleep(Duration::from_millis(sleep_ms.max(250))).await;
        }
    });

    let app = Router::new()
        .route("/", get(serve_index))
        .route("/health", get(|| async { StatusCode::OK }))
        .route("/api/firebase-config", get(serve_firebase_config))
        .route("/api/state", get(get_state))
        .route("/api/engine/toggle", post(toggle_engine))
        .route("/api/engine/config", post(update_engine_config))
        .route("/api/publish-config", post(update_publish_config))
        .route("/api/publish-test", post(test_publish))
        .route("/api/auto-schedule", post(update_auto_schedule))
        .route("/api/auto-schedule/run-now", post(run_auto_schedule_now))
        .route("/api/offers/inject", post(inject_offer))
        .route("/api/campaigns/:id/card.svg", get(get_campaign_card_svg))
        .route("/api/campaigns/:id/bundle.json", get(get_campaign_bundle))
        .route("/api/campaigns/:id/approve", post(approve_campaign))
        .route("/api/campaigns/:id/fix", post(fix_campaign))
        .route("/api/campaigns/:id/reject", post(reject_campaign))
        .route("/api/staff", post(hire_staff))
        .route("/api/staff/:id", patch(update_staff))
        .route("/api/logs", delete(clear_logs))
        .with_state(ctx);

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8080);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    println!("APEX CPA AI Office (Rust) running on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn dispatch_external_publish(ctx: &AppContext, camp_id: &str) {
    let (pub_cfg, camp_opt) = {
        let guard = ctx.office.read().await;
        let camp = guard.campaigns.iter().find(|c| c.id == camp_id).cloned();
        (guard.publish_config.clone(), camp)
    };
    let Some(camp) = camp_opt else { return };

    let mut results: Vec<PublishResult> = Vec::new();

    // 1. 텔레그램 채널 실발행
    if pub_cfg.telegram_enabled && !pub_cfg.telegram_chat_id.is_empty() {
        let token = ctx.telegram_bot_token.read().await.clone();
        if !token.is_empty() {
            let text = format!(
                "📢 <b>{}</b>\n\n{}\n\n👉 <a href=\"{}\">자세히 확인하기</a>\n<code>Sub-ID: {}</code>",
                camp.title, camp.copy_draft, camp.tracking_url, camp.sub_id
            );
            let url = format!("https://api.telegram.org/bot{}/sendMessage", token);
            let res = ctx
                .http
                .post(&url)
                .json(&serde_json::json!({
                    "chat_id": pub_cfg.telegram_chat_id,
                    "text": text,
                    "parse_mode": "HTML",
                    "disable_web_page_preview": false
                }))
                .send()
                .await;

            match res {
                Ok(r) if r.status().is_success() => {
                    results.push(PublishResult {
                        channel: "Telegram".to_string(),
                        success: true,
                        detail: format!("채널({}) 실제 메시지 발송 완료", pub_cfg.telegram_chat_id),
                    });
                }
                Ok(r) => {
                    let st = r.status();
                    let body_txt = r.text().await.unwrap_or_default();
                    let detail = serde_json::from_str::<serde_json::Value>(&body_txt)
                        .ok()
                        .and_then(|v| v["description"].as_str().map(String::from))
                        .unwrap_or_else(|| format!("HTTP {} 오류", st));
                    results.push(PublishResult {
                        channel: "Telegram".to_string(),
                        success: false,
                        detail: format!("텔레그램 오류: {}", detail),
                    });
                }
                Err(e) => {
                    results.push(PublishResult {
                        channel: "Telegram".to_string(),
                        success: false,
                        detail: format!("네트워크 오류: {}", e),
                    });
                }
            }
        }
    }

    // 2. 워드프레스(WordPress) 블로그 자동 포스팅
    if pub_cfg.wp_enabled && !pub_cfg.wp_site_url.is_empty() && !pub_cfg.wp_username.is_empty() {
        let wp_pass = ctx.wp_app_password.read().await.clone();
        if !wp_pass.is_empty() {
            let base = pub_cfg.wp_site_url.trim_end_matches('/');
            let endpoint = format!("{}/wp-json/wp/v2/posts", base);
            let html_content = format!(
                "<p><strong>[{}]</strong> {}</p><p>{}</p><p><a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\" style=\"display:inline-block;padding:12px 20px;background:#2563eb;color:#fff;border-radius:8px;text-decoration:none;font-weight:bold;\">핵심 조건 지금 확인하기 →</a></p><p><small>※ 본 포스팅은 제휴마케팅 활동의 일환으로 수수료를 제공받을 수 있습니다. (Sub-ID: {})</small></p>",
                camp.category, camp.title, camp.copy_draft, camp.tracking_url, camp.sub_id
            );
            let status_val = if pub_cfg.wp_post_status == "draft" { "draft" } else { "publish" };
            let res = ctx
                .http
                .post(&endpoint)
                .basic_auth(&pub_cfg.wp_username, Some(&wp_pass))
                .json(&serde_json::json!({
                    "title": format!("[{}] {} 핵심 정리", camp.category, camp.title),
                    "content": html_content,
                    "status": status_val
                }))
                .send()
                .await;

            match res {
                Ok(r) if r.status().is_success() => {
                    results.push(PublishResult {
                        channel: "WordPress".to_string(),
                        success: true,
                        detail: format!("워드프레스({}) 포스팅 완료 ({})", base, status_val),
                    });
                }
                Ok(r) => {
                    results.push(PublishResult {
                        channel: "WordPress".to_string(),
                        success: false,
                        detail: format!("워드프레스 HTTP {} 오류", r.status()),
                    });
                }
                Err(e) => {
                    results.push(PublishResult {
                        channel: "WordPress".to_string(),
                        success: false,
                        detail: format!("워드프레스 네트워크 오류: {}", e),
                    });
                }
            }
        }
    }

    // 3. 범용 Webhook (n8n / Make / PC 로컬 워커) 실발행
    if pub_cfg.webhook_enabled && !pub_cfg.webhook_url.is_empty() {
        let payload = serde_json::json!({
            "campaign_id": camp.id,
            "title": camp.title,
            "category": camp.category,
            "payout": camp.payout,
            "epc": camp.epc,
            "copy_draft": camp.copy_draft,
            "tracking_url": camp.tracking_url,
            "sub_id": camp.sub_id,
            "shortform_script": camp.media.shortform_script,
            "srt_subtitles": camp.media.srt_subtitles,
            "card_svg": processor::render_card_svg(&camp),
        });
        let res = ctx.http.post(&pub_cfg.webhook_url).json(&payload).send().await;
        match res {
            Ok(r) if r.status().is_success() => {
                results.push(PublishResult {
                    channel: "Webhook".to_string(),
                    success: true,
                    detail: format!("Webhook 전송 성공 (HTTP {})", r.status()),
                });
            }
            Ok(r) => {
                results.push(PublishResult {
                    channel: "Webhook".to_string(),
                    success: false,
                    detail: format!("Webhook HTTP {} 오류", r.status()),
                });
            }
            Err(e) => {
                results.push(PublishResult {
                    channel: "Webhook".to_string(),
                    success: false,
                    detail: format!("Webhook 오류: {}", e),
                });
            }
        }
    }

    if !results.is_empty() {
        let mut guard = ctx.office.write().await;
        for r in &results {
            if r.success {
                guard.stats.external_sent += 1;
                guard.push_log(
                    "윤검수(실발행)",
                    format!("📡 {} → [{}] {}", camp.id, r.channel, r.detail),
                    "success",
                );
            } else {
                guard.push_log(
                    "윤검수(실발행)",
                    format!("⚠️ {} → [{}] 실패: {}", camp.id, r.channel, r.detail),
                    "error",
                );
            }
        }
        if let Some(c) = guard.campaigns.iter_mut().find(|x| x.id == camp_id) {
            c.publish_results.extend(results);
        }
    }
}

async fn verify_owner(ctx: &AppContext, headers: &HeaderMap) -> Result<String, StatusCode> {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;

    let token = auth
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or(StatusCode::UNAUTHORIZED)?;

    {
        let cache = ctx.token_cache.read().await;
        if let Some((email, exp)) = cache.get(token) {
            if Instant::now() < *exp {
                if email.eq_ignore_ascii_case(OWNER_EMAIL) {
                    return Ok(email.clone());
                } else {
                    return Err(StatusCode::FORBIDDEN);
                }
            }
        }
    }

    let url = format!(
        "https://identitytoolkit.googleapis.com/v1/accounts:lookup?key={}",
        ctx.firebase_api_key
    );
    let resp = ctx
        .http
        .post(&url)
        .json(&serde_json::json!({ "idToken": token }))
        .send()
        .await
        .map_err(|_| StatusCode::UNAUTHORIZED)?;

    if !resp.status().is_success() {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let data: LookupResponse = resp.json().await.map_err(|_| StatusCode::UNAUTHORIZED)?;
    let user = data
        .users
        .and_then(|mut u| u.pop())
        .ok_or(StatusCode::UNAUTHORIZED)?;

    let email = user.email.ok_or(StatusCode::UNAUTHORIZED)?;
    let verified = user.email_verified.unwrap_or(false);
    if !verified {
        return Err(StatusCode::FORBIDDEN);
    }

    {
        let mut cache = ctx.token_cache.write().await;
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(
            token.to_string(),
            (email.clone(), Instant::now() + Duration::from_secs(60)),
        );
    }

    if !email.eq_ignore_ascii_case(OWNER_EMAIL) {
        return Err(StatusCode::FORBIDDEN);
    }

    Ok(email)
}

async fn serve_index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn serve_firebase_config() -> impl IntoResponse {
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        FIREBASE_CONFIG_JSON,
    )
}

async fn get_state(State(ctx): State<AppContext>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let guard = ctx.office.read().await;
    Json(guard.clone()).into_response()
}

async fn get_campaign_card_svg(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let guard = ctx.office.read().await;
    if let Some(camp) = guard.campaigns.iter().find(|c| c.id == id) {
        let svg = processor::render_card_svg(camp);
        ([(axum::http::header::CONTENT_TYPE, "image/svg+xml")], svg).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn get_campaign_bundle(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let guard = ctx.office.read().await;
    if let Some(camp) = guard.campaigns.iter().find(|c| c.id == id) {
        let bundle = serde_json::json!({
            "campaign_id": camp.id,
            "title": camp.title,
            "category": camp.category,
            "payout": camp.payout,
            "epc": camp.epc,
            "copy_draft": camp.copy_draft,
            "tracking_url": camp.tracking_url,
            "sub_id": camp.sub_id,
            "shortform_script": camp.media.shortform_script,
            "srt_subtitles": camp.media.srt_subtitles,
            "card_svg": processor::render_card_svg(camp),
        });
        Json(bundle).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn toggle_engine(State(ctx): State<AppContext>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    guard.running = !guard.running;
    let msg = if guard.running {
        "사무실 자동화 프로세서를 재가동합니다."
    } else {
        "사무실 자동화 프로세서를 일시정지했습니다."
    };
    let tone = if guard.running { "info" } else { "warn" };
    guard.push_log("한대표(CEO)", msg, tone);
    Json(guard.clone()).into_response()
}

async fn update_engine_config(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<EngineConfigPayload>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    if let Some(manual) = payload.manual_qa {
        guard.manual_qa = manual;
        guard.push_log(
            "윤검수(QA·발행)",
            if manual {
                "검수 모드 변경: 사용자 수동 승인 후 발행"
            } else {
                "검수 모드 변경: AI 자동 검수 및 즉시 발행"
            },
            "warn",
        );
    }
    if let Some(speed) = payload.speed_ms {
        guard.speed_ms = speed.clamp(250, 5000);
    }
    Json(guard.clone()).into_response()
}

async fn update_publish_config(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<UpdatePublishConfigPayload>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    if let Some(tok) = payload.telegram_bot_token {
        let cleaned: String = tok.split_whitespace().collect();
        let cleaned = cleaned.strip_prefix("bot").unwrap_or(&cleaned).to_string();
        if !cleaned.is_empty() {
            *ctx.telegram_bot_token.write().await = cleaned;
            ctx.office.write().await.publish_config.telegram_bot_token_set = true;
        }
    }
    if let Some(pass) = payload.wp_app_password {
        let trimmed = pass.trim().to_string();
        if !trimmed.is_empty() {
            *ctx.wp_app_password.write().await = trimmed;
            ctx.office.write().await.publish_config.wp_app_password_set = true;
        }
    }
    let mut guard = ctx.office.write().await;
    if let Some(en) = payload.telegram_enabled {
        guard.publish_config.telegram_enabled = en;
    }
    if let Some(chat) = payload.telegram_chat_id {
        guard.publish_config.telegram_chat_id = chat.trim().to_string();
    }
    if let Some(en) = payload.wp_enabled {
        guard.publish_config.wp_enabled = en;
    }
    if let Some(url) = payload.wp_site_url {
        guard.publish_config.wp_site_url = url.trim().to_string();
    }
    if let Some(user) = payload.wp_username {
        guard.publish_config.wp_username = user.trim().to_string();
    }
    if let Some(st) = payload.wp_post_status {
        guard.publish_config.wp_post_status = st.trim().to_string();
    }
    if let Some(en) = payload.webhook_enabled {
        guard.publish_config.webhook_enabled = en;
    }
    if let Some(url) = payload.webhook_url {
        guard.publish_config.webhook_url = url.trim().to_string();
    }
    guard.push_log(
        "윤검수(실발행)",
        "외부 발행 채널(텔레그램/Webhook) 설정이 업데이트되었습니다.",
        "info",
    );
    Json(guard.publish_config.clone()).into_response()
}

async fn test_publish(State(ctx): State<AppContext>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let camp_id = {
        let guard = ctx.office.read().await;
        guard
            .campaigns
            .iter()
            .find(|c| c.status == crate::models::CampaignStatus::Published)
            .or_else(|| guard.campaigns.first())
            .map(|c| c.id.clone())
    };
    let Some(id) = camp_id else {
        return (StatusCode::BAD_REQUEST, "테스트할 캠페인이 없습니다.").into_response();
    };
    dispatch_external_publish(&ctx, &id).await;
    let guard = ctx.office.read().await;
    let results = guard
        .campaigns
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.publish_results.clone())
        .unwrap_or_default();
    Json(results).into_response()
}

async fn pull_next_offer_from_feed(ctx: &AppContext) -> Result<String, String> {
    let feed_url = {
        let guard = ctx.office.read().await;
        guard.auto_schedule.feed_url.clone()
    };

    if feed_url.is_empty() {
        let mut guard = ctx.office.write().await;
        let camp = guard.inject_sample_offer(None);
        guard.auto_schedule.published_today += 1;
        guard.auto_schedule.last_run_at = Some(processor::now_hms());
        guard.auto_schedule.last_feed_status = format!("기본 오퍼 풀에서 1건 투입 ({})", camp.id);
        return Ok(camp.id);
    }

    let body = ctx
        .http
        .get(&feed_url)
        .send()
        .await
        .map_err(|e| format!("시트 요청 실패: {}", e))?
        .text()
        .await
        .map_err(|e| format!("시트 본문 읽기 실패: {}", e))?;

    let mut guard = ctx.office.write().await;
    for (idx, line) in body.lines().enumerate() {
        let cols: Vec<&str> = line.split(',').map(|s| s.trim().trim_matches('"')).collect();
        if cols.len() < 4 {
            continue;
        }
        let title = cols[0];
        let category = cols[1];
        let payout_str = cols[2];
        let url = cols[3];

        if idx == 0 && (title.eq_ignore_ascii_case("title") || title.contains("상품명")) {
            continue;
        }
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let already = guard
            .campaigns
            .iter()
            .any(|c| c.tracking_url == url || c.title == title);
        if already {
            continue;
        }

        let payout = payout_str.parse::<u64>().unwrap_or(10000);
        let camp = guard.inject_sample_offer(Some(InjectOfferPayload {
            title: Some(title.to_string()),
            category: Some(category.to_string()),
            payout: Some(payout),
            epc: Some((payout / 30).max(200)),
            affiliate_url: Some(url.to_string()),
        }));
        guard.auto_schedule.published_today += 1;
        guard.auto_schedule.last_run_at = Some(processor::now_hms());
        guard.auto_schedule.last_feed_status = format!("시트에서 [{}] 자동 수집 완료", title);
        return Ok(camp.id);
    }

    guard.auto_schedule.last_feed_status = "시트에 새로운 미발행 오퍼가 없습니다.".to_string();
    Err("새로운 미발행 오퍼 없음".to_string())
}

async fn update_auto_schedule(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<UpdateAutoSchedulePayload>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    if let Some(en) = payload.enabled {
        guard.auto_schedule.enabled = en;
    }
    if let Some(url) = payload.feed_url {
        guard.auto_schedule.feed_url = url.trim().to_string();
    }
    if let Some(limit) = payload.daily_limit {
        guard.auto_schedule.daily_limit = limit.clamp(1, 50);
    }
    if let Some(interval) = payload.interval_minutes {
        guard.auto_schedule.interval_minutes = interval.clamp(1, 1440);
    }
    if guard.auto_schedule.enabled {
        *ctx.last_schedule_tick.write().await = None; // 활성화 즉시 1회 실행 가능
        let limit = guard.auto_schedule.daily_limit;
        let interval = guard.auto_schedule.interval_minutes;
        guard.push_log(
            "서탐색(무인스케줄)",
            format!("무인 자동화 ON (하루 최대 {}건 / {}분 간격)", limit, interval),
            "success",
        );
    } else {
        guard.push_log("서탐색(무인스케줄)", "무인 자동화 스케줄러가 중지되었습니다.", "warn");
    }
    Json(guard.auto_schedule.clone()).into_response()
}

async fn run_auto_schedule_now(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    match pull_next_offer_from_feed(&ctx).await {
        Ok(id) => (StatusCode::OK, Json(serde_json::json!({ "ok": true, "campaign_id": id }))).into_response(),
        Err(msg) => (StatusCode::OK, Json(serde_json::json!({ "ok": false, "message": msg }))).into_response(),
    }
}

async fn inject_offer(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    payload: Option<Json<InjectOfferPayload>>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    let custom = payload.map(|p| p.0);
    let camp = guard.inject_sample_offer(custom);
    (StatusCode::CREATED, Json(camp)).into_response()
}

async fn approve_campaign(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let ok = {
        let mut guard = ctx.office.write().await;
        guard.approve_campaign(&id)
    };
    if ok {
        dispatch_external_publish(&ctx, &id).await;
        StatusCode::OK.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn fix_campaign(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let ok = {
        let mut guard = ctx.office.write().await;
        guard.fix_and_publish_campaign(&id)
    };
    if ok {
        dispatch_external_publish(&ctx, &id).await;
        StatusCode::OK.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn reject_campaign(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    if guard.reject_campaign(&id) {
        StatusCode::OK.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn hire_staff(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<HireStaffPayload>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    let member = guard.hire_staff(payload);
    (StatusCode::CREATED, Json(member)).into_response()
}

async fn update_staff(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<UpdateStaffPayload>,
) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    if guard.update_staff_prompt(&id, payload.system_prompt) {
        StatusCode::OK.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn clear_logs(State(ctx): State<AppContext>, headers: HeaderMap) -> impl IntoResponse {
    if let Err(code) = verify_owner(&ctx, &headers).await {
        return code.into_response();
    }
    let mut guard = ctx.office.write().await;
    guard.logs.clear();
    StatusCode::NO_CONTENT.into_response()
}
