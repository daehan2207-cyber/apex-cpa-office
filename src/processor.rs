use chrono::Local;

use crate::models::{
    Campaign, CampaignStatus, HireStaffPayload, InjectOfferPayload, MediaAssets, OfficeLog,
    OfficeState, OfficeStats, PublishChannelsConfig, QaChecklist, StaffMember,
};

struct SampleOffer {
    title: &'static str,
    category: &'static str,
    payout: u64,
    epc: u64,
    channels: &'static [&'static str],
    has_risk_word: bool,
}

const SAMPLE_OFFERS: &[SampleOffer] = &[
    SampleOffer {
        title: "토스뱅크 체크카드 신규 발급",
        category: "금융",
        payout: 18000,
        epc: 420,
        channels: &["블로그 SEO", "텔레그램"],
        has_risk_word: false,
    },
    SampleOffer {
        title: "AI 영어회화 앱 무료체험 설치",
        category: "앱설치",
        payout: 4500,
        epc: 290,
        channels: &["유튜브 쇼츠", "인스타 릴스"],
        has_risk_word: false,
    },
    SampleOffer {
        title: "무선 차량용 미니 청소기 특가",
        category: "커머스",
        payout: 9500,
        epc: 310,
        channels: &["블로그 SEO", "X(트위터)"],
        has_risk_word: false,
    },
    SampleOffer {
        title: "다이어트 유산균 1개월 체험",
        category: "건강기능식품",
        payout: 24000,
        epc: 510,
        channels: &["블로그 SEO", "숏폼"],
        has_risk_word: true,
    },
    SampleOffer {
        title: "자동차 다이렉트 보험료 조회",
        category: "보험",
        payout: 32000,
        epc: 640,
        channels: &["블로그 SEO", "네이버 포스트"],
        has_risk_word: false,
    },
    SampleOffer {
        title: "클라우드 게이밍 패스 14일 무료",
        category: "IT/구독",
        payout: 7200,
        epc: 260,
        channels: &["유튜브 쇼츠", "디스코드"],
        has_risk_word: false,
    },
];

const FORBIDDEN_WORDS: &[&str] = &["무조건", "100%", "완치", "절대", "보장"];

pub fn now_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

