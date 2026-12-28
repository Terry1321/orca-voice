use crate::logger;
use crate::plugins::orca::cli::{DispatchResult, NeedsYouFetchResult, NeedsYouItem};
use crate::session::handed_over::{now_secs, Standing};
use crate::session::{VoiceState, VoiceStateMachine};
use crate::session::reading::PostToastAction;
use serde_json::json;
use std::time::{Duration, Instant};

const REVIEW_HINT: &str = "可说「第一个~第六个 / 其他 / 上一个 / 下一个 / 往下翻 / 关闭」或点击";

impl VoiceStateMachine {
    pub fn enter_loading_needs_you(&mut self, new_epoch: u64, reason: &str) {
        self.epoch = new_epoch;
        self.live_text.clear();
        self.pending_prompt.clear();
        self.selected_bot = None;
        self.return_to_reading_bot = None;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.needs_you_items.clear();
        self.needs_you_index = 0;
        self.needs_you_reply_text.clear();
        self.needs_you_reply_option_index = None;
        self.failed_hosts.clear();
        self.status_hint = "正在拉取全端待处理任务...".to_string();
        self.set_state(VoiceState::LoadingNeedsYou, reason);
    }

    /// What the open item needs, in front of what can be said.
    fn review_hint(&self) -> String {
        let item = self.needs_you_items.get(self.needs_you_index);
        match item.map(|it| self.handed_over.standing(it, now_secs())) {
            Some(Standing::Overdue(minutes)) => format!("已转交 {minutes} 分钟，对方未签收 · {REVIEW_HINT}"),
            _ => REVIEW_HINT.to_string(),
        }
    }

    pub fn apply_needs_you_fetched(
        &mut self,
        epoch: u64,
        res: Result<NeedsYouFetchResult, String>,
    ) -> bool {
        if epoch != self.epoch || self.state != VoiceState::LoadingNeedsYou {
            return false;
        }
        match res {
            Ok(fetched) => {
                let total_raw = fetched.items.len();
                let now = now_secs();
                let taken = self.handed_over.refresh(&fetched, now);
                let news = if taken.is_empty() { String::new() } else { format!("{} 已签收，处理中", taken.join("、")) };
                let filtered: Vec<NeedsYouItem> = fetched
                    .items
                    .into_iter()
                    .filter(|it| self.handed_over.standing(it, now) != Standing::Waiting)
                    .collect();
                self.failed_hosts = fetched.failed_hosts;
                let waiting = total_raw - filtered.len();
                logger::log_event(
                    "needs_you_fetched",
                    json!({
                        "epoch": epoch,
                        "count": filtered.len(),
                        "filtered_recent": waiting,
                        "taken": taken.len(),
                        "failed_hosts": self.failed_hosts,
                    }),
                );
                if filtered.is_empty() {
                    self.toast_ok = self.failed_hosts.is_empty();
                    self.toast_text = if self.failed_hosts.is_empty() && waiting > 0 {
                        format!("没有新的待处理 · {waiting} 项已转交，等待对方签收")
                    } else if self.failed_hosts.is_empty() {
                        "目前没有需要你处理的任务".to_string()
                    } else {
                        format!(
                            "在线主机暂无待办（{} 离线或超时）",
                            self.failed_hosts.join("、")
                        )
                    };
                    if !news.is_empty() {
                        self.toast_text = format!("{news} · {}", self.toast_text);
                    }
                    self.toast_until = Some(Instant::now() + Duration::from_millis(2400));
                    self.set_state(VoiceState::Toast, "needs_you_empty");
                    return true;
                }
                self.needs_you_items = filtered;
                self.needs_you_index = 0;
                self.needs_you_reply_text.clear();
                self.needs_you_reply_option_index = None;
                self.status_hint = if self.failed_hosts.is_empty() {
                    self.review_hint()
                } else {
                    format!(
                        "{} 离线，仅显示在线主机 · 可说编号或点击",
                        self.failed_hosts.join("、")
                    )
                };
                if !news.is_empty() {
                    self.status_hint = format!("{news} · {}", self.status_hint);
                }
                self.set_state(VoiceState::ReviewingNeedsYou, "needs_you_loaded");
                true
            }
            Err(e) => {
                logger::log_event("needs_you_fetch_error", json!({ "epoch": epoch, "error": e }));
                self.toast_ok = false;
                self.toast_text = format!("拉取待处理任务失败：{}", e);
                self.toast_until = Some(Instant::now() + Duration::from_millis(2400));
                self.set_state(VoiceState::Toast, "needs_you_fetch_error");
                true
            }
        }
    }

