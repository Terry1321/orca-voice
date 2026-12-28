use crate::logger;
use crate::plugins::orca::cli::{BotEntry, DispatchResult};
use crate::session::{VoiceState, VoiceStateMachine};
use crate::session::switch::{ACTION_APP_CONTROL, ACTION_SWITCH_APP, ACTION_WECHAT_CONTACT};
use super::control::AppReadingMode;
use serde_json::json;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum PostToastAction {
    Standby,
    ReturnReading(BotEntry),
    ContinuousPalette,
    /// Back to the bar the request came from.
    Bar(AppReadingMode),
}

impl VoiceStateMachine {
    /// v6.1.2: Enter numbered 1..6 bot picker for in-place viewing switch (NEVER launches WeType!).
    pub fn enter_choosing_bot_to_open(&mut self, new_epoch: u64, reason: &str) {
        self.epoch = new_epoch;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.toast_until = None;
        self.last_sent_bot = None;
        self.return_to_reading_bot = None;
        self.status_hint =
            "选择要切换查看的机器人 · 说「第一个~第六个 / 一号~六号 / 关闭」".to_string();
        self.set_state(VoiceState::ChoosingBotToOpen, reason);
    }

    /// v6.1.1: Enter OpeningBot state (in-place main window switch via UI bridge, 6s watchdog).
    pub fn enter_opening_bot(&mut self, new_epoch: u64, bot: BotEntry, reason: &str) {
        self.epoch = new_epoch;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.toast_until = None;
        self.last_sent_bot = None;
        self.return_to_reading_bot = None;
        self.selected_bot = Some(bot.clone());
        self.status_hint = format!("正在切到 {} 主聊天页...", bot.name);
        self.set_state(VoiceState::OpeningBot, reason);
    }

    /// v6.1.1: Enter compact no-activate ReadingOrcaChat bar (35s auto-idle, reset on every scroll/switch).
    pub fn enter_reading_orca_chat(
        &mut self,
        new_epoch: u64,
        bot: Option<BotEntry>,
        reason: &str,
    ) {
        self.epoch = new_epoch;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.toast_until = None;
        self.last_sent_bot = None;
        self.return_to_reading_bot = None;
        self.reading_bot = bot.clone();
        self.selected_bot = bot.clone();
        self.status_hint = match &bot {
            Some(b) => format!(
                "正在看：{} · 说「上 / 下 / 到底部 / 切机器人 / 说话 / 关闭」",
                b.name
            ),
            None => "Orca 页面滚动 · 说「上 / 下 / 到底部 / 切机器人 / 关闭」".to_string(),
        };
        self.set_state(VoiceState::ReadingOrcaChat, reason);
    }

