use chrono::{DateTime, Duration, NaiveDate, Utc};
use reqwest::{Client, StatusCode};

use crate::{
    models::{
        Campaign, CampaignStatus, DeliveryAction, DeliveryStatus, OfficeState, OfficeStats,
        PublishResult,
    },
    network::{check_affiliate, CheckError},
    processor::escape_xml,
    storage::SavedOffice,
    AppContext,
};

const MAX_ATTEMPTS: u32 = 4;
const CLAIM_TIMEOUT: Duration = Duration::minutes(5);

#[derive(Clone)]
enum Destination {
    Telegram {
        chat: String,
        token: String,
    },
    WordPress {
        url: String,
        username: String,
        password: String,
        draft: bool,
    },
    Webhook {
        url: String,
        token: String,
    },
}

impl Destination {
    fn name(&self) -> &'static str {
        match self {
            Self::Telegram { .. } => "Telegram",
            Self::WordPress { .. } => "WordPress",
            Self::Webhook { .. } => "Webhook",
        }
    }

    fn portfolio_channel(&self) -> Option<crate::portfolio::Channel> {
        use crate::portfolio::Channel;
        match self {
            Self::Telegram { .. } => Some(Channel::Telegram),
            Self::WordPress { draft: false, .. } => Some(Channel::WordPress),
            _ => None,
        }
    }
}

fn destinations(state: &SavedOffice, ctx: &AppContext) -> Vec<Destination> {
    let config = &state.office.publish_config;
    let mut destinations = Vec::new();
    let telegram = ctx
        .telegram_env
        .as_deref()
        .unwrap_or(&state.credentials.telegram);
    if config.telegram_enabled && !config.telegram_chat_id.is_empty() && !telegram.is_empty() {
        destinations.push(Destination::Telegram {
            chat: config.telegram_chat_id.clone(),
            token: telegram.into(),
        });
    }
    let wordpress = ctx
        .wordpress_env
        .as_deref()
        .unwrap_or(&state.credentials.wordpress);
    if config.wp_enabled
        && !config.wp_site_url.is_empty()
        && !config.wp_username.is_empty()
        && !wordpress.is_empty()
    {
        destinations.push(Destination::WordPress {
            url: format!(
                "{}/wp-json/wp/v2/posts",
                config.wp_site_url.trim_end_matches('/')
            ),
            username: config.wp_username.clone(),
            password: wordpress.into(),
            draft: config.wp_post_status == "draft",
        });
    }
    if config.webhook_enabled && !config.webhook_url.is_empty() {
        destinations.push(Destination::Webhook {
            url: config.webhook_url.clone(),
            token: ctx.webhook_token.clone(),
        });
    }
    destinations
}

pub fn portfolio_ready(
    state: &SavedOffice,
    ctx: &AppContext,
    channel: crate::portfolio::Channel,
) -> bool {
    destinations(state, ctx)
        .iter()
        .any(|destination| destination.portfolio_channel() == Some(channel))
}

fn queued_result(channel: &str) -> PublishResult {
    PublishResult {
        channel: channel.into(),
        status: DeliveryStatus::Pending,
        detail: "전송 대기".into(),
        attempts: 0,
        last_attempt_at: None,
        sent_at: None,
        retry_at: None,
    }
}

pub fn business_day(instant: DateTime<Utc>) -> NaiveDate {
    (instant + Duration::hours(9)).date_naive()
}

pub fn daily_usage(office: &OfficeState, now: DateTime<Utc>) -> (u32, u32) {
    let day = business_day(now);
    office
        .campaigns
        .iter()
        .fold((0, 0), |(sent, reserved), campaign| {
            let (confirmed, held) = usage_for(campaign, day);
            (sent + u32::from(confirmed), reserved + u32::from(held))
        })
}

fn usage_for(campaign: &Campaign, day: NaiveDate) -> (bool, bool) {
    let confirmed = campaign
        .publish_results
        .iter()
        .any(|result| result.sent_at.is_some_and(|at| business_day(at) == day));
    let held = !confirmed
        && campaign.publish_results.iter().any(|result| {
            matches!(
                result.status,
                DeliveryStatus::Sending | DeliveryStatus::Uncertain
            ) && result
                .last_attempt_at
                .is_some_and(|at| business_day(at) == day)
        });
    (confirmed, held)
}

