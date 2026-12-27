mod models;
mod network;
mod processor;
mod publishing;
mod storage;

use std::{
    collections::{HashMap, HashSet},
    error::Error,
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
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::models::{
    AddChannelAccountPayload, Campaign, CampaignStatus, ChannelAccount, EngineConfigPayload,
    HireStaffPayload, InjectOfferPayload, OfficeState, UpdateAutoSchedulePayload,
    UpdateCoupangConfigPayload, UpdateGeminiConfigPayload, UpdatePublishConfigPayload,
    UpdateStaffPayload,
};
use crate::storage::{Credentials, DurableOffice, SavedOffice};

const INDEX_HTML: &str = include_str!("../web/index.html");
const FIREBASE_CONFIG_JSON: &str = include_str!("../firebase-applet-config.json");
const OWNER_EMAIL: &str = "daehan2207@gmail.com";

#[derive(Clone)]
struct AppContext {
    office: Arc<DurableOffice>,
    http: reqwest::Client,
    firebase_api_key: String,
    owner_email: String,
    telegram_env: Option<String>,
    wordpress_env: Option<String>,
    webhook_token: String,
    postback_secret: String,
    public_base_url: Option<String>,
    affiliate_hosts: HashSet<String>,
    token_cache: Arc<RwLock<HashMap<String, Instant>>>,
}

fn setting(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let config: Value = serde_json::from_str(FIREBASE_CONFIG_JSON)?;
    let firebase_api_key = config["apiKey"]
        .as_str()
        .ok_or("Firebase API key not configured")?
        .to_owned();
    let telegram_env = setting("TELEGRAM_BOT_TOKEN");
    let wordpress_env = setting("WP_APP_PASSWORD");
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()?;
    let office = DurableOffice::open(
        http.clone(),
        SavedOffice {
            office: OfficeState::new(
                telegram_env.is_some(),
                setting("TELEGRAM_CHAT_ID").unwrap_or_default(),
                setting("PUBLISH_WEBHOOK_URL").unwrap_or_default(),
            ),
            credentials: Credentials::default(),
            seen_feed_links: Default::default(),
            seen_postback_txs: Default::default(),
        },
    )
    .await?;
    let webhook_token = setting("APEX_WEBHOOK_TOKEN").unwrap_or_default();
    let postback_secret = setting("APEX_POSTBACK_SECRET").unwrap_or_else(|| webhook_token.clone());
    let ctx = AppContext {
        office: Arc::new(office),
        http,
        firebase_api_key,
        owner_email: setting("APEX_OWNER_EMAIL").unwrap_or_else(|| OWNER_EMAIL.to_string()),
        telegram_env,
        wordpress_env,
        webhook_token,
        postback_secret,
        public_base_url: setting("APEX_PUBLIC_BASE_URL"),
        affiliate_hosts: setting("APEX_AFFILIATE_HOSTS")
            .unwrap_or_default()
            .split(',')
            .map(|host| host.trim().to_ascii_lowercase())
            .filter(|host| !host.is_empty())
            .collect(),
        token_cache: Default::default(),
    };

    tokio::spawn(background(ctx.clone()));
    let app = Router::new()
        .route("/", get(serve_index))
        .route("/health", get(|| async { StatusCode::OK }))
        .route("/go/:id", get(serve_bridge_page))
        .route("/go/:id/out", get(track_bridge_click))
        .route("/postback", get(handle_postback))
        .route("/api/firebase-config", get(serve_firebase_config))
        .route("/api/state", get(get_state))
        .route("/api/trends/refresh", post(refresh_trends))
        .route("/api/gemini-config", post(update_gemini_config))
        .route("/api/coupang-config", post(update_coupang_config))
        .route("/api/coupang-pull", post(pull_coupang_now))
        .route("/api/autopilot", post(toggle_autopilot))
        .route("/api/channel-pool", post(add_channel_account))
        .route("/api/channel-pool/:id/toggle", post(toggle_channel_account))
        .route("/api/channel-pool/:id", delete(delete_channel_account))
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
        .route(
            "/api/campaigns/:id/deliveries/:channel",
            post(update_delivery),
        )
        .route("/api/staff", post(hire_staff))
        .route("/api/staff/:id", patch(update_staff))
        .route("/api/logs", delete(clear_logs))
        .with_state(ctx);

    let port = setting("PORT")
        .map(|v| v.parse::<u16>())
        .transpose()?
        .unwrap_or(8080);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("APEX CPA AI Office (Rust) running on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn background(ctx: AppContext) {
    let refresh_period = Duration::from_secs(20);
    let mut next_refresh = Instant::now() + refresh_period;
    let mut next_autopilot = Instant::now();
    loop {
        if Instant::now() >= next_refresh {
            if let Err(error) = ctx.office.refresh().await {
                eprintln!("Could not refresh office state: {error}");
            }
            next_refresh = Instant::now() + refresh_period;
        }
        if let Ok(speed) = ctx
            .office
            .update(|state| {
                let office = &mut state.office;
                publishing::maintain_status(office, Utc::now());
                office.tick();
                Ok(office.speed_ms)
            })
            .await
        {
            publishing::dispatch_next(&ctx).await;
            let _ = pull_feed(&ctx, false).await;
            if Instant::now() >= next_autopilot {
                autopilot_cycle(&ctx).await;
                next_autopilot = Instant::now() + Duration::from_secs(60);
            }
            tokio::time::sleep(Duration::from_millis(speed.max(250))).await;
        } else {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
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

async fn verify_owner(ctx: &AppContext, headers: &HeaderMap) -> Result<(), StatusCode> {
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if ctx
        .token_cache
        .read()
        .await
        .get(token)
        .is_some_and(|expiry| Instant::now() < *expiry)
    {
        return Ok(());
    }
    let response = ctx
        .http
        .post("https://identitytoolkit.googleapis.com/v1/accounts:lookup")
        .query(&[("key", &ctx.firebase_api_key)])
        .json(&json!({"idToken": token}))
        .send()
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !response.status().is_success() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let data: LookupResponse = response
        .json()
        .await
        .map_err(|_| StatusCode::UNAUTHORIZED)?;
    let user = data
        .users
        .and_then(|mut users| users.pop())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if user.email_verified != Some(true)
        || !user
            .email
            .is_some_and(|email| email.eq_ignore_ascii_case(&ctx.owner_email))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut cache = ctx.token_cache.write().await;
    cache.retain(|_, expires| Instant::now() < *expires);
    if cache.len() < 64 {
        cache.insert(token.to_string(), Instant::now() + Duration::from_secs(60));
    }
    Ok(())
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

fn display_state(ctx: &AppContext, state: &SavedOffice) -> OfficeState {
    let mut display = state.office.clone();
    let mut history = 0;
    display.campaigns.retain(|campaign| {
        if matches!(
            campaign.status,
            CampaignStatus::InProgress
                | CampaignStatus::PendingQa
                | CampaignStatus::ReadyToPublish
                | CampaignStatus::Publishing
                | CampaignStatus::NeedsReview
        ) {
            return true;
        }
        history += 1;
        history <= 60
    });
    display.publish_config.telegram_bot_token_set =
        ctx.telegram_env.is_some() || !state.credentials.telegram.is_empty();
    display.publish_config.wp_app_password_set =
        ctx.wordpress_env.is_some() || !state.credentials.wordpress.is_empty();
    display.auto_schedule.published_today = publishing::daily_usage(&state.office, Utc::now()).0;
    display
}

async fn get_state(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<OfficeState>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    Ok(Json(
        ctx.office.read(|state| display_state(&ctx, state)).await,
    ))
}

async fn get_campaign_card_svg(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    let card = ctx
        .office
        .read(|state| {
            state
                .office
                .campaigns
                .iter()
                .find(|c| c.id == id)
                .map(processor::render_card_svg)
        })
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(([(axum::http::header::CONTENT_TYPE, "image/svg+xml")], card))
}

fn bundle(campaign: &Campaign) -> Value {
    json!({
        "campaign_id": campaign.id,
        "title": campaign.title,
        "category": campaign.category,
        "payout": campaign.payout,
        "epc": campaign.epc,
        "copy_draft": campaign.copy_draft,
        "tracking_url": campaign.tracking_url,
        "sub_id": campaign.sub_id,
        "shortform_script": campaign.media.shortform_script,
        "srt_subtitles": campaign.media.srt_subtitles,
        "card_svg": processor::render_card_svg(campaign),
        "image_url": campaign.image_url,
    })
}

async fn get_campaign_bundle(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    let item = ctx
        .office
        .read(|state| {
            state
                .office
                .campaigns
                .iter()
                .find(|c| c.id == id)
                .map(bundle)
        })
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(item))
}

async fn toggle_engine(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<OfficeState>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            state.office.running = !state.office.running;
            let message = if state.office.running {
                "자동화 재개"
            } else {
                "새 작업 시작을 일시정지했습니다"
            };
            state.office.push_log("한대표(CEO)", message, "info");
            Ok(Json(display_state(&ctx, state)))
        })
        .await
}

async fn update_engine_config(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<EngineConfigPayload>,
) -> Result<Json<OfficeState>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            let office = &mut state.office;
            if let Some(manual) = payload.manual_qa {
                office.manual_qa = manual;
                if manual {
                    for campaign in &mut office.campaigns {
                        if campaign.status == CampaignStatus::ReadyToPublish
                            && campaign.publish_results.is_empty()
                        {
                            campaign.status = CampaignStatus::PendingQa;
                        }
                    }
                }
            }
            if let Some(speed) = payload.speed_ms {
                office.speed_ms = speed.clamp(250, 5000);
            }
            Ok(Json(display_state(&ctx, state)))
        })
        .await
}