    pub fn needs_you_next(&mut self) -> bool {
        if self.state != VoiceState::ReviewingNeedsYou || self.needs_you_items.is_empty() {
            return false;
        }
        self.last_activity_at = Instant::now();
        if self.needs_you_items.len() == 1 {
            self.status_hint = "当前只有 1 条待处理任务 · 可直接选编号或点「其他」".to_string();
            return true;
        }
        self.needs_you_index = (self.needs_you_index + 1) % self.needs_you_items.len();
        self.status_hint = self.review_hint();
        true
    }

    pub fn needs_you_prev(&mut self) -> bool {
        if self.state != VoiceState::ReviewingNeedsYou || self.needs_you_items.is_empty() {
            return false;
        }
        self.last_activity_at = Instant::now();
        if self.needs_you_items.len() == 1 {
            self.status_hint = "当前只有 1 条待处理任务 · 可直接选编号或点「其他」".to_string();
            return true;
        }
        let n = self.needs_you_items.len();
        self.needs_you_index = (self.needs_you_index + n - 1) % n;
        self.status_hint = self.review_hint();
        true
    }

    pub fn start_needs_you_custom_reply(&mut self, new_epoch: u64) -> bool {
        if !matches!(
            self.state,
            VoiceState::ReviewingNeedsYou | VoiceState::ConfirmingNeedsYouReply
        ) || self.needs_you_items.is_empty()
        {
            return false;
        }
        self.epoch = new_epoch;
        self.live_text.clear();
        self.needs_you_reply_option_index = None;
        self.wetype_active = true;
        self.wake_via_hotkey = false;
        let now = Instant::now();
        self.listening_started_at = Some(now);
        self.speech_started_in_listening = false;
        self.listening_speech_run_ms = 0;
        self.last_speech_at = None;
        self.last_tick_at = Some(now);
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.dictation_channel = "pending".to_string();
        self.dictation_channel_note = "正在启动微信语音...".to_string();
        self.status_hint = "请直接说出你的自定义回复（说完停顿 1.8 秒自动整理）".to_string();
        self.set_state(VoiceState::ListeningNeedsYouCustom, "needs_you_custom_listen");
        true
    }

    pub fn select_needs_you_option(&mut self, index: usize, new_epoch_if_custom: u64) -> bool {
        if self.state != VoiceState::ReviewingNeedsYou || self.needs_you_items.is_empty() {
            return false;
        }
        self.last_activity_at = Instant::now();
        if index == 0 {
            return self.start_needs_you_custom_reply(new_epoch_if_custom);
        }
        let item = match self.needs_you_items.get(self.needs_you_index) {
            Some(it) => it.clone(),
            None => return false,
        };
        if let Some(opt) = item.options.iter().find(|o| o.index == index) {
            self.needs_you_reply_text = opt.label.clone();
            self.needs_you_reply_option_index = Some(index);
            self.enter_confirming_needs_you_reply("needs_you_option_selected");
            return true;
        }
        self.status_hint = format!(
            "当前任务共有 {} 个选项，请说有效编号或「其他」",
            item.options.len()
        );
        true
    }

    pub(crate) fn enter_confirming_needs_you_reply(&mut self, reason: &str) {
        let is_hr = self
            .needs_you_items
            .get(self.needs_you_index)
            .map(|it| self.cfg.is_high_risk(&it.bot_name))
            .unwrap_or(false);
        self.status_hint = if is_hr {
            "生产环境 · 请说「确认发送 / 继续说 / 重选 / 关闭」或点击「确认发送」".to_string()
        } else {
            "请说「确认发送 / 继续说 / 重选 / 关闭」或点击「确认发送」".to_string()
        };
        self.set_state(VoiceState::ConfirmingNeedsYouReply, reason);
    }