pub fn maintain_status(office: &mut OfficeState, now: DateTime<Utc>) {
    for campaign in &mut office.campaigns {
        let mut expired = false;
        for entry in &mut campaign.publish_results {
            if entry.status == DeliveryStatus::Sending
                && entry
                    .last_attempt_at
                    .is_some_and(|at| now - at >= CLAIM_TIMEOUT)
            {
                entry.status = DeliveryStatus::Uncertain;
                entry.detail =
                    "처리 중 프로세스 종료 또는 결과 기록 실패. 채널에서 수신 여부 확인 필요"
                        .into();
                expired = true;
            }
        }
        if expired {
            update_campaign_status(campaign);
        }
    }
    office.auto_schedule.published_today = daily_usage(office, now).0;
}

fn update_campaign_status(campaign: &mut Campaign) {
    if campaign.publish_results.is_empty() {
        return;
    }
    let has = |status| {
        campaign
            .publish_results
            .iter()
            .any(|result| result.status == status)
    };
    campaign.status = if has(DeliveryStatus::Sending)
        || has(DeliveryStatus::RetryScheduled)
        || has(DeliveryStatus::Pending)
    {
        CampaignStatus::Publishing
    } else if has(DeliveryStatus::Uncertain) {
        CampaignStatus::NeedsReview
    } else if !has(DeliveryStatus::Sent) {
        CampaignStatus::PublishFailed
    } else if has(DeliveryStatus::Failed) {
        CampaignStatus::PartiallyPublished
    } else {
        CampaignStatus::Published
    };
    if campaign.status != CampaignStatus::Publishing {
        campaign.stage = 5;
    }
}

fn may_send(campaign: &Campaign, office: &OfficeState, now: DateTime<Utc>) -> bool {
    let (sent, held) = daily_usage(office, now);
    let (already_sent, already_held) = usage_for(campaign, business_day(now));
    already_sent || already_held || sent + held < office.auto_schedule.daily_limit
}