async fn update_publish_config(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<UpdatePublishConfigPayload>,
) -> Result<Json<models::PublishChannelsConfig>, (StatusCode, &'static str)> {
    verify_owner(&ctx, &headers)
        .await
        .map_err(|status| (status, "채널 설정 권한 확인 실패"))?;
    let updated = ctx
        .office
        .update(|state| {
            let config = &mut state.office.publish_config;
            let before = config.clone();
            let credentials_before = state.credentials.clone();
            if let Some(value) = &payload.telegram_bot_token {
                let value = value.trim().strip_prefix("bot").unwrap_or(value.trim());
                if ctx.telegram_env.is_none() && !value.is_empty() {
                    if !value.split_once(':').is_some_and(|(id, key)| {
                        !id.is_empty()
                            && !key.is_empty()
                            && id.bytes().all(|c| c.is_ascii_digit())
                            && key
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                    }) {
                        return Err(StatusCode::BAD_REQUEST);
                    }
                    state.credentials.telegram = value.into();
                }
            }
            if let Some(value) = &payload.wp_app_password {
                if ctx.wordpress_env.is_none() && !value.trim().is_empty() {
                    state.credentials.wordpress = value.trim().into();
                }
            }
            if let Some(value) = payload.telegram_enabled {
                config.telegram_enabled = value;
            }
            if let Some(value) = &payload.telegram_chat_id {
                config.telegram_chat_id = value.trim().into();
            }
            if let Some(value) = payload.wp_enabled {
                config.wp_enabled = value;
            }
            if let Some(value) = &payload.wp_site_url {
                config.wp_site_url = value.trim().into();
            }
            if let Some(value) = &payload.wp_username {
                config.wp_username = value.trim().into();
            }
            if let Some(value) = &payload.wp_post_status {
                if !matches!(value.as_str(), "draft" | "publish") {
                    return Err(StatusCode::BAD_REQUEST);
                }
                config.wp_post_status.clone_from(value);
            }
            if let Some(value) = payload.webhook_enabled {
                config.webhook_enabled = value;
            }
            if let Some(value) = &payload.webhook_url {
                config.webhook_url = value.trim().into();
            }
            config.telegram_bot_token_set =
                ctx.telegram_env.is_some() || !state.credentials.telegram.is_empty();
            config.wp_app_password_set =
                ctx.wordpress_env.is_some() || !state.credentials.wordpress.is_empty();

            if (config.telegram_enabled
                && (!config.telegram_bot_token_set || config.telegram_chat_id.is_empty()))
                || (config.wp_enabled
                    && (!config.wp_app_password_set
                        || config.wp_username.is_empty()
                        || !network::public_https(&config.wp_site_url)
                            .is_some_and(|url| url.query().is_none() && url.fragment().is_none())))
                || (config.webhook_enabled && network::public_https(&config.webhook_url).is_none())
            {
                return Err(StatusCode::BAD_REQUEST);
            }
            if *config != before || state.credentials != credentials_before {
                state.office.publish_config_revision += 1;
            }
            Ok(Json(config.clone()))
        })
        .await;
    updated.map_err(|status| {
        (
            status,
            if status == StatusCode::BAD_REQUEST {
                "활성화한 채널의 HTTPS 주소와 인증 정보를 확인하세요"
            } else {
                "채널 설정을 저장할 수 없습니다"
            },
        )
    })
}