    /// Handle three-state `OrcaActionResult` reported back by UI `OrcaMainWindowBridge`.
    /// Returns `(state_changed, caption_receipt, is_warning)`.
    pub fn on_orca_action_result(
        &mut self,
        epoch: u64,
        action: &str,
        ok: bool,
        status: &str,
        bot_name: &str,
        detail: &str,
    ) -> (bool, String, bool) {
        logger::log_event(
            "orca_inplace_action_result",
            json!({
                "epoch": epoch,
                "current_epoch": self.epoch,
                "state": self.state.as_str(),
                "action": action,
                "ok": ok,
                "status": status,
                "bot_name": bot_name,
                "detail": detail,
            }),
        );

        if matches!(action, ACTION_SWITCH_APP | ACTION_WECHAT_CONTACT) {
            let (changed, receipt) = self.on_switch_result(epoch, action, ok, detail);
            return (changed, receipt, !ok);
        }
        if action == ACTION_APP_CONTROL {
            return self.on_control_result(epoch, ok, status, detail);
        }

        if action == "switch_bot" {
            if epoch != self.epoch
                || !matches!(self.state, VoiceState::OpeningBot | VoiceState::ReadingOrcaChat)
            {
                return (false, String::new(), false);
            }
            if ok {
                let resolved = self
                    .selected_bot
                    .clone()
                    .filter(|b| bot_name.is_empty() || b.name == bot_name)
                    .or_else(|| self.bots.iter().find(|b| b.name == bot_name).cloned())
                    .or_else(|| self.selected_bot.clone());
                let label = resolved
                    .as_ref()
                    .map(|b| b.name.as_str())
                    .unwrap_or(bot_name)
                    .to_string();
                self.enter_reading_orca_chat(epoch, resolved, "inplace_switch_ok");
                return (true, format!("已切到 {} 主聊天页", label), false);
            }
            // Fail-closed: NEVER silently open a new window; show honest error Toast!
            self.last_sent_bot = None;
            self.toast_ok = false;
            self.toast_text = if detail.trim().is_empty() {
                format!("切到 {} 失败", bot_name)
            } else {
                detail.trim().to_string()
            };
            self.toast_until = Some(Instant::now() + Duration::from_millis(2800));
            self.set_state(VoiceState::Toast, "inplace_switch_failed");
            return (true, String::new(), true);
        }

        if matches!(
            action,
            "scroll_up" | "scroll_down" | "scroll_top" | "scroll_bottom"
        ) {
            if epoch != self.epoch || self.state != VoiceState::ReadingOrcaChat {
                return (false, String::new(), false);
            }
            self.last_activity_at = Instant::now();
            if ok {
                let receipt = match (action, status) {
                    ("scroll_up" | "scroll_top", "at_boundary") => "已到顶部".to_string(),
                    ("scroll_down" | "scroll_bottom", "at_boundary") => "已到底部".to_string(),
                    ("scroll_top", _) => "已回顶部".to_string(),
                    ("scroll_bottom", _) => "已滚到底部".to_string(),
                    ("scroll_up", _) => "已向上翻页".to_string(),
                    _ => "已向下翻页".to_string(),
                };
                return (false, receipt, status == "at_boundary");
            }
            let warn = if detail.trim().is_empty() {
                "滚动失败".to_string()
            } else {
                detail.trim().to_string()
            };
            return (false, warn, true);
        }

        (false, String::new(), false)
    }

    /// Start speaking from ReadingOrcaChat ("回复 / 说话" or clicking `说话` pill).
    /// Records `return_to_reading_bot` so post-send 2s Toast returns directly to `ReadingOrcaChat`!
    pub fn start_speak_from_reading(&mut self, new_epoch: u64, reason: &str) -> bool {
        if self.state != VoiceState::ReadingOrcaChat {
            return false;
        }
        if let Some(bot) = self.reading_bot.clone() {
            self.return_to_reading_bot = Some(bot.clone());
            self.wake_with_preselected_bot(new_epoch, bot, reason);
        } else {
            self.wake_command_palette(new_epoch, false, reason);
        }
        true
    }

    /// v6.2.0: Decide post-Toast transition after a successful bot send.
    /// Strictly verifies `rbot.name == selected_bot.name` so cross-bot switches NEVER jump back to an old reading bot!
    pub(crate) fn compute_post_send_toast_action(&mut self) -> PostToastAction {
        let sent_name = self.selected_bot.as_ref().map(|b| b.name.as_str());
        if let Some(rbot) = self.return_to_reading_bot.take() {
            if sent_name == Some(rbot.name.as_str()) {
                return PostToastAction::ReturnReading(rbot);
            }
        }
        if self.cfg.continuous_listen_sec > 0 {
            PostToastAction::ContinuousPalette
        } else {
            PostToastAction::Standby
        }
    }

    /// v6.2.0: Enter no-activate continuous conversation CommandPalette after Toast (NEVER launches WeType!).
    pub fn enter_continuous_command_palette(&mut self, new_epoch: u64, reason: &str) {
        self.epoch = new_epoch;
        self.live_text.clear();
        self.pending_prompt.clear();
        self.selected_bot = None;
        self.reading_bot = None;
        self.return_to_reading_bot = None;
        self.last_sent_bot = None;
        self.toast_until = None;
        self.wetype_active = false;
        self.wake_via_hotkey = false;
        self.listening_started_at = None;
        self.speech_started_in_listening = false;
        self.listening_speech_run_ms = 0;
        self.last_speech_at = None;
        self.last_tick_at = None;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.dictation_channel = "pending".to_string();
        self.dictation_channel_note.clear();
        self.continuous_mode = true;
        let secs = self.cfg.continuous_listen_sec;
        self.status_hint = format!("连续对话中（{}s 无操作自动休眠）· 直接说命令或「关闭」", secs);
        self.set_state(VoiceState::CommandPalette, reason);
    }