pub async fn dispatch_next(ctx: &AppContext) {
    let now = Utc::now();
    if !ctx
        .office
        .read(|state| {
            state.office.running
                && state.office.campaigns.iter().any(|c| {
                    matches!(
                        c.status,
                        CampaignStatus::ReadyToPublish | CampaignStatus::Publishing
                    ) && (c.experiment.is_none()
                        || state.portfolio.config.enabled && ctx.postback_token.is_some())
                })
        })
        .await
    {
        return;
    }
    let candidate = ctx
        .office
        .read(|state| {
            let office = &state.office;
            let targets = destinations(state, ctx);
            if !office.running || targets.is_empty() {
                return None;
            }
            office
                .campaigns
                .iter()
                .rev()
                .find(|c| {
                    c.status == CampaignStatus::ReadyToPublish
                        && !c.is_demo
                        && c.experiment.as_ref().is_none_or(|experiment| {
                            state.portfolio.config.enabled
                                && ctx.postback_token.is_some()
                                && targets.iter().any(|target| {
                                    target.portfolio_channel() == Some(experiment.channel)
                                })
                        })
                        && !c.qa_checks.link_health_ok
                        && c.next_link_check_at.is_none_or(|at| at <= now)
                        && may_send(c, office, now)
                })
                .map(|c| (c.id.clone(), c.tracking_url.clone()))
        })
        .await;
    if let Some((id, url)) = candidate {
        let outcome = check_affiliate(&ctx.http, &url, &ctx.affiliate_hosts).await;
        if ctx
            .office
            .update(|state| {
                let office = &mut state.office;
                if let Some(campaign) = office.campaigns.iter_mut().find(|c| {
                    c.id == id
                        && c.status == CampaignStatus::ReadyToPublish
                        && !c.qa_checks.link_health_ok
                }) {
                    match outcome {
                        Ok(()) => {
                            campaign.qa_checks.link_health_ok = true;
                            campaign.qa_checks.note = "원고와 제휴 링크 검수 통과".into();
                        }
                        Err(CheckError::Temporary(message)) => {
                            campaign.next_link_check_at = Some(Utc::now() + Duration::minutes(5));
                            campaign.qa_checks.note = format!("{message} · 5분 후 재확인");
                        }
                        Err(CheckError::Permanent(message)) => {
                            campaign.qa_checks.note = message.into();
                            if campaign.publish_results.is_empty() {
                                campaign.status = CampaignStatus::Rejected;
                                office.stats.rejected += 1;
                            } else {
                                for entry in &mut campaign.publish_results {
                                    if entry.status == DeliveryStatus::Pending {
                                        entry.status = DeliveryStatus::Failed;
                                        entry.detail = message.into();
                                    }
                                }
                                update_campaign_status(campaign);
                            }
                        }
                    }
                }
                Ok(())
            })
            .await
            .is_err()
        {
            return;
        }
    }

    let Ok(Some((campaign, destination, attempt))) = ctx
        .office
        .update(|state| {
            let targets = destinations(state, ctx);
            Ok(claim_next(
                &mut state.office,
                &targets,
                state.portfolio.config.enabled && ctx.postback_token.is_some(),
                state.portfolio.config.daily_placement_budget_krw,
                Utc::now(),
            ))
        })
        .await
    else {
        return;
    };
    let result = send(&ctx.http, &destination, &campaign, attempt, false).await;
    // Persist the result before another request can claim a delivery. A failed
    // write leaves the persisted claim reserved for reconciliation.
    for _ in 0..3 {
        if ctx
            .office
            .update(|state| {
                let Some(campaign) = state
                    .office
                    .campaigns
                    .iter_mut()
                    .find(|item| item.id == campaign.id)
                else {
                    return Ok(());
                };
                let Some(index) = campaign.publish_results.iter().position(|item| {
                    item.channel == destination.name()
                        && item.attempts == attempt
                        && matches!(
                            item.status,
                            DeliveryStatus::Sending | DeliveryStatus::Uncertain
                        )
                }) else {
                    return Ok(());
                };
                let entry = &mut campaign.publish_results[index];
                entry.status = result.status;
                entry.detail.clone_from(&result.detail);
                entry.retry_at = result.retry_at;
                if result.status == DeliveryStatus::Sent {
                    mark_received(campaign, index, &mut state.office.stats, Utc::now());
                }
                update_campaign_status(campaign);
                maintain_status(&mut state.office, Utc::now());
                Ok(())
            })
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

fn claim_next(
    office: &mut OfficeState,
    targets: &[Destination],
    portfolio_enabled: bool,
    portfolio_budget_krw: u64,
    now: DateTime<Utc>,
) -> Option<(Campaign, Destination, u32)> {
    if !office.running
        || office.campaigns.iter().any(|c| {
            c.publish_results
                .iter()
                .any(|r| r.status == DeliveryStatus::Sending)
        })
    {
        return None;
    }
    let (used, held) = daily_usage(office, now);
    let revision = office.publish_config_revision;
    let portfolio_reserved = crate::portfolio::reserved_cost_today(office, now);
    for campaign in office.campaigns.iter_mut().rev() {
        if campaign.is_demo
            || !campaign.qa_checks.link_health_ok
            || !matches!(
                campaign.status,
                CampaignStatus::ReadyToPublish | CampaignStatus::Publishing
            )
        {
            continue;
        }
        if campaign.experiment.is_some()
            && (!portfolio_enabled
                || !crate::portfolio::fits_budget(
                    campaign,
                    portfolio_reserved,
                    portfolio_budget_krw,
                    now,
                ))
        {
            continue;
        }
        let allowed_target = |target: &&Destination| {
            campaign
                .experiment
                .as_ref()
                .is_none_or(|experiment| target.portfolio_channel() == Some(experiment.channel))
        };
        let allowed_targets: Vec<_> = targets.iter().filter(allowed_target).collect();
        if campaign
            .publish_config_revision
            .is_some_and(|old| old != revision)
        {
            for entry in &mut campaign.publish_results {
                if matches!(
                    entry.status,
                    DeliveryStatus::Pending | DeliveryStatus::RetryScheduled
                ) {
                    entry.status = DeliveryStatus::Failed;
                    entry.detail = "발행 채널 설정이 변경되어 남은 전송을 중단했습니다".into();
                }
            }
            update_campaign_status(campaign);
            continue;
        }
        let (already_sent, already_held) = usage_for(campaign, business_day(now));
        if !already_sent && !already_held && used + held >= office.auto_schedule.daily_limit {
            continue;
        }
        if campaign.publish_results.is_empty() && !allowed_targets.is_empty() {
            campaign.publish_results = allowed_targets
                .iter()
                .map(|d| queued_result(d.name()))
                .collect();
            campaign.channels = allowed_targets.iter().map(|d| d.name().into()).collect();
            campaign.publish_config_revision = Some(revision);
        }
        let Some(entry) = campaign.publish_results.iter_mut().find(|entry| {
            entry.status == DeliveryStatus::Pending
                || (entry.status == DeliveryStatus::RetryScheduled
                    && entry.retry_at.is_some_and(|at| at <= now))
        }) else {
            continue;
        };
        let Some(target) = allowed_targets
            .into_iter()
            .find(|target| target.name() == entry.channel)
        else {
            entry.status = DeliveryStatus::Failed;
            entry.detail = "발행 대상 또는 인증 정보가 설정되어 있지 않습니다".into();
            update_campaign_status(campaign);
            continue;
        };
        entry.status = DeliveryStatus::Sending;
        entry.detail = "전송 중".into();
        entry.attempts = entry.attempts.saturating_add(1);
        entry.last_attempt_at = Some(now);
        entry.retry_at = None;
        let attempt = entry.attempts;
        campaign.status = CampaignStatus::Publishing;
        return Some((campaign.clone(), target.clone(), attempt));
    }
    None
}

fn mark_received(
    campaign: &mut Campaign,
    index: usize,
    stats: &mut OfficeStats,
    sent_at: DateTime<Utc>,
) {
    campaign.publish_results[index].sent_at = Some(sent_at);
    stats.external_sent += 1;
    if campaign.published_at.is_none() {
        campaign.published_at = Some(sent_at.to_rfc3339());
        stats.published += 1;
    }
}

pub fn update_delivery(
    state: &mut SavedOffice,
    ctx: &AppContext,
    id: &str,
    channel: &str,
    action: DeliveryAction,
) -> Result<(), StatusCode> {
    let configured = destinations(state, ctx)
        .iter()
        .any(|target| target.name() == channel);
    let office = &mut state.office;
    let campaign = office
        .campaigns
        .iter_mut()
        .find(|campaign| campaign.id == id)
        .ok_or(StatusCode::NOT_FOUND)?;
    let index = campaign
        .publish_results
        .iter()
        .position(|entry| entry.channel == channel)
        .ok_or(StatusCode::NOT_FOUND)?;
    let entry = &mut campaign.publish_results[index];
    match (entry.status, action) {
        (DeliveryStatus::Uncertain, DeliveryAction::ConfirmReceived) => {
            let sent_at = entry.last_attempt_at.unwrap_or_else(Utc::now);
            entry.status = DeliveryStatus::Sent;
            entry.detail = "운영자가 채널에서 수신 확인".into();
            mark_received(campaign, index, &mut office.stats, sent_at);
        }
        (DeliveryStatus::Uncertain, DeliveryAction::ConfirmMissing) => {
            entry.status = DeliveryStatus::Failed;
            entry.detail = "운영자가 채널에서 미수신 확인".into();
        }
        (DeliveryStatus::Failed, DeliveryAction::Retry)
            if configured
                && matches!(
                    campaign.status,
                    CampaignStatus::PublishFailed
                        | CampaignStatus::PartiallyPublished
                        | CampaignStatus::NeedsReview
                ) =>
        {
            entry.status = DeliveryStatus::Pending;
            entry.detail = "운영자 요청으로 다시 전송 대기".into();
            entry.retry_at = None;
            campaign.publish_config_revision = Some(office.publish_config_revision);
            campaign.qa_checks.link_health_ok = false;
            campaign.next_link_check_at = None;
            campaign.stage = 4;
            campaign.status = CampaignStatus::ReadyToPublish;
            return Ok(());
        }
        _ => return Err(StatusCode::CONFLICT),
    }
    update_campaign_status(campaign);
    maintain_status(office, Utc::now());
    Ok(())
}

struct SendResult {
    status: DeliveryStatus,
    detail: String,
    retry_at: Option<DateTime<Utc>>,
}

fn result(status: DeliveryStatus, detail: impl Into<String>) -> SendResult {
    SendResult {
        status,
        detail: detail.into(),
        retry_at: None,
    }
}

async fn send(
    http: &Client,
    target: &Destination,
    campaign: &Campaign,
    attempt: u32,
    test: bool,
) -> SendResult {
    let request = request_for(http, target, campaign, test);
    let response = request.send().await;
    let Ok(response) = response else {
        return result(
            DeliveryStatus::Uncertain,
            "응답을 받지 못했습니다. 채널 수신 여부 확인 필요",
        );
    };
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS && !test && attempt < MAX_ATTEMPTS {
        let minimum = 30 * 2_i64.pow(attempt.saturating_sub(1));
        let now = Utc::now();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|field| field.to_str().ok())
            .and_then(|value| {
                value.parse::<i64>().ok().or_else(|| {
                    DateTime::parse_from_rfc2822(value)
                        .ok()
                        .map(|time| (time.with_timezone(&Utc) - now).num_seconds())
                })
            })
            .unwrap_or(0);
        if retry_after <= Duration::days(7).num_seconds() {
            return SendResult {
                status: DeliveryStatus::RetryScheduled,
                detail: "호출 제한 응답(429) · 재시도 예약".into(),
                retry_at: Some(now + Duration::seconds(minimum.max(retry_after))),
            };
        }
    }
    if status.is_server_error() || status.is_redirection() {
        return result(
            DeliveryStatus::Uncertain,
            format!("HTTP {status} · 채널 수신 여부 확인 필요"),
        );
    }
    if !status.is_success() {
        return result(DeliveryStatus::Failed, format!("HTTP {status}"));
    }
    match target {
        Destination::Telegram { .. } => {
            let json = response.json::<serde_json::Value>().await;
            if !json.is_ok_and(|body| body["ok"] == true) {
                return result(
                    DeliveryStatus::Uncertain,
                    "Telegram 성공 응답을 확인할 수 없습니다",
                );
            }
        }
        Destination::WordPress { draft, .. } => {
            if status != StatusCode::CREATED {
                return result(
                    DeliveryStatus::Uncertain,
                    "WordPress 글 생성 응답을 확인할 수 없습니다",
                );
            }
            if *draft || test {
                return result(DeliveryStatus::Sent, "WordPress 임시글 저장");
            }
        }
        Destination::Webhook { .. } => {}
    }
    result(DeliveryStatus::Sent, format!("전송 성공 (HTTP {status})"))
}

fn request_for(
    http: &Client,
    target: &Destination,
    campaign: &Campaign,
    test: bool,
) -> reqwest::RequestBuilder {
    let title = escape_xml(&campaign.title);
    let copy = escape_xml(&campaign.copy_draft);
    let link = escape_xml(&campaign.tracking_url);
    match target {
        Destination::Telegram { chat, token } => {
            let text = if test {
                title
            } else {
                format!("📢 <b>{title}</b>\n\n{copy}\n\n👉 <a href=\"{link}\">자세히 확인하기</a>\n<code>Sub-ID: {}</code>", campaign.sub_id)
            };
            http.post(format!("https://api.telegram.org/bot{token}/sendMessage"))
                .json(&serde_json::json!({
                    "chat_id": chat, "text": text, "parse_mode": "HTML"
                }))
        }
        Destination::WordPress {
            url,
            username,
            password,
            draft,
        } => {
            let content = if test {
                copy
            } else {
                let copy = copy.replace('\n', "<br>\n");
                format!("<p>{copy}</p><p><a href=\"{link}\" rel=\"sponsored noopener noreferrer\">핵심 조건 확인하기</a></p>")
            };
            http.post(url)
                .basic_auth(username, Some(password))
                .json(&serde_json::json!({
                    "title": campaign.title, "content": content,
                    "status": if *draft || test { "draft" } else { "publish" },
                }))
        }
        Destination::Webhook { url, token } => {
            let mut request = http.post(url).timeout(std::time::Duration::from_secs(180));
            if !token.is_empty() {
                request = request.bearer_auth(token);
            }
            if test {
                request.json(&serde_json::json!({"kind": "test", "message": campaign.copy_draft}))
            } else {
                request
                    .header("Idempotency-Key", &campaign.id)
                    .json(&crate::bundle(campaign))
            }
        }
    }
}

pub async fn test_publish(ctx: &AppContext) -> Vec<PublishResult> {
    let (targets, mut campaign) = ctx
        .office
        .read(|state| {
            let mut office = state.office.clone();
            (destinations(state, ctx), office.inject_sample_offer(None))
        })
        .await;
    campaign.title = "APEX CPA 채널 연결 테스트".into();
    campaign.copy_draft = "APEX CPA 채널 연결 테스트입니다.".into();
    let mut results = Vec::new();
    for target in targets {
        let response = send(&ctx.http, &target, &campaign, 1, true).await;
        let mut entry = queued_result(target.name());
        entry.status = response.status;
        entry.detail = response.detail;
        results.push(entry);
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::InjectOfferPayload;

    fn ready_offer(office: &mut OfficeState, name: &str) -> String {
        let campaign = office.inject_sample_offer(Some(InjectOfferPayload {
            title: Some(name.into()),
            category: Some("테스트".into()),
            payout: Some(1000),
            epc: None,
            affiliate_url: Some(format!("https://example.com/{name}")),
        }));
        for _ in 0..4 {
            office.tick();
        }
        office.campaigns[0].qa_checks.link_health_ok = true;
        campaign.id
    }

    fn webhook(url: String) -> Destination {
        Destination::Webhook {
            url,
            token: String::new(),
        }
    }

    #[test]
    fn claims_are_exclusive_and_interrupted_requests_are_not_sent_again() {
        let mut office = OfficeState::new(false, String::new(), String::new());
        office.auto_schedule.daily_limit = 1;
        let first = ready_offer(&mut office, "first");
        let second = ready_offer(&mut office, "second");
        let targets = [webhook("https://example.com/webhook".into())];
        let now = "2026-01-01T05:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            claim_next(&mut office, &targets, false, 0, now)
                .unwrap()
                .0
                .id,
            first
        );
        assert!(claim_next(&mut office, &targets, false, 0, now).is_none());

        let later = now + CLAIM_TIMEOUT;
        maintain_status(&mut office, later);
        assert_eq!(office.campaigns[1].status, CampaignStatus::NeedsReview);
        assert_eq!(daily_usage(&office, later), (0, 1));
        assert!(claim_next(&mut office, &targets, false, 0, later).is_none());
        assert_eq!(
            claim_next(&mut office, &targets, false, 0, later + Duration::days(1))
                .unwrap()
                .0
                .id,
            second
        );
    }

    #[test]
    fn korean_midnight_releases_the_limit_without_queuing_a_completed_campaign() {
        let mut office = OfficeState::new(false, String::new(), String::new());
        office.auto_schedule.daily_limit = 1;
        let first = ready_offer(&mut office, "first");
        let second = ready_offer(&mut office, "second");
        let targets = [webhook("https://example.com/webhook".into())];
        let now = "2026-01-01T14:59:59Z".parse::<DateTime<Utc>>().unwrap();
        let (campaign, _, _) = claim_next(&mut office, &targets, false, 0, now).unwrap();
        assert_eq!(campaign.id, first);
        let campaign = office.campaigns.iter_mut().find(|c| c.id == first).unwrap();
        campaign.publish_results[0].status = DeliveryStatus::Sent;
        mark_received(campaign, 0, &mut office.stats, now);
        update_campaign_status(campaign);
        assert!(claim_next(&mut office, &targets, false, 0, now).is_none());

        let midnight = now + Duration::seconds(1);
        maintain_status(&mut office, midnight);
        assert_eq!(office.auto_schedule.published_today, 0);
        assert_eq!(
            claim_next(&mut office, &targets, false, 0, midnight)
                .unwrap()
                .0
                .id,
            second
        );
    }

    #[tokio::test]
    async fn webhook_distinguishes_rate_limit_success_and_uncertain_failure() {
        use axum::{routing::post, Router};

        let app = Router::new()
            .route(
                "/limited",
                post(|| async { (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "120")]) }),
            )
            .route("/accepted", post(|| async { StatusCode::NO_CONTENT }))
            .route("/error", post(|| async { StatusCode::BAD_GATEWAY }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
        let http = Client::new();
        let mut office = OfficeState::new(false, String::new(), String::new());
        ready_offer(&mut office, "first");
        let campaign = &office.campaigns[0];

        let limited = send(
            &http,
            &webhook(format!("{url}/limited")),
            campaign,
            1,
            false,
        )
        .await;
        assert_eq!(limited.status, DeliveryStatus::RetryScheduled);
        assert!(limited.retry_at.unwrap() >= Utc::now() + Duration::seconds(119));
        let stopped = send(
            &http,
            &webhook(format!("{url}/limited")),
            campaign,
            MAX_ATTEMPTS,
            false,
        )
        .await;
        assert_eq!(stopped.status, DeliveryStatus::Failed);
        let accepted = send(
            &http,
            &webhook(format!("{url}/accepted")),
            campaign,
            1,
            false,
        )
        .await;
        assert_eq!(accepted.status, DeliveryStatus::Sent);
        let uncertain = send(&http, &webhook(format!("{url}/error")), campaign, 1, false).await;
        assert_eq!(uncertain.status, DeliveryStatus::Uncertain);
        assert!(uncertain.retry_at.is_none());
        server.abort();
    }

    #[test]
    fn portfolio_respects_budget_pause_and_its_single_public_channel() {
        use crate::portfolio::{Angle, Channel, Evidence, Experiment, PlanStatus};

        let mut office = OfficeState::new(false, String::new(), String::new());
        ready_offer(&mut office, "experiment");
        office.campaigns[0].experiment = Some(Experiment {
            offer_url: "https://example.com/experiment".into(),
            channel: Channel::WordPress,
            angle: Angle::Checklist,
            variant: 1,
            exploratory: true,
            evidence: Evidence::from_csv("첫 번째 근거|두 번째 근거", "sub_id", "500").unwrap(),
            plan_status: PlanStatus::Gemini,
            model_claimed_at: None,
        });
        let wordpress = |draft| Destination::WordPress {
            url: "https://example.com/wp-json/wp/v2/posts".into(),
            username: "fixture".into(),
            password: String::new(),
            draft,
        };
        let targets = [
            webhook("https://example.com/webhook".into()),
            Destination::Telegram {
                chat: "fixture".into(),
                token: String::new(),
            },
            wordpress(true),
        ];
        let now = Utc::now();
        assert!(claim_next(&mut office, &targets, true, 500, now).is_none());
        let targets = [targets[0].clone(), targets[1].clone(), wordpress(false)];
        assert!(claim_next(&mut office, &targets, false, 500, now).is_none());
        assert!(claim_next(&mut office, &targets, true, 499, now).is_none());
        let (campaign, target, _) = claim_next(&mut office, &targets, true, 500, now).unwrap();
        assert_eq!(target.name(), "WordPress");
        assert_eq!(campaign.channels, ["WordPress"]);
        assert_eq!(crate::portfolio::reserved_cost_today(&office, now), 500);
    }
}
