mod gemini;
mod models;
mod network;
mod portfolio;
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
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse},
    routing::{delete, get, patch, post},
    Json, Router,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use subtle::ConstantTimeEq;
use tokio::sync::RwLock;

use crate::models::{
    Campaign, CampaignStatus, EngineConfigPayload, HireStaffPayload, InjectOfferPayload,
    OfficeState, UpdateAutoSchedulePayload, UpdatePublishConfigPayload, UpdateStaffPayload,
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
    gemini: Option<gemini::Gemini>,
    postback_token: Option<String>,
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
    let gemini = setting("GEMINI_API_KEY")
        .map(|key| {
            gemini::Gemini::new(
                key,
                setting("APEX_GEMINI_MODEL").unwrap_or_else(|| "gemini-2.5-flash".into()),
            )
            .ok_or("Invalid APEX_GEMINI_MODEL")
        })
        .transpose()?;
    let postback_token = setting("APEX_POSTBACK_TOKEN");
    if postback_token.as_deref().is_some_and(|value| {
        value.len() < 32
            || !value.is_ascii()
            || value.bytes().any(|byte| byte.is_ascii_whitespace())
    }) {
        return Err(
            "APEX_POSTBACK_TOKEN requires at least 32 ASCII characters without whitespace".into(),
        );
    }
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
            portfolio: Default::default(),
        },
    )
    .await?;
    let ctx = AppContext {
        office: Arc::new(office),
        http,
        firebase_api_key,
        owner_email: setting("APEX_OWNER_EMAIL").unwrap_or_else(|| OWNER_EMAIL.to_string()),
        telegram_env,
        wordpress_env,
        webhook_token: setting("APEX_WEBHOOK_TOKEN").unwrap_or_default(),
        gemini,
        postback_token,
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
        .route("/api/firebase-config", get(serve_firebase_config))
        .route("/api/state", get(get_state))
        .route("/api/portfolio", get(get_portfolio).post(update_portfolio))
        .route(
            "/api/portfolio/postback",
            post(conversion_postback).layer(DefaultBodyLimit::max(8192)),
        )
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
    let mut next_maintenance = Instant::now();
    loop {
        if Instant::now() >= next_refresh {
            if let Err(error) = ctx.office.refresh().await {
                eprintln!("Could not refresh office state: {error}");
            }
            next_refresh = Instant::now() + refresh_period;
        }
        let (has_work, current_speed) = ctx
            .office
            .read(|state| {
                (
                    state.office.running
                        && state
                            .office
                            .campaigns
                            .iter()
                            .any(|campaign| campaign.status == CampaignStatus::InProgress),
                    state.office.speed_ms,
                )
            })
            .await;
        let due = Instant::now() >= next_maintenance;
        let speed = if has_work || due {
            let result = ctx
                .office
                .update(|state| {
                    let office = &mut state.office;
                    if due {
                        publishing::maintain_status(office, Utc::now());
                    }
                    office.tick();
                    Ok(office.speed_ms)
                })
                .await;
            if due && result.is_ok() {
                next_maintenance = Instant::now() + refresh_period;
            }
            result
        } else {
            Ok(current_speed)
        };
        if let Ok(speed) = speed {
            portfolio::prepare_next(&ctx).await;
            publishing::dispatch_next(&ctx).await;
            let _ = pull_feed(&ctx, false).await;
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

async fn get_portfolio(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<portfolio::Report>, StatusCode> {
    verify_owner(&ctx, &headers).await?;
    Ok(Json(
        ctx.office
            .read(|state| {
                portfolio::report(
                    state,
                    ctx.gemini.is_some(),
                    ctx.postback_token.is_some(),
                    Utc::now(),
                )
            })
            .await,
    ))
}

async fn update_portfolio(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(config): Json<portfolio::Config>,
) -> Result<StatusCode, (StatusCode, &'static str)> {
    verify_owner(&ctx, &headers)
        .await
        .map_err(|status| (status, "포트폴리오 설정 권한 확인 실패"))?;
    if config.daily_placement_budget_krw > 100_000_000 {
        return Err((
            StatusCode::BAD_REQUEST,
            "일일 배정 비용은 1억 원 이하로 입력하세요",
        ));
    }
    if !(1..=30).contains(&config.daily_model_calls) {
        return Err((
            StatusCode::BAD_REQUEST,
            "Gemini 일일 호출 한도를 1~30회로 설정하세요",
        ));
    }
    if config.enabled && (ctx.gemini.is_none() || ctx.postback_token.is_none()) {
        return Err((
            StatusCode::BAD_REQUEST,
            "서버에 GEMINI_API_KEY와 APEX_POSTBACK_TOKEN을 설정하세요",
        ));
    }
    ctx.office
        .update(|state| {
            if config.enabled && !publishing::portfolio_ready(state, &ctx, config.channel) {
                return Err(StatusCode::CONFLICT);
            }
            state.portfolio.config.clone_from(&config);
            Ok(StatusCode::NO_CONTENT)
        })
        .await
        .map_err(|status| {
            (
                status,
                if status == StatusCode::CONFLICT {
                    "Telegram 또는 공개 발행 모드의 WordPress를 먼저 연결하세요"
                } else {
                    "포트폴리오 설정을 저장할 수 없습니다"
                },
            )
        })
}

async fn conversion_postback(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(event): Json<portfolio::Conversion>,
) -> Result<Json<portfolio::Receipt>, StatusCode> {
    let token = ctx.postback_token.as_deref().ok_or(StatusCode::NOT_FOUND)?;
    let supplied = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !bool::from(token.as_bytes().ct_eq(supplied.as_bytes())) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    ctx.office
        .update(|state| {
            Ok(Json(portfolio::record_conversion(
                state,
                &event,
                Utc::now(),
            )?))
        })
        .await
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
    if !manual
        && !ctx
            .office
            .read(|state| {
                let schedule = &state.office.auto_schedule;
                state.office.running
                    && schedule.enabled
                    && schedule.last_run_at.is_none_or(|at| {
                        (now - at).num_seconds() >= schedule.interval_minutes as i64 * 60
                    })
            })
            .await
    {
        return Ok(None);
    }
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
            if state.office.auto_schedule.last_run_at != Some(now) {
                return Ok(None);
            }
            state.office.auto_schedule.fetching = false;
            if state.office.auto_schedule.feed_url != url
                || !state.office.running
                || (!manual && !state.office.auto_schedule.enabled)
            {
                return Ok(None);
            }
            let rows = match &feed {
                Ok(rows) => rows,
                Err(message) => {
                    state.office.auto_schedule.last_feed_status = (*message).into();
                    return Ok(None);
                }
            };
            let allowed = |raw: &str| {
                network::public_https(raw).is_some_and(|url| {
                    url.domain()
                        .is_some_and(|host| ctx.affiliate_hosts.contains(host))
                })
            };
            if state.portfolio.config.enabled {
                if !publishing::portfolio_ready(state, ctx, state.portfolio.config.channel)
                    || ctx.postback_token.is_none()
                {
                    state.office.auto_schedule.last_feed_status =
                        "포트폴리오 발행 채널 또는 정산 연동을 확인하세요".into();
                    return Ok(None);
                }
                if let Some((row, experiment)) = portfolio::select(state, rows, Utc::now(), allowed)
                {
                    if let Some(id) = portfolio::queue(state, row, experiment) {
                        state.office.auto_schedule.last_feed_status =
                            format!("포트폴리오에서 {id} 실험 배정");
                        return Ok(Some(id));
                    }
                }
                state.office.auto_schedule.last_feed_status =
                    "검증 근거와 제휴 추적을 갖춘 새 실험 후보가 없습니다".into();
                return Ok(None);
            }
            for row in rows {
                let offer = &row.offer;
                let Some(raw) = offer.affiliate_url.as_deref() else {
                    continue;
                };
                if !allowed(raw) || !state.seen_feed_links.insert(raw.into()) {
                    continue;
                }
                let campaign = state.office.inject_sample_offer(Some(offer.clone()));
                state.office.auto_schedule.last_feed_status =
                    format!("시트에서 {} 수집 완료", campaign.id);
                return Ok(Some(campaign.id));
            }
            state.office.auto_schedule.last_feed_status =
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
    ctx.office
        .update(|state| {
            if let Some(url) = payload
                .as_ref()
                .and_then(|offer| offer.affiliate_url.as_ref())
            {
                if !state.seen_feed_links.insert(url.clone()) {
                    return Err(StatusCode::CONFLICT);
                }
            }
            Ok((
                StatusCode::CREATED,
                Json(state.office.inject_sample_offer(payload.clone())),
            ))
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
        })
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