    pub fn needs_you_back_to_options(&mut self) -> bool {
        if self.state != VoiceState::ConfirmingNeedsYouReply {
            return false;
        }
        self.status_hint = self.review_hint();
        self.set_state(VoiceState::ReviewingNeedsYou, "needs_you_back_to_options");
        true
    }

    pub fn prepare_needs_you_send(
        &mut self,
        edited_text: &str,
        epoch: u64,
    ) -> Option<(u64, NeedsYouItem, String)> {
        if self.state != VoiceState::ConfirmingNeedsYouReply || epoch != self.epoch {
            return None;
        }
        let body = edited_text.trim().to_string();
        if body.is_empty() {
            self.status_hint = "回复内容为空，请输入或点「重选」".to_string();
            return None;
        }
        let item = self.needs_you_items.get(self.needs_you_index)?.clone();
        let dedup_key = format!("needs_you:{}#{}", item.bot_name, item.number);
        let norm_body = crate::llama::strip_punct_and_space(&body);
        if let Some((ref prev_k, ref prev_b, prev_at)) = self.last_sent {
            if prev_k == &dedup_key
                && prev_b == &norm_body
                && prev_at.elapsed() < Duration::from_secs(self.cfg.dedup_window_sec)
            {
                self.toast_ok = false;
                self.toast_text = format!(
                    "{}秒内已提交过相同批复，已拦截防重发",
                    self.cfg.dedup_window_sec
                );
                self.toast_until = Some(Instant::now() + Duration::from_millis(2000));
                self.set_state(VoiceState::Toast, "needs_you_dedup_blocked");
                return None;
            }
        }
        self.needs_you_reply_text = body.clone();
        self.status_hint = format!("正在发送批复给 {}...", item.bot_name);
        self.pending_send_dedup = Some((dedup_key, norm_body));
        self.pending_replied = Some(item.clone());
        self.set_state(VoiceState::Sending, "needs_you_confirmed_send");
        Some((epoch, item, body))
    }

    pub fn on_needs_you_send_finished(&mut self, epoch: u64, res: DispatchResult) -> bool {
        if epoch != self.epoch || self.state != VoiceState::Sending {
            return false;
        }
        let pending_dedup = self.pending_send_dedup.take();
        let pending_replied = self.pending_replied.take();

        if !res.ok {
            self.status_hint = format!("{}（可立即重试或关闭）", res.message);
            self.set_state(
                VoiceState::ConfirmingNeedsYouReply,
                "needs_you_send_failed_retryable",
            );
            return true;
        }

        if let Some((k, b)) = pending_dedup {
            self.last_sent = Some((k, b, Instant::now()));
        }
        if let Some(item) = pending_replied {
            self.handed_over.add(&item, now_secs());
        }

        if self.needs_you_index < self.needs_you_items.len() {
            self.needs_you_items.remove(self.needs_you_index);
        }
        self.needs_you_reply_text.clear();
        self.needs_you_reply_option_index = None;
        if self.needs_you_items.is_empty() {
            self.toast_ok = true;
            self.toast_text = res.message;
            self.toast_until = Some(Instant::now() + Duration::from_millis(2000));
            self.post_toast_action = if self.cfg.continuous_listen_sec > 0 {
                PostToastAction::ContinuousPalette
            } else {
                PostToastAction::Standby
            };
            self.set_state(VoiceState::Toast, "needs_you_all_forwarded");
            return true;
        }
        if self.needs_you_index >= self.needs_you_items.len() {
            self.needs_you_index = 0;
        }
        self.status_hint = format!("{} · 可继续处理下一条", res.message);
        self.set_state(VoiceState::ReviewingNeedsYou, "needs_you_advance_next");
        true
    }
}