pub fn create_default_staff() -> Vec<StaffMember> {
    vec![
        StaffMember {
            id: "ceo".to_string(),
            is_ceo: true,
            name: "한대표".to_string(),
            avatar: "👔".to_string(),
            role: "총괄 사장 (CEO / Strategist)".to_string(),
            stage: -1,
            status: "전략 지휘 중".to_string(),
            tasks_done: 0,
            efficiency: 99,
            skills: vec![
                "ROI 목표 배분".to_string(),
                "카테고리 우선순위".to_string(),
                "최종 의사결정".to_string(),
            ],
            system_prompt: "전체 CPA 캠페인의 일일 수익 목표를 설정하고, 고효율 카테고리에 리소스를 우선 배정한다. 반려율이 높은 캠페인은 즉시 중단 지시한다.".to_string(),
        },
        StaffMember {
            id: "scout".to_string(),
            is_ceo: false,
            name: "서탐색".to_string(),
            avatar: "🔎".to_string(),
            role: "CPA 오퍼 헌터 (Offer Scout)".to_string(),
            stage: 0,
            status: "오퍼 탐색 대기".to_string(),
            tasks_done: 0,
            efficiency: 96,
            skills: vec![
                "EPC 스코어링".to_string(),
                "단가/승인률 필터".to_string(),
                "네트워크 API 수집".to_string(),
            ],
            system_prompt: "국내외 CPA 네트워크에서 단가, 전환율(CR), 잔여 예산을 분석해 상위 10% 오퍼만 선별하여 제작팀에 전달한다.".to_string(),
        },
        StaffMember {
            id: "copy".to_string(),
            is_ceo: false,
            name: "강카피".to_string(),
            avatar: "✍️".to_string(),
            role: "수석 카피라이터 (Copy & SEO)".to_string(),
            stage: 1,
            status: "원고 작성 대기".to_string(),
            tasks_done: 0,
            efficiency: 94,
            skills: vec![
                "블로그 SEO".to_string(),
                "숏폼 후킹 대본".to_string(),
                "SNS 카드뉴스 카피".to_string(),
            ],
            system_prompt: "플랫폼별 알고리즘에 맞춰 정보성 + 전환 유도형 카피를 작성한다. 과장/허위 표현을 배제하고 자연스러운 CTA를 배치한다.".to_string(),
        },
        StaffMember {
            id: "media".to_string(),
            is_ceo: false,
            name: "최미디어".to_string(),
            avatar: "🎨".to_string(),
            role: "미디어 제작 AI (카드뉴스 · 숏폼)".to_string(),
            stage: 2,
            status: "미디어 렌더링 대기".to_string(),
            tasks_done: 0,
            efficiency: 97,
            skills: vec![
                "무료 SVG 카드뉴스".to_string(),
                "쇼츠/릴스 대본·SRT".to_string(),
                "FFmpeg 자동 합성 규격".to_string(),
            ],
            system_prompt: "유료 이미지/영상 API 비용 없이 서버 자체 템플릿으로 고클릭률 카드뉴스 썸네일과 15초 숏폼 자막(SRT)을 자동 생성한다.".to_string(),
        },
        StaffMember {
            id: "ops".to_string(),
            is_ceo: false,
            name: "박세팅".to_string(),
            avatar: "🔗".to_string(),
            role: "트래킹 & 브릿지 엔지니어".to_string(),
            stage: 3,
            status: "링크 세팅 대기".to_string(),
            tasks_done: 0,
            efficiency: 98,
            skills: vec![
                "Sub-ID 생성".to_string(),
                "브릿지 랜딩페이지".to_string(),
                "UTM 파라미터".to_string(),
            ],
            system_prompt: "채널별 고유 Sub-ID와 단축 리다이렉트 링크를 생성하고, 광고 종료 시 자동 대체 오퍼로 연결되도록 세팅한다.".to_string(),
        },
        StaffMember {
            id: "qa".to_string(),
            is_ceo: false,
            name: "윤검수".to_string(),
            avatar: "🛡️".to_string(),
            role: "검수 & 발행 총괄 (QA & Publisher)".to_string(),
            stage: 4,
            status: "검수/발행 대기".to_string(),
            tasks_done: 0,
            efficiency: 97,
            skills: vec![
                "금지어/규정 검수".to_string(),
                "공정위 문구 체크".to_string(),
                "텔레그램·웹훅 실발행".to_string(),
            ],
            system_prompt: "금지어(무조건, 100%, 완치 등), 대가성 표기, 링크 200 OK, 미디어 생성 여부를 전수 검사한다. 통과 시 텔레그램/웹훅으로 실제 발행하고 미달 시 반려한다.".to_string(),
        },
        StaffMember {
            id: "analyst".to_string(),
            is_ceo: false,
            name: "정데이터".to_string(),
            avatar: "📊".to_string(),
            role: "성과 분석가 (Growth & Postback)".to_string(),
            stage: 5,
            status: "Postback 대기".to_string(),
            tasks_done: 0,
            efficiency: 95,
            skills: vec![
                "S2S Postback 분석".to_string(),
                "채널별 EPC 최적화".to_string(),
                "저성과 중단".to_string(),
            ],
            system_prompt: "실시간 Postback 전환 데이터를 수집해 채널별 EPC를 계산하고, 전환이 우수한 오퍼를 사장실에 보고해 추가 확산을 요청한다.".to_string(),
        },
    ]
}

impl OfficeState {
    pub fn new(telegram_bot_token_set: bool, telegram_chat_id: String, webhook_url: String) -> Self {
        let mut state = Self {
            running: true,
            manual_qa: false,
            speed_ms: 1100,
            next_offer_idx: 0,
            campaign_seq: 101,
            staff: create_default_staff(),
            campaigns: Vec::new(),
            logs: Vec::new(),
            stats: OfficeStats::default(),
            publish_config: PublishChannelsConfig {
                telegram_enabled: telegram_bot_token_set && !telegram_chat_id.is_empty(),
                telegram_chat_id,
                telegram_bot_token_set,
                wp_enabled: false,
                wp_site_url: String::new(),
                wp_username: String::new(),
                wp_app_password_set: false,
                wp_post_status: "publish".to_string(),
                webhook_enabled: !webhook_url.is_empty(),
                webhook_url,
            },
            auto_schedule: crate::models::AutoScheduleConfig {
                enabled: false,
                feed_url: String::new(),
                daily_limit: 3,
                interval_minutes: 240,
                published_today: 0,
                last_run_at: None,
                last_feed_status: "대기 중 (시트 URL 미설정)".to_string(),
            },
        };
        state.push_log(
            "한대표(CEO)",
            "APEX CPA AI 마케팅 사무실(Rust Engine + 최미디어 + 실발행 모듈) 가동 시작!",
            "success",
        );
        state.inject_sample_offer(None);
        state
    }

