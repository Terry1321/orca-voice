use crate::app_control::{allows_control, AppReadingMode};
use crate::app_switch::{
    builtin_targets, is_contact_command, AppTarget, SwitchCatalog, CONTACT_CMD_PREFIX, CONTACT_REJECTED_CMD,
    CONTACT_REJECTED_HINT,
};
use crate::logger;
use crate::state_machine::{KwsDispatchAction, VoiceState, VoiceStateMachine};
use crate::state_machine_reading::PostToastAction;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One second above the hard timeout of the matching UI bridge (5000ms and 6000ms).
pub const SWITCHING_APP_TIMEOUT_SECS: u64 = 6;
pub const WECHAT_CONTACT_TIMEOUT_SECS: u64 = 7;
/// v6.3.1: every tab, focus and scroll request sent to `app_control`.
pub const ACTION_APP_CONTROL: &str = "app_control";
pub const ACTION_SWITCH_APP: &str = "switch_app";
pub const ACTION_WECHAT_CONTACT: &str = "wechat_contact";

/// What the UI was asked to do. Kept here so a result is only accepted for the pending request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSwitch {
    pub action: &'static str,
    pub label: String,
    /// The bar that opens on success.
    pub opens: Option<AppReadingMode>,
}

impl VoiceStateMachine {
    pub fn set_switch_catalog(&mut self, catalog: Arc<SwitchCatalog>) {
        self.switch_catalog = catalog;
    }

