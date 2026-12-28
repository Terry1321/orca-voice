//! The compact bar for WeChat, the browser and any other program: its commands and state flow.
use super::switch::ACTION_APP_CONTROL;
use super::{SessionEffect, VoiceState, VoiceStateMachine};
use crate::plugins::phrases::direction_label;
use crate::plugins::windows_desktop::apps::{builtin_targets, AppTarget, DESKTOP_ID};
use crate::plugins::{BARS, READING_BROWSER, READING_SCREEN, READING_WECHAT};
use std::time::{Duration, Instant};

const DEFAULT_BAR_IDLE_SECS: u64 = 30;

/// Commands of the desktop plugins. They are checked against `ToolSpec::states`, not by the card grammar.
pub const APP_CMD_PREFIX: &str = "软件:";
pub const CONTACT_CMD_PREFIX: &str = "微信找:";
pub const WECHAT_CMD_PREFIX: &str = "微信操作:";
pub const TAB_CMD_PREFIX: &str = "标签:";
pub const COMPOSE_CMD_PREFIX: &str = "微信写:";
pub const HOME_CMD: &str = "回主菜单";
pub const SEARCH_BY_VOICE_CMD: &str = "语音搜索";

/// Which program the compact bar is operating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppReadingMode {
    WeChat,
    Browser,
    /// Whatever else is in front.
    Screen,
}

impl AppReadingMode {
    pub fn state_str(self) -> &'static str {
        match self {
            Self::WeChat => READING_WECHAT,
            Self::Browser => READING_BROWSER,
            Self::Screen => READING_SCREEN,
        }
    }

    /// The name used between the core and the UI.
    pub fn target_id(self) -> &'static str {
        match self {
            Self::WeChat => "wechat",
            Self::Browser => "browser",
            Self::Screen => "screen",
        }
    }

    /// The bar for a program the user switched to. Orca has its own cards and the desktop needs none.
    pub fn for_target(id: &str) -> Option<Self> {
        match id {
            "wechat" => Some(Self::WeChat),
            "browser" => Some(Self::Browser),
            "" | "orca" | DESKTOP_ID => None,
            _ => Some(Self::Screen),
        }
    }

    pub fn for_state(state: &str) -> Option<Self> {
        [Self::WeChat, Self::Browser, Self::Screen].into_iter().find(|m| m.state_str() == state)
    }
}

pub fn is_control_command(command: &str) -> bool {
    control_target(command).is_some()
}

pub fn is_desktop_command(command: &str) -> bool {
    is_control_command(command)
        || [APP_CMD_PREFIX, CONTACT_CMD_PREFIX, COMPOSE_CMD_PREFIX].iter().any(|p| command.starts_with(p))
        || command == SEARCH_BY_VOICE_CMD
}

pub fn is_app_reading_state(state: &str) -> bool {
    BARS.contains(&state)
}

/// The program a control command operates, and the action name sent to the UI.
pub fn control_target(command: &str) -> Option<(AppReadingMode, &str)> {
    let tab = command.strip_prefix(TAB_CMD_PREFIX).map(|a| (AppReadingMode::Browser, a));
    tab.or_else(|| command.strip_prefix(WECHAT_CMD_PREFIX).map(|a| (AppReadingMode::WeChat, a)))
}

pub fn scroll_direction(command: &str) -> Option<&'static str> {
    match command {
        "往上滚" | "往上翻" => Some("up"),
        "往下滚" | "往下翻" => Some("down"),
        "滚到顶部" => Some("top"),
        "滚到底部" => Some("bottom"),
        _ => None,
    }
}

pub fn scroll_command(direction: &str) -> &'static str {
    match direction {
        "up" => "往上滚",
        "top" => "滚到顶部",
        "bottom" => "滚到底部",
        _ => "往下滚",
    }
}

