use crate::logger;
use crate::orca_cli::BotEntry;
use crate::state_machine::{VoiceState, VoiceStateMachine};
use serde_json::json;
use std::time::{Duration, Instant};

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
    pub fn start_speak_from_reading(&mut self, new_epoch: u64, reason: &str) -> bool {
        if self.state != VoiceState::ReadingOrcaChat {
            return false;
        }
        if let Some(bot) = self.reading_bot.clone() {
            self.wake_with_preselected_bot(new_epoch, bot, reason);
        } else {
            self.wake_command_palette(new_epoch, false, reason);
        }
        true
    }
}