async fn test_publish(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<Vec<models::PublishResult>>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    Ok(Json(publishing::test_publish(&ctx).await))
}

async fn pull_feed(
    ctx: &AppContext,
    manual: bool,
) -> Result<Option<String>, (StatusCode, &'static str)> {
    let now = Utc::now();
    let claim = ctx
        .office
        .update(|state| {
            let office = &mut state.office;
            let (sent, held) = publishing::daily_usage(office, now);
            let schedule = &mut office.auto_schedule;
            if !office.running || (!manual && !schedule.enabled) {
                return if manual {
                    Err(StatusCode::CONFLICT)
                } else {
                    Ok(None)
                };
            }
            if schedule.last_run_at.is_some_and(|at| {
                let age = (now - at).num_seconds();
                (schedule.fetching && age < 90)
                    || (!manual && age < schedule.interval_minutes as i64 * 60)
            }) {
                return if manual {
                    Err(StatusCode::CONFLICT)
                } else {
                    Ok(None)
                };
            }
            if sent + held >= schedule.daily_limit {
                return if manual {
                    Err(StatusCode::TOO_MANY_REQUESTS)
                } else {
                    Ok(None)
                };
            }
            if network::sheet_url(&schedule.feed_url).is_none() {
                return if manual {
                    Err(StatusCode::BAD_REQUEST)
                } else {
                    Ok(None)
                };
            }
            if !manual
                && office.campaigns.iter().any(|campaign| {
                    !campaign.is_demo
                        && matches!(
                            campaign.status,
                            CampaignStatus::InProgress
                                | CampaignStatus::ReadyToPublish
                                | CampaignStatus::PendingQa
                        )
                })
            {
                return Ok(None);
            }
            schedule.last_run_at = Some(now);
            schedule.fetching = true;
            schedule.last_feed_status = "Google Sheets CSV 가져오는 중".into();
            Ok(Some(schedule.feed_url.clone()))
        })
        .await
        .map_err(|status| {
            (
                status,
                match status {
                    StatusCode::CONFLICT => {
                        "자동화가 일시정지 중이거나 이미 시트를 가져오는 중입니다"
                    }
                    StatusCode::TOO_MANY_REQUESTS => "오늘의 전송 한도에 도달했습니다",
                    StatusCode::BAD_REQUEST => "Google Sheets CSV 주소를 먼저 설정하세요",
                    _ => "수집 상태를 저장할 수 없습니다",
                },
            )
        })?;
    let Some(url) = claim else { return Ok(None) };
    let feed = network::fetch_offers(&ctx.http, &url).await;
    let next = ctx
        .office
        .update(|state| {
            let office = &mut state.office;
            if office.auto_schedule.last_run_at != Some(now) {
                return Ok(None);
            }
            office.auto_schedule.fetching = false;
            if office.auto_schedule.feed_url != url
                || !office.running
                || (!manual && !office.auto_schedule.enabled)
            {
                return Ok(None);
            }
            let rows = match &feed {
                Ok(rows) => rows,
                Err(message) => {
                    office.auto_schedule.last_feed_status = (*message).into();
                    return Ok(None);
                }
            };
            for offer in rows {
                let Some(raw) = offer.affiliate_url.as_ref() else {
                    continue;
                };
                if !network::public_https(raw)
                    .and_then(|url| url.domain().map(str::to_owned))
                    .is_some_and(|host| ctx.affiliate_hosts.contains(&host))
                    || !state.seen_feed_links.insert(raw.clone())
                {
                    continue;
                }
                let campaign = office.inject_sample_offer(Some(offer.clone()));
                office.auto_schedule.last_feed_status =
                    format!("시트에서 {} 수집 완료", campaign.id);
                return Ok(Some(campaign.id));
            }
            office.auto_schedule.last_feed_status =
                "등록된 제휴 도메인의 새 오퍼가 없습니다".into();
            Ok(None)
        })
        .await
        .map_err(|status| (status, "수집 결과를 저장할 수 없습니다"))?;
    if let Err(message) = feed {
        return Err((StatusCode::BAD_GATEWAY, message));
    }
    Ok(next)
}

async fn update_auto_schedule(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<UpdateAutoSchedulePayload>,
) -> Result<Json<models::AutoScheduleConfig>, (StatusCode, &'static str)> {
    verify_owner(&ctx, &headers)
        .await
        .map_err(|status| (status, "스케줄러 설정 권한 확인 실패"))?;
    ctx.office
        .update(|state| {
            let schedule = &mut state.office.auto_schedule;
            if let Some(value) = payload.enabled {
                schedule.enabled = value;
            }
            if let Some(value) = &payload.feed_url {
                let value = value.trim();
                if !value.is_empty() && network::sheet_url(value).is_none() {
                    return Err(StatusCode::BAD_REQUEST);
                }
                if schedule.feed_url != value {
                    schedule.feed_url = value.into();
                    schedule.last_run_at = None;
                    schedule.fetching = false;
                    schedule.last_feed_status = "새 Google Sheets 주소 설정됨".into();
                }
            }
            if schedule.enabled && (schedule.feed_url.is_empty() || ctx.affiliate_hosts.is_empty())
            {
                return Err(StatusCode::BAD_REQUEST);
            }
            if let Some(value) = payload.daily_limit {
                schedule.daily_limit = value.clamp(1, 50);
            }
            if let Some(value) = payload.interval_minutes {
                schedule.interval_minutes = value.clamp(1, 1440);
            }
            Ok(Json(schedule.clone()))
        })
        .await
        .map_err(|status| {
            (
                status,
                if status == StatusCode::BAD_REQUEST {
                    "Google Sheets CSV 주소와 서버의 APEX_AFFILIATE_HOSTS를 설정하세요"
                } else {
                    "스케줄러 설정을 저장할 수 없습니다"
                },
            )
        })
}