/// One request for the UI bridges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppControlRequest {
    pub epoch: u64,
    pub target: AppTarget,
    /// `next prev last 1..8` for browser tabs, `focus` for WeChat, `up down top bottom` for both.
    pub action: String,
    /// Named the program or its part, so the window may be raised. A bare 「下」 never raises anything.
    pub raise: bool,
}

/// What the command does, in the words of its receipt.
pub fn control_label(mode: AppReadingMode, action: &str) -> String {
    let app = match mode {
        AppReadingMode::WeChat => "微信",
        AppReadingMode::Browser => "浏览器",
        AppReadingMode::Screen => "",
    };
    match action {
        "next" => "切到下一个标签".to_string(),
        "prev" => "切到上一个标签".to_string(),
        "last" => "切到最后一个标签".to_string(),
        "focus" => "聚焦微信输入框".to_string(),
        "up" | "down" | "top" | "bottom" => format!("{app}{}", direction_label(action)),
        n => format!("切到第 {n} 个标签"),
    }
}

impl VoiceStateMachine {
    pub fn bar(&self) -> Option<AppReadingMode> {
        match self.state {
            VoiceState::ReadingApp(mode) => Some(mode),
            _ => None,
        }
    }

    /// `None`: not a control command and not a scroll inside a bar.
    pub(crate) fn on_control_command(&mut self, command: &str, new_epoch: u64) -> Option<(bool, SessionEffect)> {
        let bar = self.bar();
        let (mode, action, raise) = match (control_target(command), bar, scroll_direction(command)) {
            (Some((mode, action)), _, _) => (mode, action, true),
            (None, Some(mode), Some(dir)) => (mode, dir, false),
            _ => return None,
        };
        let refused = Some((false, SessionEffect::None));
        if !crate::plugins::DESK.contains(&self.state.as_str()) {
            return refused;
        }
        // The editable app list may point 「微信」 elsewhere; a click must only ever hit WeChat.
        let target = match mode {
            AppReadingMode::WeChat => builtin_targets().into_iter().find(|t| t.id == mode.target_id()),
            _ => self.switch_catalog.target_by_id(mode.target_id()).cloned(),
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
        let request = AppControlRequest { epoch: self.epoch, target, action: action.to_string(), raise };
        Some((changed, SessionEffect::AppControl(request)))
    }

    /// Opens the bar in the current epoch.
    pub(crate) fn enter_reading_app(&mut self, mode: AppReadingMode, reason: &str) {
        self.status_hint = match mode {
            AppReadingMode::WeChat => "微信 · 说「第三个 / 列表下 / 上 / 下 / 回复他说… / 关闭」",
            AppReadingMode::Browser => "浏览器 · 说「第三个 / 关闭第三个 / 恢复标签 / 网页标号 / 搜索… / 关闭」",
            AppReadingMode::Screen => "当前软件 · 说「标号 / 点 3 / 全屏 / 下一个表 / 上 / 下 / 关闭」",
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
    pub(crate) fn on_control_result(&mut self, epoch: u64, ok: bool, status: &str, detail: &str) -> (bool, String, bool) {
        let warn = !ok || status != "ok";
        if epoch == self.epoch && self.bar().is_some() {
            self.last_activity_at = Instant::now();
            return (false, receipt_text(ok, detail), warn);
        }
        let (changed, receipt) = self.on_switch_result(epoch, ACTION_APP_CONTROL, ok, detail);
        (changed, receipt, warn)
    }

    pub(crate) fn describe_control_receipt(&self, command: &str) -> (String, i32) {
        match (control_target(command), self.bar(), scroll_direction(command)) {
            (Some((mode, action)), Some(_), _) => (control_label(mode, action), -1),
            (None, Some(mode), Some(dir)) => (control_label(mode, dir), -1),
            _ => self.describe_switch_receipt(command),
        }
    }
}

pub(super) fn receipt_text(ok: bool, detail: &str) -> String {
    match detail.trim() {
        "" if ok => "已完成",
        "" => "操作失败，请重试",
        d => d,
    }
    .to_string()
}
