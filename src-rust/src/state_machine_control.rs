//! v6.3.1 compact bar for WeChat and the browser: state flow of tab, focus and scroll requests.
use crate::app_control::{control_target, is_control_command, scroll_direction, AppReadingMode};
use crate::app_switch::{builtin_targets, AppTarget};
use crate::state_machine::{KwsDispatchAction, VoiceState, VoiceStateMachine};
use crate::state_machine_switch::ACTION_APP_CONTROL;
use std::time::{Duration, Instant};

const DEFAULT_BAR_IDLE_SECS: u64 = 30;

/// One request for the UI bridges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppControlRequest {
    pub epoch: u64,
    pub target: AppTarget,
    /// `next prev last 1..8` for browser tabs, `focus` for WeChat, `up down top bottom` for both.
    pub action: String,
    /// Named the app or its part, so the window may be raised. A bare 「下」 never raises anything.
    pub raise: bool,
}

/// What the command does, in the words of its receipt.
pub fn control_label(mode: AppReadingMode, action: &str) -> String {
    let app = match mode {
        AppReadingMode::WeChat => "微信",
        AppReadingMode::Browser => "浏览器",
    };
    match action {
        "next" => "切到下一个标签".to_string(),
        "prev" => "切到上一个标签".to_string(),
        "last" => "切到最后一个标签".to_string(),
        "focus" => "聚焦微信输入框".to_string(),
        "up" => format!("{app}向上翻页"),
        "down" => format!("{app}向下翻页"),
        "top" => format!("{app}滚到顶部"),
        "bottom" => format!("{app}滚到底部"),
        n => format!("切到第 {n} 个标签"),
    }
}

impl VoiceStateMachine {
    /// `None`: not a control command and not a scroll inside an app bar.
    pub(crate) fn on_control_command(
        &mut self,
        kw: &str,
        new_epoch: u64,
    ) -> Option<(bool, KwsDispatchAction)> {
        let bar = match self.state {
            VoiceState::ReadingApp(mode) => Some(mode),
            _ => None,
        };
        let (mode, action, raise) = match (control_target(kw), bar, scroll_direction(kw)) {
            (Some((mode, action)), _, _) => (mode, action, true),
            (None, Some(mode), Some(dir)) => (mode, dir, false),
            _ => return None,
        };
        let refused = Some((false, KwsDispatchAction::None));
        if !crate::app_control::allows_control(self.state.as_str()) {
            return refused;
        }
        // The editable app list may point 「微信」 elsewhere; a click must only ever hit WeChat.
        let target = match mode {
            AppReadingMode::WeChat => builtin_targets().into_iter().find(|t| t.id == mode.target_id()),
            AppReadingMode::Browser => self.switch_catalog.target_by_id(mode.target_id()).cloned(),
        };
        let Some(target) = target else {
            return refused;
        };
        let changed = bar != Some(mode);
        if changed {
            let label = control_label(mode, action);
            let hint = format!("正在{label}...");
            self.enter_switching_app(new_epoch, ACTION_APP_CONTROL, label, Some(mode), hint);
        }
        Some((
            changed,
            KwsDispatchAction::AppControl(AppControlRequest {
                epoch: self.epoch,
                target,
                action: action.to_string(),
                raise,
            }),
        ))
    }

    /// Whether `kw` leaves the current card, so the caller must open a new epoch for it.
    pub fn control_leaves_card(&self, kw: &str) -> bool {
        is_control_command(kw)
            && control_target(kw).map(|(mode, _)| VoiceState::ReadingApp(mode)) != Some(self.state)
    }

    /// Opens the bar in the current epoch.
    pub(crate) fn enter_reading_app(&mut self, mode: AppReadingMode, reason: &str) {
        self.status_hint = match mode {
            AppReadingMode::WeChat => "微信 · 说「上 / 下 / 到底部 / 输入框 / 微信找… / 关闭」",
            AppReadingMode::Browser => "浏览器 · 说「下一个标签 / 第三个标签 / 上 / 下 / 关闭」",
        }
        .to_string();
        self.set_state(VoiceState::ReadingApp(mode), reason);
    }

    pub(crate) fn app_reading_idle(&self) -> Duration {
        Duration::from_secs(match self.cfg.continuous_listen_sec {
            0 => DEFAULT_BAR_IDLE_SECS,
            secs => secs,
        })
    }

    /// Returns `(state_changed, caption_receipt, is_warning)`.
    pub(crate) fn on_control_result(
        &mut self,
        epoch: u64,
        ok: bool,
        status: &str,
        detail: &str,
    ) -> (bool, String, bool) {
        if epoch == self.epoch && matches!(self.state, VoiceState::ReadingApp(_)) {
            self.last_activity_at = Instant::now();
            let text = match detail.trim() {
                "" if ok => "已完成",
                "" => "操作失败，请重试",
                d => d,
            };
            return (false, text.to_string(), !ok || status != "ok");
        }
        let (changed, receipt) = self.on_switch_result(epoch, ACTION_APP_CONTROL, ok, detail);
        (changed, receipt, !ok || status != "ok")
    }

    pub(crate) fn describe_control_receipt(&self, kw: &str) -> (String, i32) {
        let bar = match self.state {
            VoiceState::ReadingApp(mode) => Some(mode),
            _ => None,
        };
        match (control_target(kw), bar, scroll_direction(kw)) {
            (Some((mode, action)), Some(_), _) => (control_label(mode, action), -1),
            (None, Some(mode), Some(dir)) => (control_label(mode, dir), -1),
            _ => self.describe_switch_receipt(kw),
        }
    }
}