async fn run_auto_schedule_now(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, &'static str)> {
    verify_owner(&ctx, &headers)
        .await
        .map_err(|status| (status, "수집 권한 확인 실패"))?;
    Ok(Json(match pull_feed(&ctx, true).await? {
        Some(id) => json!({"ok": true, "campaign_id": id}),
        None => json!({"ok": false, "message": "등록된 제휴 도메인의 새 오퍼가 없습니다"}),
    }))
}

async fn inject_offer(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<Option<InjectOfferPayload>>,
) -> Result<(StatusCode, Json<Campaign>), (StatusCode, &'static str)> {
    verify_owner(&ctx, &headers)
        .await
        .map_err(|status| (status, "오퍼 등록 권한 확인 실패"))?;
    let payload = payload
        .map(|mut offer| {
            let url = offer
                .affiliate_url
                .as_deref()
                .and_then(network::public_https)
                .filter(|url| {
                    url.domain()
                        .is_some_and(|host| ctx.affiliate_hosts.contains(host))
                });
            let title = offer
                .title
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.chars().count() <= 120);
            let category = offer
                .category
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty() && text.chars().count() <= 60);
            let (Some(mut url), Some(title), Some(category), Some(_)) =
                (url, title, category, offer.payout.filter(|v| *v > 0))
            else {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "상품명, 카테고리, 양수 단가 및 등록된 HTTPS 제휴 링크를 입력하세요",
                ));
            };
            if url.as_str().len() > 2048 {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "제휴 링크는 2048자 이하로 입력하세요",
                ));
            }
            url.set_fragment(None);
            offer.title = Some(title.into());
            offer.category = Some(category.into());
            offer.affiliate_url = Some(url.into());
            Ok(offer)
        })
        .transpose()?;
    let created = ctx
        .office
        .update(|state| {
            if let Some(url) = payload
                .as_ref()
                .and_then(|offer| offer.affiliate_url.as_ref())
            {
                if !state.seen_feed_links.insert(url.clone()) {
                    return Err(StatusCode::CONFLICT);
                }
            }
            Ok(state.office.inject_sample_offer(payload.clone()))
        })
        .await
        .map_err(|status| {
            (
                status,
                if status == StatusCode::CONFLICT {
                    "이미 등록된 제휴 링크입니다"
                } else {
                    "오퍼 저장 실패"
                },
            )
        })?;
    let bg_ctx = ctx.clone();
    let camp_id = created.id.clone();
    tokio::spawn(async move {
        enhance_campaign_with_gemini(&bg_ctx, &camp_id).await;
    });
    Ok((StatusCode::CREATED, Json(created)))
}

async fn change_campaign(
    ctx: &AppContext,
    headers: &HeaderMap,
    id: &str,
    change: fn(&mut OfficeState, &str) -> bool,
) -> Result<StatusCode, (StatusCode, &'static str)> {
    verify_owner(ctx, headers)
        .await
        .map_err(|status| (status, "캠페인 변경 권한 확인 실패"))?;
    ctx.office
        .update(|state| {
            if !state
                .office
                .campaigns
                .iter()
                .any(|campaign| campaign.id == id)
            {
                return Err(StatusCode::NOT_FOUND);
            }
            if !change(&mut state.office, id) {
                return Err(StatusCode::CONFLICT);
            }
            Ok(StatusCode::OK)
        })
        .await
        .map_err(|status| {
            (
                status,
                if status == StatusCode::CONFLICT {
                    "현재 캠페인 상태 또는 검수 결과로는 요청을 처리할 수 없습니다"
                } else {
                    "캠페인 변경 실패"
                },
            )
        })
}

async fn approve_campaign(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    change_campaign(&ctx, &headers, &id, OfficeState::approve_campaign).await
}

async fn fix_campaign(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    change_campaign(&ctx, &headers, &id, OfficeState::fix_and_queue_campaign).await
}

async fn reject_campaign(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    change_campaign(&ctx, &headers, &id, OfficeState::reject_campaign).await
}

async fn update_delivery(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path((id, channel)): Path<(String, String)>,
    Json(action): Json<models::DeliveryAction>,
) -> Result<StatusCode, (StatusCode, &'static str)> {
    verify_owner(&ctx, &headers)
        .await
        .map_err(|status| (status, "채널 변경 권한 확인 실패"))?;
    ctx.office
        .update(|state| {
            publishing::update_delivery(state, &ctx, &id, &channel, action)?;
            Ok(StatusCode::OK)
        })
        .await
        .map_err(|status| {
            (
                status,
                if status == StatusCode::CONFLICT {
                    "현재 전송 상태 또는 채널 설정을 확인하세요"
                } else {
                    "전송 결과 변경 실패"
                },
            )
        })
}

async fn hire_staff(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<HireStaffPayload>,
) -> Result<(StatusCode, Json<models::StaffMember>), StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            Ok((
                StatusCode::CREATED,
                Json(state.office.hire_staff(payload.clone())),
            ))
        })
        .await
}

async fn update_staff(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(payload): Json<UpdateStaffPayload>,
) -> Result<StatusCode, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            state
                .office
                .update_staff_prompt(&id, payload.system_prompt.clone())
                .then_some(StatusCode::OK)
                .ok_or(StatusCode::NOT_FOUND)
        })
        .await
}

