use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaffMember {
    pub id: String,
    pub is_ceo: bool,
    pub name: String,
    pub avatar: String,
    pub role: String,
    /// -1: 총괄(CEO), 0: 오퍼 탐색, 1: 카피/소재, 2: 미디어 제작, 3: 트래킹, 4: 검수·발행, 5: 성과 분석
    pub stage: i32,
    pub status: String,
    pub tasks_done: u64,
    pub efficiency: u8,
    pub skills: Vec<String>,
    pub system_prompt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CampaignStatus {
    InProgress,
    PendingQa,
    ReadyToPublish,
    Publishing,
    Published,
    PartiallyPublished,
    PublishFailed,
    NeedsReview,
    DemoComplete,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QaChecklist {
    pub forbidden_words_ok: bool,
    pub disclosure_tag_ok: bool,
    pub link_health_ok: bool,
    pub media_ready_ok: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAssets {
    pub card_headline: String,
    pub card_subtext: String,
    pub shortform_script: String,
    pub srt_subtitles: String,
    pub rendered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishChannelsConfig {
    pub telegram_enabled: bool,
    pub telegram_chat_id: String,
    pub telegram_bot_token_set: bool,
    pub wp_enabled: bool,
    pub wp_site_url: String,
    pub wp_username: String,
    pub wp_app_password_set: bool,
    pub wp_post_status: String,
    pub webhook_enabled: bool,
    pub webhook_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Pending,
    Sending,
    RetryScheduled,
    Sent,
    Failed,
    Uncertain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishResult {
    pub channel: String,
    pub status: DeliveryStatus,
    pub detail: String,
    pub attempts: u32,
    pub last_attempt_at: Option<DateTime<Utc>>,
    pub sent_at: Option<DateTime<Utc>>,
    pub retry_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AngleStat {
    pub name: String,
    pub label: String,
    pub campaigns: u64,
    pub real_clicks: u64,
    pub real_conversions: u64,
    pub real_revenue: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Campaign {
    pub id: String,
    pub title: String,
    pub category: String,
    pub payout: u64,
    pub epc: u64,
    pub channels: Vec<String>,
    /// 0..5 (0: 탐색, 1: 카피, 2: 미디어, 3: 트래킹, 4: 검수, 5: 발행완료)
    pub stage: u8,
    pub status: CampaignStatus,
    pub sub_id: String,
    pub tracking_url: String,
    pub copy_draft: String,
    pub media: MediaAssets,
    pub qa_checks: QaChecklist,
    pub publish_results: Vec<PublishResult>,
    pub is_demo: bool,
    pub publish_config_revision: Option<u64>,
    pub next_link_check_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub angle: String,
    #[serde(default)]
    pub trend_keyword: Option<String>,
    #[serde(default)]
    pub real_clicks: u64,
    #[serde(default)]
    pub real_conversions: u64,
    #[serde(default)]
    pub image_url: Option<String>,
    pub created_at: String,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeLog {
    pub time: String,
    pub actor: String,
    pub message: String,
    /// info | success | warn | error
    pub tone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OfficeStats {
    pub published: u64,
    pub rejected: u64,
    pub external_sent: u64,
    pub media_generated: u64,
    pub revenue: u64,
    pub clicks: u64,
    #[serde(default)]
    pub real_clicks: u64,
    #[serde(default)]
    pub real_conversions: u64,
    #[serde(default)]
    pub real_revenue: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoScheduleConfig {
    pub enabled: bool,
    pub feed_url: String,
    pub daily_limit: u32,
    pub interval_minutes: u64,
    pub published_today: u32,
    pub last_run_at: Option<DateTime<Utc>>,
    pub fetching: bool,
    pub last_feed_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiConfig {
    pub enabled: bool,
    pub key_set: bool,
    pub daily_limit: u32,
    pub calls_today: u32,
    #[serde(default)]
    pub last_call_date: String,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            key_set: false,
            daily_limit: 30,
            calls_today: 0,
            last_call_date: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CoupangConfig {
    pub enabled: bool,
    pub keys_set: bool,
    pub fetched_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelAccount {
    pub id: String,
    pub label: String,
    pub platform: String,
    pub target: String,
    pub username: String,
    pub daily_limit: u32,
    pub sent_today: u32,
    pub consecutive_errors: u32,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeState {
    pub running: bool,
    pub manual_qa: bool,
    pub speed_ms: u64,
    pub next_offer_idx: usize,
    pub campaign_seq: u64,
    pub staff: Vec<StaffMember>,
    pub campaigns: Vec<Campaign>,
    pub logs: Vec<OfficeLog>,
    pub stats: OfficeStats,
    pub publish_config: PublishChannelsConfig,
    pub publish_config_revision: u64,
    pub auto_schedule: AutoScheduleConfig,
    #[serde(default)]
    pub angle_stats: Vec<AngleStat>,
    #[serde(default)]
    pub trending_keywords: Vec<String>,
    #[serde(default)]
    pub gemini_config: GeminiConfig,
    #[serde(default)]
    pub coupang_config: CoupangConfig,
    #[serde(default)]
    pub channel_pool: Vec<ChannelAccount>,
}

#[derive(Debug, Deserialize)]
pub struct EngineConfigPayload {
    pub manual_qa: Option<bool>,
    pub speed_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct InjectOfferPayload {
    pub title: Option<String>,
    pub category: Option<String>,
    pub payout: Option<u64>,
    pub epc: Option<u64>,
    pub affiliate_url: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HireStaffPayload {
    pub name: String,
    pub role: String,
    pub stage: i32,
    pub skills: Vec<String>,
    pub system_prompt: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateStaffPayload {
    pub system_prompt: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdatePublishConfigPayload {
    pub telegram_enabled: Option<bool>,
    pub telegram_chat_id: Option<String>,
    pub telegram_bot_token: Option<String>,
    pub wp_enabled: Option<bool>,
    pub wp_site_url: Option<String>,
    pub wp_username: Option<String>,
    pub wp_app_password: Option<String>,
    pub wp_post_status: Option<String>,
    pub webhook_enabled: Option<bool>,
    pub webhook_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateAutoSchedulePayload {
    pub enabled: Option<bool>,
    pub feed_url: Option<String>,
    pub daily_limit: Option<u32>,
    pub interval_minutes: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateGeminiConfigPayload {
    pub enabled: Option<bool>,
    pub api_key: Option<String>,
    pub daily_limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateCoupangConfigPayload {
    pub enabled: Option<bool>,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AddChannelAccountPayload {
    pub label: String,
    pub platform: String,
    pub target: String,
    pub username: Option<String>,
    pub secret: Option<String>,
    pub daily_limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryAction {
    ConfirmReceived,
    ConfirmMissing,
    Retry,
}