    /// `软件:<id>` / `微信找:<index>` / `微信找:?`.
    pub(crate) fn on_switch_command(
        &mut self,
        kw: &str,
        new_epoch: u64,
    ) -> (bool, KwsDispatchAction) {
        let in_card = allows_control(self.state.as_str());
        if is_contact_command(kw) {
            if !in_card || kw == CONTACT_REJECTED_CMD {
                return (false, KwsDispatchAction::None);
            }
            let name = kw
                .strip_prefix(CONTACT_CMD_PREFIX)
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| self.switch_catalog.contacts.get(i))
                .map(|c| c.wechat_name.clone());
            // The editable app list may point 「微信」 elsewhere; typing a name must only ever hit WeChat.
            let wechat = builtin_targets().into_iter().find(|t| t.id == "wechat");
            if let (Some(name), Some(wechat)) = (name, wechat) {
                self.enter_switching_app(
                    new_epoch,
                    ACTION_WECHAT_CONTACT,
                    name.clone(),
                    Some(AppReadingMode::WeChat),
                    format!("正在打开微信「{}」...", name),
                );
                return (
                    true,
                    KwsDispatchAction::OpenWechatContact(new_epoch, name, wechat),
                );
            }
            return (false, KwsDispatchAction::None);
        }
        if !in_card && self.state != VoiceState::ChoosingBotToOpen {
            return (false, KwsDispatchAction::None);
        }
        let target: Option<AppTarget> = self.switch_catalog.target_for_command(kw).cloned();
        if let Some(target) = target {
            self.enter_switching_app(
                new_epoch,
                ACTION_SWITCH_APP,
                target.label.clone(),
                AppReadingMode::for_target(&target.id),
                format!("正在切换到 {}...", target.label),
            );
            return (true, KwsDispatchAction::SwitchApp(new_epoch, target));
        }
        (false, KwsDispatchAction::None)
    }

    pub(crate) fn enter_switching_app(
        &mut self,
        new_epoch: u64,
        action: &'static str,
        label: String,
        opens: Option<AppReadingMode>,
        hint: String,
    ) {
        self.epoch = new_epoch;
        self.live_text.clear();
        self.pending_prompt.clear();
        self.selected_bot = None;
        self.reading_bot = None;
        self.return_to_reading_bot = None;
        self.last_sent_bot = None;
        self.toast_until = None;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.status_hint = hint;
        self.pending_switch = Some(PendingSwitch { action, label, opens });
        self.set_state(VoiceState::SwitchingApp, action);
    }

    /// Accepts a UI result only for the pending request in the current epoch. Returns whether the
    /// state changed and the receipt for the bar that opened.
    pub(crate) fn on_switch_result(
        &mut self,
        epoch: u64,
        action: &str,
        ok: bool,
        detail: &str,
    ) -> (bool, String) {
        let ignored = (false, String::new());
        if epoch != self.epoch || self.state != VoiceState::SwitchingApp {
            return ignored;
        }
        let pending = match self.pending_switch.take() {
            Some(p) if p.action == action => p,
            other => {
                self.pending_switch = other;
                return ignored;
            }
        };
        let now = Instant::now();
        if ok {
            let text = match pending.action {
                ACTION_WECHAT_CONTACT => format!("已切到微信 · {}", pending.label),
                ACTION_APP_CONTROL if !detail.trim().is_empty() => detail.trim().to_string(),
                ACTION_APP_CONTROL => pending.label.clone(),
                _ => format!("已切换到 {}", pending.label),
            };
            // An operating command always opens its bar; a plain switch only while the user has
            // continuous listening switched on.
            let wants_bar = pending.action == ACTION_APP_CONTROL || self.cfg.continuous_listen_sec > 0;
            if let Some(mode) = pending.opens.filter(|_| wants_bar) {
                self.enter_reading_app(mode, "switch_ok");
                return (true, text);
            }
            let next = if self.cfg.continuous_listen_sec > 0 {
                PostToastAction::ContinuousPalette
            } else {
                PostToastAction::Standby
            };
            self.show_switch_toast(true, text, now + Duration::from_millis(1500), next);
        } else {
            let text = match detail.trim() {
                "" if pending.action == ACTION_APP_CONTROL => format!("{} 失败", pending.label),
                "" => format!("切换到 {} 失败", pending.label),
                d => d.to_string(),
            };
            let until = now + Duration::from_millis(2800);
            self.show_switch_toast(false, text, until, PostToastAction::Standby);
        }
        (true, String::new())
    }

    pub(crate) fn switching_app_timeout(&self) -> Duration {
        Duration::from_secs(match &self.pending_switch {
            Some(p) if p.action == ACTION_WECHAT_CONTACT => WECHAT_CONTACT_TIMEOUT_SECS,
            _ => SWITCHING_APP_TIMEOUT_SECS,
        })
    }

    pub(crate) fn on_switching_app_timeout(&mut self, now: Instant) {
        let secs = self.switching_app_timeout().as_secs();
        logger::log_event(
            "watchdog_recovered",
            json!({ "state": "switching_app", "epoch": self.epoch }),
        );
        self.pending_switch = None;
        self.show_switch_toast(
            false,
            format!("切换超时（{secs}s），请重试"),
            now + Duration::from_millis(2400),
            PostToastAction::Standby,
        );
    }

    fn show_switch_toast(&mut self, ok: bool, text: String, until: Instant, next: PostToastAction) {
        self.last_sent_bot = None;
        self.toast_ok = ok;
        self.toast_text = text;
        self.toast_until = Some(until);
        self.post_toast_action = next;
        self.set_state(
            VoiceState::Toast,
            if ok { "switch_ok" } else { "switch_failed" },
        );
    }

    pub(crate) fn describe_switch_receipt(&self, kw: &str) -> (String, i32) {
        if kw == CONTACT_REJECTED_CMD {
            return (CONTACT_REJECTED_HINT.to_string(), -2);
        }
        match (&self.pending_switch, self.state) {
            (Some(p), VoiceState::SwitchingApp) if p.action == ACTION_APP_CONTROL => {
                (format!("正在{}", p.label), -1)
            }
            (Some(p), VoiceState::SwitchingApp) => (format!("正在切换到 {}", p.label), -1),
            _ => ("未能切换，请重试".to_string(), -2),
        }
    }
}