    pub fn push_log(&mut self, actor: &str, message: impl Into<String>, tone: &str) {
        self.logs.insert(
            0,
            OfficeLog {
                time: now_hms(),
                actor: actor.to_string(),
                message: message.into(),
                tone: tone.to_string(),
            },
        );
        if self.logs.len() > 100 {
            self.logs.truncate(100);
        }
    }

    pub fn inject_sample_offer(&mut self, custom: Option<InjectOfferPayload>) -> Campaign {
        let sample = &SAMPLE_OFFERS[self.next_offer_idx % SAMPLE_OFFERS.len()];
        self.next_offer_idx += 1;

        let id = format!("CP-{}", self.campaign_seq);
        self.campaign_seq += 1;

        let title = custom
            .as_ref()
            .and_then(|c| c.title.clone())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| sample.title.to_string());
        let category = custom
            .as_ref()
            .and_then(|c| c.category.clone())
            .filter(|c| !c.trim().is_empty())
            .unwrap_or_else(|| sample.category.to_string());
        let payout = custom.as_ref().and_then(|c| c.payout).unwrap_or(sample.payout);
        let epc = custom.as_ref().and_then(|c| c.epc).unwrap_or(sample.epc);
        let channels: Vec<String> = sample.channels.iter().map(|s| (*s).to_string()).collect();