async fn clear_logs(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            state.office.logs.clear();
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn is_bridge_public(status: CampaignStatus) -> bool {
    matches!(
        status,
        CampaignStatus::ReadyToPublish
            | CampaignStatus::Publishing
            | CampaignStatus::Published
            | CampaignStatus::PartiallyPublished
            | CampaignStatus::DemoComplete
    )
}

async fn serve_bridge_page(
    State(ctx): State<AppContext>,
    Path(id): Path<String>,
) -> Result<Html<String>, StatusCode> {
    let camp = ctx
        .office
        .read(|state| state.office.campaigns.iter().find(|c| c.id == id).cloned())
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    if !is_bridge_public(camp.status) {
        return Err(StatusCode::NOT_FOUND);
    }

    let title = escape_html(&camp.title);
    let category = escape_html(&camp.category);
    let copy = escape_html(&camp.copy_draft);
    let id_esc = escape_html(&camp.id);
    let is_kr = camp.title.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c));
    let cta_label = if is_kr {
        "핵심 혜택 지금 바로 확인하기 →"
    } else {
        "Check Official Offer & Benefits →"
    };
    let disclosure = if is_kr {
        "※ 본 페이지는 제휴마케팅 활동의 일환으로 수수료를 제공받을 수 있습니다."
    } else {
        "Disclosure: This page contains affiliate links. We may earn a commission at no extra cost to you."
    };

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>{title}</title>
<style>
  body {{ margin:0; font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; background:#0b1120; color:#f1f5f9; display:flex; align-items:center; justify-content:center; min-height:100vh; padding:20px; }}
  .box {{ max-width:560px; width:100%; background:#162032; border:1px solid #293548; border-radius:16px; padding:28px; box-shadow:0 20px 40px rgba(0,0,0,0.4); }}
  .tag {{ display:inline-block; background:#1d4ed8; color:#fff; padding:4px 12px; border-radius:999px; font-size:12px; font-weight:700; margin-bottom:12px; }}
  h1 {{ margin:0 0 12px; font-size:22px; line-height:1.35; }}
  p {{ color:#cbd5e1; font-size:15px; line-height:1.6; margin:0 0 22px; }}
  .cta {{ display:block; text-align:center; background:linear-gradient(90deg,#3b82f6,#10b981); color:#fff; text-decoration:none; padding:15px 20px; border-radius:10px; font-weight:700; font-size:16px; }}
  .disc {{ margin-top:16px; font-size:12px; color:#64748b; }}
</style>
</head>
<body>
  <div class="box">
    <span class="tag">{category} · {id_esc}</span>
    <h1>{title}</h1>
    <p>{copy}</p>
    <a class="cta" href="/go/{id_esc}/out">{cta_label}</a>
    <div class="disc">{disclosure}</div>
  </div>
</body>
</html>"#
    );
    Ok(Html(html))
}

async fn track_bridge_click(
    State(ctx): State<AppContext>,
    Path(id): Path<String>,
) -> Result<axum::response::Redirect, StatusCode> {
    let target = ctx
        .office
        .update(|state| {
            let office = &mut state.office;
            office.ensure_angle_stats();
            let Some(idx) = office.campaigns.iter().position(|c| c.id == id) else {
                return Err(StatusCode::NOT_FOUND);
            };
            if !is_bridge_public(office.campaigns[idx].status) {
                return Err(StatusCode::NOT_FOUND);
            }
            office.campaigns[idx].real_clicks += 1;
            office.stats.real_clicks += 1;
            let angle_name = office.campaigns[idx].angle.clone();
            let title = office.campaigns[idx].title.clone();
            let target = office.campaigns[idx].tracking_url.clone();
            if let Some(a) = office.angle_stats.iter_mut().find(|x| x.name == angle_name) {
                a.real_clicks += 1;
            }
            office.push_log(
                "정데이터(실클릭)",
                format!("👆 {} [{}] 실제 방문자 클릭 발생! (누적 {}클릭)", id, title, office.stats.real_clicks),
                "success",
            );
            Ok(target)
        })
        .await?;
    Ok(axum::response::Redirect::temporary(&target))
}

#[derive(Deserialize)]
struct PostbackQuery {
    subid: Option<String>,
    payout: Option<u64>,
    tx_id: Option<String>,
    token: Option<String>,
}

fn provided_postback_token(headers: &HeaderMap, query_token: Option<&str>) -> Option<String> {
    if let Some(token) = headers.get("x-postback-token").and_then(|v| v.to_str().ok()) {
        let trimmed = token.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(auth) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if let Some(bearer) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) {
            let trimmed = bearer.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    query_token
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
}

async fn handle_postback(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<PostbackQuery>,
) -> Result<StatusCode, StatusCode> {
    if ctx.postback_secret.is_empty() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let Some(token) = provided_postback_token(&headers, q.token.as_deref()) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    if token != ctx.postback_secret {
        return Err(StatusCode::UNAUTHORIZED);
    }

    let subid = q.subid.unwrap_or_default().trim().to_string();
    let tx_id = q.tx_id.unwrap_or_default().trim().to_string();
    let Some(payout) = q.payout.filter(|&p| p > 0) else {
        return Err(StatusCode::BAD_REQUEST);
    };
    if subid.is_empty() || tx_id.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let dedup_key = format!("{subid}:{tx_id}");

    ctx.office
        .update(|state| {
            if state.seen_postback_txs.contains(&dedup_key) {
                return Ok(StatusCode::OK);
            }
            let office = &mut state.office;
            office.ensure_angle_stats();
            let Some(idx) = office.campaigns.iter().position(|c| c.sub_id == subid) else {
                return Err(StatusCode::NOT_FOUND);
            };
            if state.seen_postback_txs.len() >= 5000 {
                if let Some(oldest) = state.seen_postback_txs.iter().next().cloned() {
                    state.seen_postback_txs.remove(&oldest);
                }
            }
            state.seen_postback_txs.insert(dedup_key.clone());

            let office = &mut state.office;
            office.campaigns[idx].real_conversions += 1;
            office.stats.real_conversions += 1;
            office.stats.real_revenue += payout;
            let angle_name = office.campaigns[idx].angle.clone();
            let cid = office.campaigns[idx].id.clone();
            if let Some(a) = office.angle_stats.iter_mut().find(|x| x.name == angle_name) {
                a.real_conversions += 1;
                a.real_revenue += payout;
            }
            office.push_log(
                "정데이터(실전환)",
                format!("💰 {} S2S 전환 확정 (tx:{}) +{} (누적 실수익 {})", cid, tx_id, payout, office.stats.real_revenue),
                "success",
            );
            Ok(StatusCode::OK)
        })
        .await
}

#[derive(Deserialize)]
struct TrendsQuery {
    geo: Option<String>,
}

async fn refresh_trends(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    query: Option<axum::extract::Query<TrendsQuery>>,
) -> Result<Json<Vec<String>>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    let geos: Vec<&str> = match query.and_then(|q| q.0.geo).as_deref() {
        Some("KR") => vec!["KR"],
        Some("US") => vec!["US"],
        Some("JP") => vec!["JP"],
        Some("GB") => vec!["GB"],
        _ => vec!["US", "KR"],
    };

    let mut collected: Vec<String> = Vec::new();
    for geo in geos {
        let url = format!("https://trends.google.com/trending/rss?geo={}", geo);
        if let Ok(resp) = ctx.http.get(&url).send().await {
            if let Ok(xml) = resp.text().await {
                for item in xml.split("<item>").skip(1).take(5) {
                    if let Some(start) = item.find("<title>") {
                        if let Some(end) = item[start + 7..].find("</title>") {
                            let kw = item[start + 7..start + 7 + end]
                                .trim()
                                .trim_start_matches("<![CDATA[")
                                .trim_end_matches("]]>")
                                .trim()
                                .to_string();
                            if !kw.is_empty() && !collected.contains(&kw) {
                                collected.push(format!("[{}] {}", geo, kw));
                            }
                        }
                    }
                }
            }
        }
    }

    ctx.office
        .update(|state| {
            state.office.trending_keywords = collected.clone();
            state.office.push_log(
                "서탐색(글로벌트렌드)",
                format!("🌍 글로벌 실시간 트렌드 {}건 수집 완료", collected.len()),
                "info",
            );
            Ok(Json(collected.clone()))
        })
        .await
}

async fn update_gemini_config(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<UpdateGeminiConfigPayload>,
) -> Result<Json<models::GeminiConfig>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            if let Some(key) = payload.api_key.as_deref() {
                let cleaned = key.trim().to_string();
                if !cleaned.is_empty() {
                    state.credentials.gemini = cleaned;
                    state.office.gemini_config.key_set = true;
                }
            }
            if let Some(en) = payload.enabled {
                state.office.gemini_config.enabled = en;
            }
            if let Some(limit) = payload.daily_limit {
                state.office.gemini_config.daily_limit = limit.clamp(1, 200);
            }
            state.office.push_log(
                "강카피(Gemini)",
                format!(
                    "Gemini AI 설정 저장 완료 (활성: {}, 일일 한도: {}회)",
                    state.office.gemini_config.enabled, state.office.gemini_config.daily_limit
                ),
                "info",
            );
            Ok(Json(state.office.gemini_config.clone()))
        })
        .await
}

pub(crate) async fn enhance_campaign_with_gemini(ctx: &AppContext, camp_id: &str) {
    let today = Utc::now().format("%Y-%m-%d").to_string();
    let (api_key, camp_opt) = ctx
        .office
        .update(|state| {
            if state.office.gemini_config.last_call_date != today {
                state.office.gemini_config.calls_today = 0;
                state.office.gemini_config.last_call_date = today.clone();
            }
            let cfg = &state.office.gemini_config;
            let key = std::env::var("GEMINI_API_KEY")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| state.credentials.gemini.clone());
            if !cfg.enabled || key.is_empty() || cfg.calls_today >= cfg.daily_limit {
                return Ok((String::new(), None));
            }
            let camp = state
                .office
                .campaigns
                .iter()
                .find(|c| c.id == camp_id)
                .cloned();
            Ok((key, camp))
        })
        .await
        .unwrap_or_else(|_| (String::new(), None));

    let Some(camp) = camp_opt else { return };
    if api_key.is_empty() {
        return;
    }

    let is_kr = camp
        .title
        .chars()
        .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c));
    let lang = if is_kr { "Korean" } else { "English" };
    let disclosure = if is_kr {
        "※ 본 포스팅은 제휴마케팅 활동의 일환으로 수수료를 제공받을 수 있습니다."
    } else {
        "Disclosure: This post contains affiliate links."
    };

    let prompt = format!(
        "You are an elite performance marketer. Write a concise, high-converting {lang} post (max 240 chars) and a 15-second short-form video script for:\nProduct: {title}\nCategory: {cat}\nPsychological Angle: {angle}\nTrend Keyword: {trend}\nRules: No exaggerated claims (no '100%', 'guaranteed', '무조건', '완치'). Must end the post with: {disclosure}\nRespond ONLY as valid JSON: {{\"copy_draft\": \"...\", \"shortform_script\": \"...\"}}",
        lang = lang,
        title = camp.title,
        cat = camp.category,
        angle = camp.angle,
        trend = camp.trend_keyword.as_deref().unwrap_or("none"),
        disclosure = disclosure
    );

    let res = ctx
        .http
        .post("https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent")
        .header("x-goog-api-key", &api_key)
        .json(&json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": { "responseMimeType": "application/json", "temperature": 0.7 }
        }))
        .send()
        .await;

    let Ok(resp) = res else { return };
    if !resp.status().is_success() {
        return;
    }
    let Ok(body) = resp.json::<Value>().await else {
        return;
    };
    let Some(text) = body["candidates"][0]["content"]["parts"][0]["text"].as_str() else {
        return;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(text) else {
        return;
    };
    let new_copy = parsed["copy_draft"].as_str().map(String::from);
    let new_script = parsed["shortform_script"].as_str().map(String::from);

    let _ = ctx
        .office
        .update(|state| {
            let manual_qa = state.office.manual_qa;
            if state.office.gemini_config.last_call_date != today {
                state.office.gemini_config.calls_today = 0;
                state.office.gemini_config.last_call_date = today.clone();
            }
            state.office.gemini_config.calls_today += 1;
            let mut log_msg = format!("✨ {} Gemini 2.5 Flash 고전환 카피·대본 업그레이드 완료", camp_id);
            let mut log_tone = "success";
            if let Some(c) = state.office.campaigns.iter_mut().find(|c| c.id == camp_id) {
                if matches!(
                    c.status,
                    CampaignStatus::InProgress
                        | CampaignStatus::PendingQa
                        | CampaignStatus::ReadyToPublish
                        | CampaignStatus::NeedsReview
                ) {
                    if let Some(copy) = &new_copy {
                        c.copy_draft = copy.clone();
                    }
                    if let Some(script) = &new_script {
                        c.media.shortform_script = script.clone();
                    }
                    c.qa_checks = processor::evaluate_qa(c);
                    let qa_passed = c.qa_checks.forbidden_words_ok
                        && c.qa_checks.disclosure_tag_ok
                        && c.qa_checks.link_health_ok
                        && c.qa_checks.media_ready_ok;
                    if !qa_passed {
                        c.status = CampaignStatus::NeedsReview;
                        log_msg = format!("⚠️ {} Gemini 원고 재검수 실패 — 검수 대기(NeedsReview)로 전환", camp_id);
                        log_tone = "warn";
                    } else if manual_qa && c.status == CampaignStatus::ReadyToPublish {
                        c.status = CampaignStatus::NeedsReview;
                        log_msg = format!("📝 {} Gemini 원고 도착 — 수동 검수 대기로 전환", camp_id);
                        log_tone = "info";
                    }
                } else {
                    log_msg = format!("ℹ️ {} 이미 발행 진행 중이어서 Gemini 원고 교체를 건너뛰었습니다", camp_id);
                    log_tone = "info";
                }
            }
            state.office.push_log("강카피(Gemini)", log_msg, log_tone);
            Ok(())
        })
        .await;
}

fn coupang_cea_auth_header(
    method: &str,
    path: &str,
    query: &str,
    access_key: &str,
    secret_key: &str,
    signed_date: &str,
) -> String {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;
    type HmacSha256 = Hmac<Sha256>;

    let message = format!("{signed_date}{method}{path}{query}");
    let mut mac = HmacSha256::new_from_slice(secret_key.as_bytes()).expect("valid HMAC key");
    mac.update(message.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());
    format!(
        "CEA algorithm=HmacSHA256, access-key={access_key}, signed-date={signed_date}, signature={signature}"
    )
}

async fn update_coupang_config(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<UpdateCoupangConfigPayload>,
) -> Result<Json<models::CoupangConfig>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            if let Some(ak) = payload.access_key.as_deref() {
                let cleaned = ak.trim().to_string();
                if !cleaned.is_empty() {
                    state.credentials.coupang_access_key = cleaned;
                }
            }
            if let Some(sk) = payload.secret_key.as_deref() {
                let cleaned = sk.trim().to_string();
                if !cleaned.is_empty() {
                    state.credentials.coupang_secret_key = cleaned;
                }
            }
            state.office.coupang_config.keys_set = !state.credentials.coupang_access_key.is_empty()
                && !state.credentials.coupang_secret_key.is_empty();
            if let Some(en) = payload.enabled {
                state.office.coupang_config.enabled = en;
            }
            state.office.push_log(
                "서탐색(쿠팡API)",
                format!(
                    "쿠팡 파트너스 API 설정 저장 완료 (활성: {}, 키 등록: {})",
                    state.office.coupang_config.enabled, state.office.coupang_config.keys_set
                ),
                "info",
            );
            Ok(Json(state.office.coupang_config.clone()))
        })
        .await
}

async fn pull_coupang_offer(ctx: &AppContext) -> Result<String, String> {
    let (ak, sk, enabled) = ctx
        .office
        .read(|state| {
            let ak = std::env::var("COUPANG_ACCESS_KEY")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| state.credentials.coupang_access_key.clone());
            let sk = std::env::var("COUPANG_SECRET_KEY")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| state.credentials.coupang_secret_key.clone());
            (ak, sk, state.office.coupang_config.enabled)
        })
        .await;

    if !enabled || ak.is_empty() || sk.is_empty() {
        return Err("쿠팡 파트너스 API가 비활성화되었거나 키가 미설정 상태입니다".into());
    }

    let path = "/v2/providers/affiliate_open_api/apis/openapi/v1/products/goldbox";
    let signed_date = Utc::now().format("%y%m%dT%H%M%SZ").to_string();
    let auth = coupang_cea_auth_header("GET", path, "", &ak, &sk, &signed_date);
    let url = format!("https://api-gateway.coupang.com{path}");

    let resp = ctx
        .http
        .get(&url)
        .header("Authorization", auth)
        .send()
        .await
        .map_err(|e| format!("쿠팡 API 연결 실패: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("쿠팡 API 오류 (HTTP {})", resp.status()));
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("쿠팡 응답 파싱 실패: {e}"))?;
    let items = body["data"]
        .as_array()
        .ok_or_else(|| "쿠팡 상품 목록이 비어 있습니다".to_string())?;

    let selected = ctx
        .office
        .update(|state| {
            for item in items {
                let Some(name) = item["productName"].as_str() else {
                    continue;
                };
                let Some(link) = item["productUrl"].as_str() else {
                    continue;
                };
                if !state.seen_feed_links.insert(link.to_string()) {
                    continue;
                }
                let price = item["productPrice"].as_u64().unwrap_or(30000);
                let payout = ((price * 3) / 100).max(500);
                let cat = item["categoryName"].as_str().unwrap_or("쿠팡 골드박스");
                let camp = state.office.inject_sample_offer(Some(InjectOfferPayload {
                    title: Some(name.to_string()),
                    category: Some(cat.to_string()),
                    payout: Some(payout),
                    epc: Some((payout / 20).max(200)),
                    affiliate_url: Some(link.to_string()),
                    image_url: item["productImage"]
                        .as_str()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                }));
                state.office.coupang_config.fetched_count += 1;
                state.office.push_log(
                    "서탐색(쿠팡API)",
                    format!("🛒 쿠팡 골드박스 [{}] 자동 수집 & 제휴링크 연결 완료", name),
                    "success",
                );
                return Ok(Some(camp.id));
            }
            Ok(None::<String>)
        })
        .await
        .map_err(|_| "상태 저장 실패".to_string())?;

    match selected {
        Some(id) => {
            enhance_campaign_with_gemini(ctx, &id).await;
            Ok(id)
        }
        None => Err("쿠팡 골드박스에 새로운 미발행 상품이 없습니다".into()),
    }
}