    /// Validate & transition to `Sending` WITHOUT prematurely locking `last_sent` (P1 CE-4).
    /// `last_sent` is committed ONLY on `res.ok == true` inside `on_send_finished`!
    pub fn prepare_confirmed_send(
        &mut self,
        edited_text: &str,
        epoch: u64,
    ) -> Option<(u64, BotEntry, String)> {
        if self.state != VoiceState::PreviewConfirm || epoch != self.epoch {
            return None;
        }
        let body = edited_text.trim().to_string();
        if body.is_empty() {
            self.status_hint = "正文为空，请输入内容或点重说".to_string();
            return None;
        }
        let bot = match self.selected_bot.clone() {
            Some(b) => b,
            None => {
                self.pending_prompt = body;
                self.enter_choosing_bot("confirm_without_bot");
                return None;
            }
        };

        let norm_body = crate::llama::strip_punct_and_space(&body);
        if let Some((ref prev_bot, ref prev_body, prev_at)) = self.last_sent {
            if prev_bot == &bot.name
                && prev_body == &norm_body
                && prev_at.elapsed() < Duration::from_secs(self.cfg.dedup_window_sec)
            {
                logger::log_event(
                    "dedup_blocked",
                    json!({
                        "bot": bot.name,
                        "body_preview": body.chars().take(32).collect::<String>(),
                        "elapsed_ms": prev_at.elapsed().as_millis() as u64,
                    }),
                );
                self.toast_ok = false;
                self.toast_text = format!(
                    "{}秒内已发过相同内容，已拦截防重发",
                    self.cfg.dedup_window_sec
                );
                self.toast_until = Some(Instant::now() + Duration::from_millis(2200));
                self.set_state(VoiceState::Toast, "dedup_blocked");
                return None;
            }
        }

        self.pending_prompt = body.clone();
        self.status_hint = format!("正在发送给 {}...", bot.name);
        self.pending_send_dedup = Some((bot.name.clone(), norm_body));
        self.set_state(VoiceState::Sending, "user_confirmed_send");
        Some((epoch, bot, body))
    }

    pub fn on_send_finished(&mut self, epoch: u64, res: DispatchResult) -> bool {
        if epoch != self.epoch || self.state != VoiceState::Sending {
            return false;
        }
        let pending_dedup = self.pending_send_dedup.take();
        if res.ok {
            if let Some((k, b)) = pending_dedup {
                self.last_sent = Some((k, b, Instant::now()));
            }
            self.last_sent_bot = self.selected_bot.clone();
            self.toast_ok = true;
            self.toast_text = res.message;
            self.toast_until = Some(Instant::now() + Duration::from_millis(2000));
            self.post_toast_action = self.compute_post_send_toast_action();
            self.set_state(VoiceState::Toast, "send_ok");
        } else {
            // Keep PreviewConfirm with text intact so user can retry immediately (0s lockout)!
            self.status_hint = format!("{}（可直接点「确认发送」重试或关闭）", res.message);
            self.set_state(VoiceState::PreviewConfirm, "send_failed_retryable");
        }
        true
    }

    /// v6.2.0: Execute deterministic post-Toast transition when 2s Toast finishes.
    pub(crate) fn on_toast_expired(&mut self) {
        let act = std::mem::replace(&mut self.post_toast_action, PostToastAction::Standby);
        let next_ep = self.epoch + 1;
        match act {
            PostToastAction::ReturnReading(rbot) => {
                self.enter_reading_orca_chat(next_ep, Some(rbot), "toast_return_reading_orca_chat");
            }
            PostToastAction::Bar(mode) => {
                self.epoch = next_ep;
                self.enter_reading_app(mode, "toast_return_bar");
            }
            PostToastAction::ContinuousPalette if self.cfg.continuous_listen_sec > 0 => {
                self.enter_continuous_command_palette(next_ep, "toast_continuous_palette");
            }
            _ => {
                self.cancel_to_standby(next_ep, "toast_auto_dismiss");
            }
        }
    }
}