        let sub_id = format!("apex_{}", id.to_lowercase());
        let tracking_url = custom
            .as_ref()
            .and_then(|c| c.affiliate_url.clone())
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| format!("https://go.apex-cpa.kr/r/{}?subid={}", id.to_lowercase(), sub_id));

        let copy_draft = if sample.has_risk_word {
            format!(
                "[{}] 무조건 효과 보는 {}! 지금 신청하면 100% 혜택 지급. (자세히 보기)",
                category, title
            )
        } else {
            format!(
                "[{} 핵심 비교] {} — 실제 조건과 신청 전 체크포인트를 1분 요약으로 정리했습니다. ※ 본 포스팅은 제휴마케팅 활동의 일환으로 수수료를 제공받을 수 있습니다.",
                category, title
            )
        };

        let media = MediaAssets {
            card_headline: title.clone(),
            card_subtext: format!("{} · 예상 단가 ₩{}", category, payout),
            shortform_script: format!(
                "[0~3초 후킹] 아직도 {} 모르면 손해!\n[3~10초 핵심] 핵심 조건 3가지만 7초 만에 정리.\n[10~15초 CTA] 프로필/고정댓글 링크에서 지금 확인하세요.",
                title
            ),
            srt_subtitles: format!(
                "1\n00:00:00,000 --> 00:00:03,000\n아직도 {} 모르면 손해!\n\n2\n00:00:03,000 --> 00:00:10,000\n핵심 혜택과 조건 1분 요약\n\n3\n00:00:10,000 --> 00:00:15,000\n고정댓글 링크에서 바로 확인하세요\n",
                title
            ),
            rendered: false,
        };

        let mut campaign = Campaign {
            id: id.clone(),
            title: title.clone(),
            category,
            payout,
            epc,
            channels,
            stage: 0,
            status: CampaignStatus::InProgress,
            sub_id,
            tracking_url,
            copy_draft,
            media,
            qa_checks: QaChecklist {
                forbidden_words_ok: true,
                disclosure_tag_ok: true,
                link_health_ok: true,
                media_ready_ok: false,
                note: "제작 대기".to_string(),
            },
            publish_results: Vec::new(),
            created_at: now_hms(),
            published_at: None,
        };
        campaign.qa_checks = evaluate_qa(&campaign);

        if let Some(scout) = self.staff.iter_mut().find(|s| s.id == "scout") {
            scout.tasks_done += 1;
            scout.status = format!("오퍼 발굴: {}", id);
        }
        self.push_log(
            "서탐색(오퍼헌터)",
            format!("신규 고효율 오퍼 [{}] 발굴 (단가 ₩{}, EPC ₩{})", title, payout, epc),
            "info",
        );

        self.campaigns.insert(0, campaign.clone());
        if self.campaigns.len() > 60 {
            self.campaigns.truncate(60);
        }
        campaign
    }

    /// 틱 실행: 만약 검수 통과 후 실제 외부 발행이 필요하면 해당 캠페인 ID를 반환
    pub fn tick(&mut self) -> Option<String> {
        let mut newly_published_id: Option<String> = None;
        if !self.running {
            return None;
        }

        let target_idx = self
            .campaigns
            .iter()
            .rposition(|c| c.status == CampaignStatus::InProgress);

        if let Some(idx) = target_idx {
            let stage = self.campaigns[idx].stage;
            let camp_id = self.campaigns[idx].id.clone();

            match stage {
                0 => {
                    self.campaigns[idx].stage = 1;
                    let channels = self.campaigns[idx].channels.join(", ");
                    if let Some(copy) = self.staff.iter_mut().find(|s| s.id == "copy") {
                        copy.tasks_done += 1;
                        copy.status = format!("카피 작성: {}", camp_id);
                    }
                    self.push_log(
                        "강카피(카피라이터)",
                        format!("{} [{}] 맞춤형 원고 초안 생성 완료", camp_id, channels),
                        "info",
                    );
                }
                1 => {
                    self.campaigns[idx].stage = 2;
                    self.campaigns[idx].media.rendered = true;
                    self.stats.media_generated += 1;
                    if let Some(media) = self.staff.iter_mut().find(|s| s.id == "media") {
                        media.tasks_done += 1;
                        media.status = format!("카드뉴스·숏폼 생성: {}", camp_id);
                    }
                    self.push_log(
                        "최미디어(미디어제작)",
                        format!("🎨 {} 무료 SVG 카드뉴스 썸네일 & 15초 숏폼 자막(SRT) 생성 완료", camp_id),
                        "info",
                    );
                }
                2 => {
                    self.campaigns[idx].stage = 3;
                    let sub_id = self.campaigns[idx].sub_id.clone();
                    if let Some(ops) = self.staff.iter_mut().find(|s| s.id == "ops") {
                        ops.tasks_done += 1;
                        ops.status = format!("링크 세팅: {}", camp_id);
                    }
                    self.push_log(
                        "박세팅(트래킹)",
                        format!("{} Sub-ID({}) 및 브릿지 링크 세팅 완료", camp_id, sub_id),
                        "info",
                    );
                }
                3 => {
                    self.campaigns[idx].stage = 4;
                    if let Some(qa) = self.staff.iter_mut().find(|s| s.id == "qa") {
                        qa.status = format!("검수 중: {}", camp_id);
                    }
                    if self.manual_qa {
                        self.campaigns[idx].qa_checks = evaluate_qa(&self.campaigns[idx]);
                        self.campaigns[idx].status = CampaignStatus::PendingQa;
                        self.push_log(
                            "윤검수(QA·발행)",
                            format!("{} 자동 검수 완료 → 사용자 수동 승인 대기 중", camp_id),
                            "warn",
                        );
                    } else if self.run_qa_and_publish(idx) {
                        newly_published_id = Some(camp_id);
                    }
                }
                4 => {
                    self.finalize_publish(idx);
                    newly_published_id = Some(camp_id);
                }
                _ => {}
            }
        }

        let published_epcs: Vec<u64> = self
            .campaigns
            .iter()
            .filter(|c| c.status == CampaignStatus::Published)
            .map(|c| c.epc)
            .collect();

        if !published_epcs.is_empty() {
            let pick_epc = published_epcs[self.stats.clicks as usize % published_epcs.len()];
            let new_clicks = 4;
            let earned = new_clicks * pick_epc;
            self.stats.clicks += new_clicks;
            self.stats.revenue += earned;
            if let Some(analyst) = self.staff.iter_mut().find(|s| s.id == "analyst") {
                analyst.tasks_done += 1;
                analyst.status = format!("성과 추적: +₩{}", earned);
            }
        }

        newly_published_id
    }

    fn run_qa_and_publish(&mut self, idx: usize) -> bool {
        let checks = evaluate_qa(&self.campaigns[idx]);
        self.campaigns[idx].qa_checks = checks.clone();

        if let Some(qa) = self.staff.iter_mut().find(|s| s.id == "qa") {
            qa.tasks_done += 1;
        }

        if checks.forbidden_words_ok
            && checks.disclosure_tag_ok
            && checks.link_health_ok
            && checks.media_ready_ok
        {
            self.finalize_publish(idx);
            true
        } else {
            self.campaigns[idx].status = CampaignStatus::Rejected;
            self.stats.rejected += 1;
            let camp_id = self.campaigns[idx].id.clone();
            if let Some(qa) = self.staff.iter_mut().find(|s| s.id == "qa") {
                qa.status = format!("반려 처리: {}", camp_id);
            }
            self.push_log(
                "윤검수(QA·발행)",
                format!("❌ {} 반려: {} → 강카피에게 재작성 요청", camp_id, checks.note),
                "error",
            );
            false
        }
    }

    fn finalize_publish(&mut self, idx: usize) {
        self.campaigns[idx].stage = 5;
        self.campaigns[idx].status = CampaignStatus::Published;
        self.campaigns[idx].published_at = Some(now_hms());
        self.stats.published += 1;

        let camp_id = self.campaigns[idx].id.clone();
        let title = self.campaigns[idx].title.clone();
        let channels = self.campaigns[idx].channels.join(" / ");

        if let Some(qa) = self.staff.iter_mut().find(|s| s.id == "qa") {
            qa.status = format!("발행 완료: {}", camp_id);
        }
        if let Some(ceo) = self.staff.iter_mut().find(|s| s.id == "ceo") {
            ceo.tasks_done += 1;
        }
        self.push_log(
            "윤검수(QA·발행)",
            format!("🚀 {} [{}] 검수 통과 및 {} 발행 완료!", camp_id, title, channels),
            "success",
        );
    }

    pub fn approve_campaign(&mut self, id: &str) -> bool {
        if let Some(idx) = self.campaigns.iter().position(|c| c.id == id) {
            self.campaigns[idx].qa_checks.forbidden_words_ok = true;
            self.campaigns[idx].qa_checks.disclosure_tag_ok = true;
            self.campaigns[idx].qa_checks.media_ready_ok = true;
            self.campaigns[idx].media.rendered = true;
            self.campaigns[idx].qa_checks.note = "수동 승인 완료".to_string();
            self.finalize_publish(idx);
            return true;
        }
        false
    }

    pub fn fix_and_publish_campaign(&mut self, id: &str) -> bool {
        if let Some(idx) = self.campaigns.iter().position(|c| c.id == id) {
            let cat = self.campaigns[idx].category.clone();
            let title = self.campaigns[idx].title.clone();
            self.campaigns[idx].copy_draft = format!(
                "[{} 가이드] {} — 핵심 조건과 혜택을 객관적으로 정리했습니다. ※ 본 포스팅은 제휴마케팅 활동의 일환으로 수수료를 제공받을 수 있습니다.",
                cat, title
            );
            self.campaigns[idx].media.rendered = true;
            self.campaigns[idx].qa_checks = evaluate_qa(&self.campaigns[idx]);
            if self.campaigns[idx].status != CampaignStatus::Published {
                self.finalize_publish(idx);
            }
            self.push_log(
                "윤검수(QA·발행)",
                format!("✨ {} 금지어/공정위 문구 자동 교정 후 재발행 완료", id),
                "success",
            );
            return true;
        }
        false
    }

    pub fn reject_campaign(&mut self, id: &str) -> bool {
        if let Some(idx) = self.campaigns.iter().position(|c| c.id == id) {
            self.campaigns[idx].status = CampaignStatus::Rejected;
            self.campaigns[idx].qa_checks.note = "운영자 수동 반려".to_string();
            self.stats.rejected += 1;
            self.push_log("윤검수(QA·발행)", format!("❌ {} 수동 반려 처리됨", id), "error");
            return true;
        }
        false
    }

    pub fn hire_staff(&mut self, payload: HireStaffPayload) -> StaffMember {
        let new_member = StaffMember {
            id: format!("custom_{}", self.staff.len() + 1),
            is_ceo: false,
            name: payload.name,
            avatar: "🤖".to_string(),
            role: payload.role,
            stage: payload.stage,
            status: "배치 완료".to_string(),
            tasks_done: 0,
            efficiency: 95,
            skills: payload.skills,
            system_prompt: payload.system_prompt,
        };
        self.push_log(
            "한대표(CEO)",
            format!("신규 AI 직원 [{} - {}] 채용 및 부서 배치 완료!", new_member.name, new_member.role),
            "success",
        );
        self.staff.push(new_member.clone());
        new_member
    }

    pub fn update_staff_prompt(&mut self, id: &str, prompt: String) -> bool {
        if let Some(s) = self.staff.iter_mut().find(|x| x.id == id) {
            s.system_prompt = prompt;
            let name = s.name.clone();
            let role = s.role.clone();
            self.push_log(
                "한대표(CEO)",
                format!("{}({})의 시스템 지침이 업데이트되었습니다.", name, role),
                "info",
            );
            return true;
        }
        false
    }
}