async fn pull_coupang_now(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    match pull_coupang_offer(&ctx).await {
        Ok(id) => Ok(Json(json!({ "ok": true, "campaign_id": id }))),
        Err(msg) => Ok(Json(json!({ "ok": false, "message": msg }))),
    }
}

async fn autopilot_cycle(ctx: &AppContext) {
    let (should_trends, should_coupang) = ctx
        .office
        .read(|state| {
            let o = &state.office;
            let need_trends = o.running && o.auto_schedule.enabled && o.trending_keywords.is_empty();
            let (sent, held) = publishing::daily_usage(o, Utc::now());
            let has_active = o.campaigns.iter().any(|c| {
                !c.is_demo
                    && matches!(
                        c.status,
                        CampaignStatus::InProgress
                            | CampaignStatus::ReadyToPublish
                            | CampaignStatus::PendingQa
                    )
            });
            let need_coupang = o.running
                && o.auto_schedule.enabled
                && o.coupang_config.enabled
                && o.coupang_config.keys_set
                && !has_active
                && (sent + held < o.auto_schedule.daily_limit);
            (need_trends, need_coupang)
        })
        .await;

    if should_trends {
        let mut collected: Vec<String> = Vec::new();
        for geo in ["US", "KR"] {
            let url = format!("https://trends.google.com/trending/rss?geo={geo}");
            if let Ok(resp) = ctx.http.get(&url).send().await {
                if let Ok(xml) = resp.text().await {
                    for item in xml.split("<item>").skip(1).take(5) {
                        if let Some(start) = item.find("<title>") {
                            if let Some(end) = item[start + 7..].find("</title>") {
                                let kw = item[start + 7..start + 7 + end]
                                    .trim()
                                    .trim_start_matches("<![CDATA[")
                                    .trim_end_matches("]]>")
                                    .trim()
                                    .to_string();
                                if !kw.is_empty() {
                                    collected.push(format!("[{geo}] {kw}"));
                                }
                            }
                        }
                    }
                }
            }
        }
        if !collected.is_empty() {
            let _ = ctx
                .office
                .update(|state| {
                    state.office.trending_keywords = collected.clone();
                    Ok(())
                })
                .await;
        }
    }

    if should_coupang {
        let _ = pull_coupang_offer(ctx).await;
    }
}

