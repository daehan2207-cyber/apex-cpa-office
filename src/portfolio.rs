use std::collections::{BTreeMap, HashSet};

use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};

use crate::{
    models::{Campaign, CampaignStatus, DeliveryStatus, OfficeState},
    network::{public_https, FeedOffer},
    processor::FORBIDDEN_WORDS,
    publishing::business_day,
    storage::SavedOffice,
};

const MATURITY_DAYS: i64 = 7;
const LOOKBACK_DAYS: i64 = 90;
const MAX_AMOUNT_KRW: u64 = 100_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Telegram,
    #[serde(rename = "wordpress")]
    WordPress,
}

impl Channel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Telegram => "Telegram",
            Self::WordPress => "WordPress",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub enabled: bool,
    pub channel: Channel,
    pub allow_second_angle: bool,
    pub daily_model_calls: u32,
    #[serde(default)]
    pub daily_placement_budget_krw: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            channel: Channel::Telegram,
            allow_second_angle: false,
            daily_model_calls: 3,
            daily_placement_budget_krw: 0,
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Portfolio {
    pub config: Config,
    settlements: BTreeMap<String, Settlement>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Angle {
    Checklist,
    UseCase,
    Suitability,
}

impl Angle {
    const ALL: [Self; 3] = [Self::Checklist, Self::UseCase, Self::Suitability];

    fn headline(self) -> &'static str {
        match self {
            Self::Checklist => "신청 전 확인할 조건",
            Self::UseCase => "이용 상황별로 살펴볼 점",
            Self::Suitability => "내게 맞는 선택인지 확인하기",
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|angle| *angle == self)
            .expect("known angle")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub facts: Vec<String>,
    pub sub_id_param: String,
    pub placement_cost_krw: u64,
}

impl Evidence {
    pub fn from_csv(facts: &str, sub_id_param: &str, cost: &str) -> Option<Self> {
        let facts: Vec<_> = facts
            .split('|')
            .map(str::trim)
            .filter(|fact| !fact.is_empty())
            .collect();
        let cost = cost.parse::<u64>().ok()?;
        if !(2..=6).contains(&facts.len())
            || facts.iter().collect::<HashSet<_>>().len() != facts.len()
            || facts.iter().any(|fact| {
                fact.chars().count() > 120
                    || fact.chars().any(char::is_control)
                    || fact.contains('<')
                    || fact.contains('>')
                    || fact.contains("://")
                    || FORBIDDEN_WORDS.iter().any(|word| fact.contains(word))
            })
            || sub_id_param.is_empty()
            || sub_id_param.len() > 32
            || !sub_id_param
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
            || cost > MAX_AMOUNT_KRW
        {
            return None;
        }
        Some(Self {
            facts: facts.into_iter().map(str::to_owned).collect(),
            sub_id_param: sub_id_param.to_owned(),
            placement_cost_krw: cost,
        })
    }

    fn tracking_url(&self, base: &str, sub_id: &str) -> Option<Url> {
        let mut url = public_https(base)?;
        if url
            .query_pairs()
            .any(|(name, _)| name.eq_ignore_ascii_case(&self.sub_id_param))
        {
            return None;
        }
        url.query_pairs_mut()
            .append_pair(&self.sub_id_param, sub_id);
        Some(url)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Waiting,
    Planning,
    Gemini,
    EvidenceTemplate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Experiment {
    pub offer_url: String,
    pub channel: Channel,
    pub angle: Angle,
    pub variant: u8,
    pub exploratory: bool,
    pub evidence: Evidence,
    pub plan_status: PlanStatus,
    pub model_claimed_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pending,
    Approved,
    Reversed,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Conversion {
    pub transaction_id: String,
    pub revision: u32,
    pub sub_id: String,
    pub outcome: Outcome,
    pub amount_krw: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Settlement {
    event: Conversion,
    received_at: DateTime<Utc>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Receipt {
    Applied,
    Duplicate,
    Stale,
}

pub fn record_conversion(
    state: &mut SavedOffice,
    event: &Conversion,
    now: DateTime<Utc>,
) -> Result<Receipt, StatusCode> {
    if event.transaction_id.is_empty()
        || event.transaction_id.len() > 96
        || !event
            .transaction_id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b"_-.".contains(&ch))
        || event.revision == 0
        || event.amount_krw > MAX_AMOUNT_KRW
        || (event.outcome == Outcome::Approved && event.amount_krw == 0)
        || event.sub_id.len() > 80
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    if let Some(previous) = state.portfolio.settlements.get(&event.transaction_id) {
        if event.sub_id != previous.event.sub_id {
            return Err(StatusCode::CONFLICT);
        }
        if event.revision < previous.event.revision {
            return Ok(Receipt::Stale);
        }
        if event.revision == previous.event.revision {
            return if event == &previous.event {
                Ok(Receipt::Duplicate)
            } else {
                Err(StatusCode::CONFLICT)
            };
        }
    }
    let campaign = state
        .office
        .campaigns
        .iter()
        .find(|c| c.sub_id == event.sub_id && c.experiment.is_some())
        .ok_or(StatusCode::NOT_FOUND)?;
    if !campaign.publish_results.iter().any(|r| r.attempts > 0) {
        return Err(StatusCode::CONFLICT);
    }
    state.portfolio.settlements.insert(
        event.transaction_id.clone(),
        Settlement {
            event: event.clone(),
            received_at: now,
        },
    );
    Ok(Receipt::Applied)
}

#[derive(Clone, Copy, Default, Serialize)]
pub struct Economics {
    pub sent: u32,
    pub mature: u32,
    pub approved: u32,
    pub commission_krw: u64,
    pub declared_cost_krw: u64,
    pub contribution_krw: i64,
}

impl Economics {
    fn add(&mut self, campaign: &Campaign, settled: (u32, u64), mature: bool) {
        let Some(experiment) = &campaign.experiment else {
            return;
        };
        self.sent += 1;
        self.mature += u32::from(mature);
        self.approved += settled.0;
        self.commission_krw = self.commission_krw.saturating_add(settled.1);
        self.declared_cost_krw = self
            .declared_cost_krw
            .saturating_add(experiment.evidence.placement_cost_krw);
        self.contribution_krw = i64::try_from(self.commission_krw).unwrap_or(i64::MAX)
            - i64::try_from(self.declared_cost_krw).unwrap_or(i64::MAX);
    }
}

fn approved_by_sub_id(portfolio: &Portfolio) -> BTreeMap<&str, (u32, u64)> {
    let mut by_sub_id = BTreeMap::<_, (u32, u64)>::new();
    for settlement in portfolio
        .settlements
        .values()
        .filter(|s| s.event.outcome == Outcome::Approved)
    {
        let totals = by_sub_id
            .entry(settlement.event.sub_id.as_str())
            .or_default();
        totals.0 += 1;
        totals.1 = totals.1.saturating_add(settlement.event.amount_krw);
    }
    by_sub_id
}

fn sent_at(campaign: &Campaign) -> Option<DateTime<Utc>> {
    let channel = campaign.experiment.as_ref()?.channel.name();
    campaign
        .publish_results
        .iter()
        .find(|entry| entry.channel == channel && entry.status == DeliveryStatus::Sent)?
        .sent_at
}

fn has_mature_feedback(portfolio: &Portfolio, now: DateTime<Utc>) -> bool {
    portfolio.settlements.values().any(|settlement| {
        settlement.received_at <= now && settlement.received_at >= now - Duration::days(30)
    })
}

#[derive(Serialize)]
pub struct Report {
    pub config: Config,
    pub gemini_configured: bool,
    pub postback_configured: bool,
    pub feedback_active: bool,
    pub last_feedback_at: Option<DateTime<Utc>>,
    pub model_calls_today: u32,
    pub reserved_cost_today_krw: u64,
    pub totals: Economics,
    pub angles: Vec<AngleReport>,
    pub recent: Vec<ExperimentReport>,
}

#[derive(Serialize)]
pub struct AngleReport {
    pub angle: Angle,
    pub totals: Economics,
}

#[derive(Serialize)]
pub struct ExperimentReport {
    pub id: String,
    pub sub_id: String,
    pub title: String,
    pub angle: Angle,
    pub variant: u8,
    pub channel: Channel,
    pub status: CampaignStatus,
    pub plan_status: PlanStatus,
    pub exploratory: bool,
    pub commission_krw: u64,
    pub declared_cost_krw: u64,
}

pub fn report(state: &SavedOffice, gemini: bool, postback: bool, now: DateTime<Utc>) -> Report {
    let approved = approved_by_sub_id(&state.portfolio);
    let mut totals = Economics::default();
    let mut by_angle = [Economics::default(); Angle::ALL.len()];
    let mut recent = Vec::new();
    for campaign in &state.office.campaigns {
        let Some(experiment) = &campaign.experiment else {
            continue;
        };
        let settled = approved
            .get(campaign.sub_id.as_str())
            .copied()
            .unwrap_or_default();
        if let Some(sent) = sent_at(campaign) {
            let mature = sent <= now - Duration::days(MATURITY_DAYS);
            totals.add(campaign, settled, mature);
            by_angle[experiment.angle.index()].add(campaign, settled, mature);
        }
        if recent.len() < 12 {
            recent.push(ExperimentReport {
                id: campaign.id.clone(),
                sub_id: campaign.sub_id.clone(),
                title: campaign.title.clone(),
                angle: experiment.angle,
                variant: experiment.variant,
                channel: experiment.channel,
                status: campaign.status,
                plan_status: experiment.plan_status,
                exploratory: experiment.exploratory,
                commission_krw: settled.1,
                declared_cost_krw: experiment.evidence.placement_cost_krw,
            });
        }
    }
    Report {
        config: state.portfolio.config.clone(),
        gemini_configured: gemini,
        postback_configured: postback,
        feedback_active: has_mature_feedback(&state.portfolio, now),
        last_feedback_at: state
            .portfolio
            .settlements
            .values()
            .map(|s| s.received_at)
            .max(),
        model_calls_today: model_calls_today(state, now),
        reserved_cost_today_krw: reserved_cost_today(&state.office, now),
        totals,
        angles: Angle::ALL
            .into_iter()
            .zip(by_angle)
            .map(|(angle, totals)| AngleReport { angle, totals })
            .collect(),
        recent,
    }
}

fn model_calls_today(state: &SavedOffice, now: DateTime<Utc>) -> u32 {
    let today = business_day(now);
    state
        .office
        .campaigns
        .iter()
        .filter_map(|c| c.experiment.as_ref()?.model_claimed_at)
        .filter(|time| business_day(*time) == today)
        .count() as u32
}

fn reserved_today(campaign: &Campaign, now: DateTime<Utc>) -> bool {
    let Some(experiment) = &campaign.experiment else {
        return false;
    };
    let day = business_day(now);
    campaign.publish_results.iter().any(|entry| {
        if entry.channel != experiment.channel.name() {
            return false;
        }
        match entry.status {
            DeliveryStatus::Sent => entry.sent_at.or(entry.last_attempt_at),
            DeliveryStatus::Sending | DeliveryStatus::Uncertain => entry.last_attempt_at,
            _ => None,
        }
        .is_some_and(|time| business_day(time) == day)
    })
}

pub fn reserved_cost_today(office: &OfficeState, now: DateTime<Utc>) -> u64 {
    office
        .campaigns
        .iter()
        .filter_map(|campaign| {
            let cost = campaign.experiment.as_ref()?.evidence.placement_cost_krw;
            reserved_today(campaign, now).then_some(cost)
        })
        .fold(0_u64, u64::saturating_add)
}

pub fn fits_budget(campaign: &Campaign, used: u64, budget: u64, now: DateTime<Utc>) -> bool {
    campaign.experiment.as_ref().is_none_or(|experiment| {
        reserved_today(campaign, now)
            || used.saturating_add(experiment.evidence.placement_cost_krw) <= budget
    })
}

pub fn select<'a>(
    state: &SavedOffice,
    rows: &'a [FeedOffer],
    now: DateTime<Utc>,
    accept: impl Fn(&str) -> bool,
) -> Option<(&'a FeedOffer, Experiment)> {
    let config = &state.portfolio.config;
    let approved = approved_by_sub_id(&state.portfolio);
    let feedback_active = has_mature_feedback(&state.portfolio, now);
    let mut attempted = HashSet::new();
    let mut exposure = BTreeMap::<_, u32>::new();
    let mut observations = BTreeMap::<_, Economics>::new();
    let mut existing = BTreeMap::<_, Vec<_>>::new();
    let mut total = 0_u32;
    for campaign in &state.office.campaigns {
        let Some(experiment) = &campaign.experiment else {
            attempted.insert(campaign.tracking_url.as_str());
            continue;
        };
        existing
            .entry(experiment.offer_url.as_str())
            .or_default()
            .push((campaign, experiment));
        if experiment.channel != config.channel {
            continue;
        }
        total += 1;
        let cohort = (campaign.category.as_str(), experiment.angle.index());
        *exposure.entry(cohort).or_default() += 1;
        if feedback_active
            && sent_at(campaign).is_some_and(|sent| {
                sent <= now - Duration::days(MATURITY_DAYS)
                    && sent >= now - Duration::days(LOOKBACK_DAYS)
            })
        {
            let settled = approved
                .get(campaign.sub_id.as_str())
                .copied()
                .unwrap_or_default();
            observations
                .entry(cohort)
                .or_default()
                .add(campaign, settled, true);
        }
    }
    let exploratory = !feedback_active || total.is_multiple_of(4);
    let reserved = reserved_cost_today(&state.office, now);
    let mut best = None;
    for row in rows {
        let (Some(url), Some(evidence), Some(category)) = (
            row.offer.affiliate_url.as_deref(),
            row.evidence.as_ref(),
            row.offer.category.as_deref(),
        ) else {
            continue;
        };
        if !accept(url)
            || reserved.saturating_add(evidence.placement_cost_krw)
                > config.daily_placement_budget_krw
            || attempted.contains(url)
            || evidence.tracking_url(url, "apex-probe").is_none()
        {
            continue;
        }
        let prior = existing.get(url).map(Vec::as_slice).unwrap_or_default();
        if prior.is_empty() && state.seen_feed_links.contains(url) {
            continue;
        }
        if !prior.is_empty()
            && (!config.allow_second_angle
                || prior.len() >= 2
                || prior[0].1.channel != config.channel
                || sent_at(prior[0].0)
                    .is_none_or(|sent| sent > now - Duration::days(MATURITY_DAYS)))
        {
            continue;
        }
        for angle in Angle::ALL {
            if prior.iter().any(|(_, previous)| previous.angle == angle) {
                continue;
            }
            let key = (category, angle.index());
            let count = exposure.get(&key).copied().unwrap_or_default();
            let observed = observations.get(&key).copied().unwrap_or_default();
            if observed.mature >= 4 && observed.contribution_krw < 0 {
                continue;
            }
            // A zero-profit prior damps small cohorts. Exploration favors less-used angles.
            let score = if exploratory {
                -(i64::from(count))
            } else {
                observed.contribution_krw / (i64::from(observed.mature) + 3)
            };
            let rank = (score, prior.is_empty(), std::cmp::Reverse(count));
            if best.as_ref().is_none_or(|(top, _, _)| rank > *top) {
                best = Some((
                    rank,
                    row,
                    Experiment {
                        offer_url: url.into(),
                        channel: config.channel,
                        angle,
                        variant: prior.len() as u8 + 1,
                        exploratory,
                        evidence: evidence.clone(),
                        plan_status: PlanStatus::Waiting,
                        model_claimed_at: None,
                    },
                ));
            }
        }
    }
    best.map(|(_, row, experiment)| (row, experiment))
}

pub fn queue(state: &mut SavedOffice, row: &FeedOffer, experiment: Experiment) -> Option<String> {
    let sub_id = format!("apex_cp-{}", state.office.campaign_seq);
    let tracking_url = experiment
        .evidence
        .tracking_url(&experiment.offer_url, &sub_id)?;
    let campaign = state.office.inject_sample_offer(Some(row.offer.clone()));
    let entry = &mut state.office.campaigns[0];
    entry.tracking_url = tracking_url.into();
    entry.channels = vec![experiment.channel.name().into()];
    entry.media.card_subtext.clone_from(&entry.category);
    entry.epc = 0;
    entry.copy_draft.clear();
    entry.qa_checks = crate::processor::evaluate_qa(entry);
    state.seen_feed_links.insert(experiment.offer_url.clone());
    entry.experiment = Some(experiment);
    Some(campaign.id)
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub fact_order: Vec<usize>,
    pub closing: Closing,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Closing {
    CheckConditions,
    CheckFit,
}

impl Plan {
    pub fn valid(&self, fact_count: usize) -> bool {
        (2..=3).contains(&self.fact_order.len())
            && self.fact_order.iter().all(|index| *index < fact_count)
            && self.fact_order.iter().collect::<HashSet<_>>().len() == self.fact_order.len()
    }
}

fn apply_plan(campaign: &mut Campaign, experiment: &mut Experiment, plan: Option<&Plan>) {
    let fallback = Plan {
        fact_order: vec![0, 1],
        closing: Closing::CheckConditions,
    };
    let plan = plan.filter(|plan| plan.valid(experiment.evidence.facts.len()));
    experiment.plan_status = if plan.is_some() {
        PlanStatus::Gemini
    } else {
        PlanStatus::EvidenceTemplate
    };
    let plan = plan.unwrap_or(&fallback);
    let mut copy = format!(
        "이 글에는 제휴 링크가 포함되어 있으며, 조건에 따라 수수료를 제공받을 수 있습니다.\n\n{} · {}",
        campaign.title, experiment.angle.headline(),
    );
    for index in &plan.fact_order {
        copy.push_str("\n• ");
        copy.push_str(&experiment.evidence.facts[*index]);
    }
    copy.push_str(match plan.closing {
        Closing::CheckConditions => "\n\n자세한 신청 조건은 공식 안내에서 확인하세요.",
        Closing::CheckFit => "\n\n이용 조건이 내 상황에 맞는지 안내 페이지에서 확인하세요.",
    });
    campaign.copy_draft = copy;
    campaign.qa_checks = crate::processor::evaluate_qa(campaign);
}

pub async fn prepare_next(ctx: &crate::AppContext) {
    let now = Utc::now();
    let should_prepare = ctx
        .office
        .read(|state| {
            state.office.running
                && state.portfolio.config.enabled
                && state.office.campaigns.iter().any(|campaign| {
                    campaign.status == CampaignStatus::InProgress
                        && campaign.experiment.as_ref().is_some_and(|e| {
                            e.plan_status == PlanStatus::Waiting
                                || (e.plan_status == PlanStatus::Planning
                                    && e.model_claimed_at
                                        .is_some_and(|at| now - at >= Duration::seconds(60)))
                        })
                })
        })
        .await;
    if !should_prepare {
        return;
    }
    let claimed = ctx
        .office
        .update(|state| {
            if !state.office.running || !state.portfolio.config.enabled {
                return Ok(None);
            }
            let allowance =
                model_calls_today(state, now) < state.portfolio.config.daily_model_calls;
            for campaign in state
                .office
                .campaigns
                .iter_mut()
                .rev()
                .filter(|c| c.status == CampaignStatus::InProgress)
            {
                let Some(mut experiment) = campaign.experiment.take() else {
                    continue;
                };
                let waiting = experiment.plan_status == PlanStatus::Waiting;
                let expired = experiment.plan_status == PlanStatus::Planning
                    && experiment
                        .model_claimed_at
                        .is_some_and(|at| now - at >= Duration::seconds(60));
                if waiting && allowance && ctx.gemini.is_some() {
                    experiment.plan_status = PlanStatus::Planning;
                    experiment.model_claimed_at = Some(now);
                    let task = (
                        campaign.id.clone(),
                        campaign.category.clone(),
                        experiment.angle,
                        experiment.evidence.facts.clone(),
                    );
                    campaign.experiment = Some(experiment);
                    return Ok(Some(task));
                }
                if waiting || expired {
                    apply_plan(campaign, &mut experiment, None);
                    campaign.experiment = Some(experiment);
                    return Ok(None);
                }
                campaign.experiment = Some(experiment);
            }
            Ok(None)
        })
        .await;
    let Ok(Some((id, category, angle, facts))) = claimed else {
        return;
    };
    let Some(gemini) = &ctx.gemini else { return };
    let plan = gemini.plan(&ctx.http, &category, angle, &facts).await;
    let _ = ctx
        .office
        .update(|state| {
            let Some(campaign) = state
                .office
                .campaigns
                .iter_mut()
                .find(|c| c.id == id && c.status == CampaignStatus::InProgress)
            else {
                return Ok(());
            };
            if let Some(mut experiment) = campaign.experiment.take() {
                if experiment.plan_status == PlanStatus::Planning
                    && experiment.model_claimed_at == Some(now)
                {
                    apply_plan(campaign, &mut experiment, plan.as_ref());
                }
                campaign.experiment = Some(experiment);
            }
            Ok(())
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{InjectOfferPayload, OfficeState, PublishResult};

    fn state() -> SavedOffice {
        let mut state = SavedOffice {
            office: OfficeState::new(false, String::new(), String::new()),
            credentials: Default::default(),
            seen_feed_links: Default::default(),
            portfolio: Portfolio::default(),
        };
        state.portfolio.config.daily_placement_budget_krw = 10_000;
        state
    }

    fn offer(name: &str, cost: u64) -> FeedOffer {
        FeedOffer {
            offer: InjectOfferPayload {
                title: Some(name.into()),
                category: Some("구독".into()),
                payout: Some(10000),
                epc: None,
                affiliate_url: Some(format!("https://example.com/{name}?ref=partner")),
            },
            evidence: Evidence::from_csv(
                "월 단위 신청|모바일에서 이용 가능",
                "affiliate_sub",
                &cost.to_string(),
            ),
        }
    }

    fn experiment(row: &FeedOffer, angle: Angle) -> Experiment {
        Experiment {
            offer_url: row.offer.affiliate_url.clone().unwrap(),
            channel: Channel::Telegram,
            angle,
            variant: 1,
            exploratory: false,
            evidence: row.evidence.clone().unwrap(),
            plan_status: PlanStatus::Waiting,
            model_claimed_at: None,
        }
    }

    fn publish(
        state: &mut SavedOffice,
        row: &FeedOffer,
        angle: Angle,
        sent: DateTime<Utc>,
    ) -> String {
        queue(state, row, experiment(row, angle)).unwrap();
        let campaign = &mut state.office.campaigns[0];
        let mut experiment = campaign.experiment.take().unwrap();
        apply_plan(
            campaign,
            &mut experiment,
            Some(&Plan {
                fact_order: vec![1, 0],
                closing: Closing::CheckFit,
            }),
        );
        campaign.experiment = Some(experiment);
        campaign.status = CampaignStatus::Published;
        campaign.publish_results.push(PublishResult {
            channel: "Telegram".into(),
            status: DeliveryStatus::Sent,
            detail: "fixture".into(),
            attempts: 1,
            sent_at: Some(sent),
            last_attempt_at: Some(sent),
            retry_at: None,
        });
        campaign.sub_id.clone()
    }

    fn conversion(
        id: &str,
        sub_id: &str,
        revision: u32,
        outcome: Outcome,
        amount_krw: u64,
    ) -> Conversion {
        Conversion {
            transaction_id: id.into(),
            sub_id: sub_id.into(),
            revision,
            outcome,
            amount_krw,
        }
    }

    #[test]
    fn ai_material_preserves_partner_tracking_and_renders_only_grounded_facts() {
        let mut state = state();
        let row = offer("모바일", 500);
        let experiment = experiment(&row, Angle::Checklist);
        let url = experiment
            .evidence
            .tracking_url(&experiment.offer_url, "apex_cp-101")
            .unwrap();
        assert_eq!(
            url.as_str(),
            "https://example.com/%EB%AA%A8%EB%B0%94%EC%9D%BC?ref=partner&affiliate_sub=apex_cp-101"
        );
        assert!(experiment
            .evidence
            .tracking_url(
                "https://example.com/offer?affiliate_sub=existing",
                "apex_cp-101"
            )
            .is_none());
        publish(&mut state, &row, Angle::Checklist, Utc::now());
        let campaign = &state.office.campaigns[0];
        assert!(campaign
            .copy_draft
            .starts_with("이 글에는 제휴 링크가 포함되어"));
        assert!(
            campaign.copy_draft.find("모바일에서 이용 가능")
                < campaign.copy_draft.find("월 단위 신청")
        );
        assert!(campaign.qa_checks.disclosure_tag_ok && campaign.qa_checks.forbidden_words_ok);
    }

    #[test]
    fn postbacks_reconcile_refunds_and_reject_attribution_changes() {
        let mut state = state();
        let now = Utc::now();
        let sub_id = publish(
            &mut state,
            &offer("first", 300),
            Angle::Checklist,
            now - Duration::days(8),
        );
        let event = conversion("transaction-1", &sub_id, 1, Outcome::Approved, 3000);
        assert_eq!(
            record_conversion(&mut state, &event, now),
            Ok(Receipt::Applied)
        );
        assert_eq!(
            record_conversion(&mut state, &event, now),
            Ok(Receipt::Duplicate)
        );
        assert_eq!(
            report(&state, true, true, now).totals.contribution_krw,
            2700
        );
        let refund = conversion("transaction-1", &sub_id, 2, Outcome::Reversed, 0);
        assert_eq!(
            record_conversion(&mut state, &refund, now),
            Ok(Receipt::Applied)
        );
        assert_eq!(
            record_conversion(&mut state, &event, now),
            Ok(Receipt::Stale)
        );
        assert_eq!(
            report(&state, true, true, now).totals.contribution_krw,
            -300
        );
        let switched = conversion("transaction-1", "apex_cp-999", 3, Outcome::Approved, 9000);
        assert_eq!(
            record_conversion(&mut state, &switched, now),
            Err(StatusCode::CONFLICT)
        );
    }

    #[test]
    fn allocation_exploits_commission_evidence_and_limits_follow_up() {
        let mut state = state();
        let now = Utc::now();
        let mature = now - Duration::days(8);
        for index in 0..4 {
            publish(
                &mut state,
                &offer(&format!("loss{index}"), 500),
                Angle::Checklist,
                mature,
            );
        }
        let success = offer("success", 300);
        let sub_id = publish(&mut state, &success, Angle::UseCase, mature);
        let rows = [offer("fresh", 150), success];
        let (row, next) = select(&state, &rows, now, |_| true).unwrap();
        assert_eq!(row.offer.title.as_deref(), Some("fresh"));
        assert!(next.exploratory);
        assert_eq!(
            record_conversion(
                &mut state,
                &conversion("sale-1", &sub_id, 1, Outcome::Approved, 7000),
                now
            ),
            Ok(Receipt::Applied)
        );
        let (_, next) = select(&state, &rows, now, |_| true).unwrap();
        assert_eq!(next.angle, Angle::UseCase);
        assert!(!next.exploratory);
        assert!(select(&state, &rows[1..], now, |_| true).is_none());
        state.portfolio.config.allow_second_angle = true;
        let (_, next) = select(&state, &rows[1..], now, |_| true).unwrap();
        assert_eq!(next.variant, 2);
        assert_eq!(next.angle, Angle::Suitability);
        assert!(select(&state, &rows[1..], mature + Duration::days(6), |_| true).is_none());
        let budget = [offer("over-budget", 11_000)];
        assert!(select(&state, &budget, now, |_| true).is_none());
    }
}