pub fn evaluate_qa(campaign: &Campaign) -> QaChecklist {
    let has_forbidden = FORBIDDEN_WORDS
        .iter()
        .any(|w| campaign.copy_draft.contains(w));
    let has_disclosure = campaign.copy_draft.contains("수수료를 제공");
    let link_ok = campaign.tracking_url.starts_with("https://") && !campaign.sub_id.is_empty();
    let media_ok = campaign.media.rendered;

    let note = if has_forbidden {
        "금지어(무조건/100%/완치 등) 감지".to_string()
    } else if !has_disclosure {
        "공정위 대가성 문구 누락".to_string()
    } else if !link_ok {
        "트래킹 링크 유효성 오류".to_string()
    } else if !media_ok {
        "미디어(카드뉴스/숏폼) 미생성".to_string()
    } else {
        "규정·금지어·링크·미디어 모두 정상 통과".to_string()
    };

    QaChecklist {
        forbidden_words_ok: !has_forbidden,
        disclosure_tag_ok: has_disclosure,
        link_health_ok: link_ok,
        media_ready_ok: media_ok,
        note,
    }
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn render_card_svg(campaign: &Campaign) -> String {
    let cat = escape_xml(&campaign.category);
    let title = escape_xml(&campaign.media.card_headline);
    let sub = escape_xml(&campaign.media.card_subtext);
    let id = escape_xml(&campaign.id);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="420" viewBox="0 0 800 420">
  <defs>
    <linearGradient id="bg" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#0f172a"/>
      <stop offset="100%" stop-color="#1e293b"/>
    </linearGradient>
    <linearGradient id="accent" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#3b82f6"/>
      <stop offset="100%" stop-color="#10b981"/>
    </linearGradient>
  </defs>
  <rect width="800" height="420" rx="20" fill="url(#bg)"/>
  <rect x="36" y="36" width="140" height="34" rx="17" fill="#1d4ed8"/>
  <text x="106" y="58" text-anchor="middle" font-family="sans-serif" font-size="15" font-weight="700" fill="#ffffff">{cat}</text>
  <text x="760" y="58" text-anchor="end" font-family="monospace" font-size="14" fill="#94a3b8">APEX CPA · {id}</text>
  <text x="36" y="155" font-family="sans-serif" font-size="34" font-weight="800" fill="#f8fafc">{title}</text>
  <text x="36" y="210" font-family="sans-serif" font-size="20" fill="#cbd5e1">{sub}</text>
  <rect x="36" y="270" width="260" height="52" rx="12" fill="url(#accent)"/>
  <text x="166" y="303" text-anchor="middle" font-family="sans-serif" font-size="18" font-weight="700" fill="#ffffff">핵심 조건 지금 확인하기 →</text>
  <text x="36" y="378" font-family="sans-serif" font-size="13" fill="#64748b">※ 제휴마케팅 활동의 일환으로 수수료를 제공받을 수 있습니다.</text>
</svg>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_staff_includes_ceo_media_and_qa_publisher() {
        let staff = create_default_staff();
        assert!(staff.iter().any(|s| s.is_ceo));
        assert!(staff.iter().any(|s| s.id == "media" && s.name == "최미디어"));
        assert!(staff.iter().any(|s| s.id == "qa" && s.role.contains("검수")));
        assert_eq!(staff.len(), 7);
    }

    #[test]
    fn qa_detects_forbidden_words_and_auto_fix_passes() {
        let mut state = OfficeState::new(false, String::new(), String::new());
        state.next_offer_idx = 3; // 다이어트 유산균 (has_risk_word = true)
        let camp = state.inject_sample_offer(None);
        assert!(!camp.qa_checks.forbidden_words_ok);

        assert!(state.fix_and_publish_campaign(&camp.id));
        let updated = state.campaigns.iter().find(|c| c.id == camp.id).unwrap();
        assert_eq!(updated.status, CampaignStatus::Published);
        assert!(updated.qa_checks.forbidden_words_ok);
        assert!(updated.qa_checks.disclosure_tag_ok);
        assert!(updated.qa_checks.media_ready_ok);

        let svg = render_card_svg(updated);
        assert!(svg.contains("<svg"));
        assert!(svg.contains(&updated.id));
    }
}