async fn toggle_autopilot(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<OfficeState>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            let next = !state.office.auto_schedule.enabled;
            state.office.auto_schedule.enabled = next;
            if next {
                state.office.running = true;
                state.office.manual_qa = false;
            }
            state.office.push_log(
                "한대표(CEO)",
                if next {
                    "⚡ 완전 무인 자동화 모드 ON! (자동 수집 → AI 카피 → 검수 → 실발행)"
                } else {
                    "⏸ 완전 무인 자동화 모드 OFF"
                },
                if next { "success" } else { "warn" },
            );
            Ok(Json(state.office.clone()))
        })
        .await
}

async fn add_channel_account(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(payload): Json<AddChannelAccountPayload>,
) -> Result<(StatusCode, Json<ChannelAccount>), StatusCode> {
    verify_owner(&ctx, &headers).await?;
    if payload.label.trim().is_empty() || payload.target.trim().is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    ctx.office
        .update(|state| {
            let id = format!("acc_{}", state.office.channel_pool.len() + 1);
            let account = ChannelAccount {
                id: id.clone(),
                label: payload.label.trim().to_string(),
                platform: payload.platform.trim().to_ascii_lowercase(),
                target: payload.target.trim().to_string(),
                username: payload.username.clone().unwrap_or_default().trim().to_string(),
                daily_limit: payload.daily_limit.unwrap_or(3).clamp(1, 50),
                sent_today: 0,
                consecutive_errors: 0,
                status: "active".to_string(),
            };
            if let Some(sec) = payload.secret.as_deref() {
                let cleaned = sec.trim().to_string();
                if !cleaned.is_empty() {
                    state.credentials.pool_secrets.insert(id, cleaned);
                }
            }
            state.office.channel_pool.push(account.clone());
            state.office.push_log(
                "윤검수(다계정풀)",
                format!(
                    "🛡️ 수익용 계정 추가: [{}] ({} · 일일 상한 {}건)",
                    account.label, account.platform, account.daily_limit
                ),
                "success",
            );
            Ok((StatusCode::CREATED, Json(account)))
        })
        .await
}

async fn toggle_channel_account(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            let Some(acc) = state.office.channel_pool.iter_mut().find(|a| a.id == id) else {
                return Err(StatusCode::NOT_FOUND);
            };
            acc.status = if acc.status == "active" {
                "paused".to_string()
            } else {
                acc.consecutive_errors = 0;
                "active".to_string()
            };
            Ok(StatusCode::OK)
        })
        .await
}

async fn delete_channel_account(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    ctx.office
        .update(|state| {
            let before = state.office.channel_pool.len();
            state.office.channel_pool.retain(|a| a.id != id);
            state.credentials.pool_secrets.remove(&id);
            if state.office.channel_pool.len() == before {
                return Err(StatusCode::NOT_FOUND);
            }
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

#[cfg(test)]
mod coupang_tests {
    use super::*;

    #[test]
    fn cea_header_formats_valid_hmac_signature() {
        let hdr = coupang_cea_auth_header(
            "GET",
            "/v2/providers/affiliate_open_api/apis/openapi/v1/products/goldbox",
            "",
            "test-access",
            "test-secret",
            "261227T114500Z",
        );
        assert!(hdr.starts_with("CEA algorithm=HmacSHA256, access-key=test-access, signed-date=261227T114500Z, signature="));
        assert_eq!(hdr.split("signature=").nth(1).unwrap().len(), 64);
    }
}
