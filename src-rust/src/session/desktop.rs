//! Desktop plans, the numbered choice list, dictation for WeChat or a search, and the card on which a
//! WeChat message is confirmed (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §四).
use super::control::{receipt_text, AppReadingMode};
use super::reading::PostToastAction;
use super::{SessionEffect, VoiceState, VoiceStateMachine, WetypeFinalOutcome};
use crate::llama::strip_punct_and_space;
use crate::plugins::{Choice, DesktopStep};
use serde::Serialize;
use std::time::{Duration, Instant};

pub const ACTION_RUN_PLAN: &str = "run_plan";
pub const ACTION_WECHAT_COMPOSE: &str = "wechat_compose";
const PROBE: &str = "probe";
const FILL: &str = "fill";
const SEND: &str = "send";
/// Nobody reads and confirms a message faster than this; whatever asks for it is an accident.
const CONFIRM_COOLDOWN: Duration = Duration::from_millis(800);
pub(super) const DRAFT_HINT: &str = "核对收件人与内容：说「确认发送」发出，「继续说」接着加，或「填入」仅填输入框";

/// What the next dictated text is for, when it is not for a bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dictation {
    WeChat { recipient: String },
    Search,
}

impl Dictation {
    pub fn bar(&self) -> AppReadingMode {
        match self {
            Self::WeChat { .. } => AppReadingMode::WeChat,
            Self::Search => AppReadingMode::Browser,
        }
    }
}

/// Checked steps for the desktop executor.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanRequest {
    pub epoch: u64,
    /// The bar the command was given on, or empty.
    pub app: &'static str,
    pub steps: Vec<DesktopStep>,
}

/// `probe` reads who the open chat belongs to, `fill` pastes, `send` pastes and clicks send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ComposeRequest {
    pub epoch: u64,
    pub mode: &'static str,
    pub recipient: String,
    pub text: String,
}

impl VoiceStateMachine {
    /// `opens` is the bar that belongs to the last step, if one is known beforehand.
    pub fn begin_plan(
        &mut self,
        steps: Vec<DesktopStep>,
        label: String,
        opens: Option<AppReadingMode>,
        new_epoch: u64,
    ) -> (bool, SessionEffect) {
        let bar = self.bar();
        let only_hides = steps.iter().all(|s| s.tool == "hide_numbers");
        let app = bar.map_or("", AppReadingMode::target_id);
        let mut changed = !self.choices.is_empty();
        self.choices.clear();
        self.last_activity_at = Instant::now();
        // The window changes its size, the card stays.
        let stays = self.state == VoiceState::ReadingOrcaChat && steps.iter().all(|s| s.tool == "window_size");
        let app = if stays { "orca" } else { app };
        if !only_hides && !stays && (bar.is_none() || opens.is_some_and(|o| Some(o) != bar)) {
            let hint = format!("正在{label}...");
            self.enter_switching_app(new_epoch, ACTION_RUN_PLAN, label, opens, hint);
            changed = true;
        }
        (changed, SessionEffect::RunPlan(PlanRequest { epoch: self.epoch, app, steps }))
    }

    /// Returns `(state_changed, caption_receipt, is_warning)`. `app` is the program that is now in front.
    pub fn on_plan_result(&mut self, epoch: u64, ok: bool, status: &str, detail: &str, app: &str) -> (bool, String, bool) {
        let warn = !ok || status != "ok";
        let front = AppReadingMode::for_target(app);
        if epoch == self.epoch && self.bar().is_some() {
            self.last_activity_at = Instant::now();
            let moved = front.filter(|m| ok && Some(*m) != self.bar());
            if let Some(mode) = moved {
                self.enter_reading_app(mode, "plan_moved_on");
            }
            return (moved.is_some(), receipt_text(ok, detail), warn);
        }
        if epoch == self.epoch && self.state == VoiceState::ReadingOrcaChat {
            self.last_activity_at = Instant::now();
            return (false, receipt_text(ok, detail), warn);
        }
        if let Some(pending) = &mut self.pending_switch {
            pending.opens = front.or(pending.opens);
        }
        let (changed, receipt) = self.on_switch_result(epoch, ACTION_RUN_PLAN, ok, detail);
        (changed, receipt, warn)
    }

    /// Several bookmarks fit: shows them numbered, 「第N个」 opens one.
    pub fn show_choices(&mut self, prompt: String, options: Vec<Choice>, new_epoch: u64) {
        self.epoch = new_epoch;
        self.enter_reading_app(AppReadingMode::Browser, "choices");
        self.status_hint = prompt;
        self.choices = options;
    }

    pub fn start_dictation(&mut self, purpose: Dictation, new_epoch: u64, reason: &str) {
        self.selected_bot = None;
        self.reading_bot = None;
        self.begin_listening(new_epoch);
        self.status_hint = match &purpose {
            Dictation::WeChat { recipient } => format!("发给微信 · {recipient} · 请直接说话，说完先核对再发送"),
            Dictation::Search => "请说要搜索的内容".to_string(),
        };
        self.set_state(VoiceState::Listening, reason);
        self.dictation = Some(purpose);
    }

    /// The dictated text when it was not meant for a bot.
    pub(super) fn on_dictated(&mut self, purpose: Dictation, text: String) -> WetypeFinalOutcome {
        let bar = purpose.bar();
        if text.is_empty() || crate::llama::is_exact_short_cancel(&text) {
            self.live_text.clear();
            self.epoch += 1;
            self.enter_reading_app(bar, "dictation_dropped");
            return WetypeFinalOutcome::None;
        }
        match purpose {
            Dictation::Search => {
                self.enter_reading_app(bar, "search_dictated");
                WetypeFinalOutcome::Search(self.epoch, text)
            }
            Dictation::WeChat { recipient } => {
                self.live_text = text.clone();
                self.enter_draft(recipient, text, DRAFT_HINT.to_string());
                WetypeFinalOutcome::None
            }
        }
    }

    pub(super) fn enter_draft(&mut self, recipient: String, text: String, hint: String) {
        self.pending_prompt = text;
        self.status_hint = hint;
        self.set_state(VoiceState::PreviewWeChatDraft, "wechat_draft");
        self.wechat_recipient = recipient;
    }

    /// Asks the UI whose chat is open. Nothing is typed before the user has seen the answer.
    pub(super) fn start_compose(&mut self, text: &str, new_epoch: u64) -> (bool, SessionEffect) {
        if self.bar() != Some(AppReadingMode::WeChat) {
            return (false, SessionEffect::None);
        }
        self.compose_step(PROBE, String::new(), text.to_string(), new_epoch)
    }

    fn compose_step(&mut self, mode: &'static str, recipient: String, text: String, new_epoch: u64) -> (bool, SessionEffect) {
        let hint = match mode {
            PROBE => "正在核对微信收件人...".to_string(),
            FILL => format!("正在填入 · {recipient}..."),
            _ => format!("正在发送到微信 · {recipient}..."),
        };
        self.enter_switching_app(new_epoch, ACTION_WECHAT_COMPOSE, mode.to_string(), Some(AppReadingMode::WeChat), hint);
        self.pending_prompt = text.clone();
        self.wechat_recipient = recipient.clone();
        (true, SessionEffect::Compose(ComposeRequest { epoch: self.epoch, mode, recipient, text }))
    }

    /// 「确认发送」 or 「填入」 on the draft card, spoken or clicked. `edited` is the text as last shown.
    pub fn confirm_draft(&mut self, send: bool, edited: Option<&str>, new_epoch: u64) -> (bool, SessionEffect) {
        let too_soon = send && self.state_entered_at.elapsed() < CONFIRM_COOLDOWN;
        if self.state != VoiceState::PreviewWeChatDraft || too_soon || self.wechat_recipient.is_empty() {
            return (false, SessionEffect::None);
        }
        let text = edited.unwrap_or(&self.pending_prompt).trim().to_string();
        let problem = if text.is_empty() {
            Some("正文为空，请输入内容或说「重说」".to_string())
        } else if send && self.was_just_sent(&text) {
            Some(format!("{}秒内已发过相同内容，已拦截防重发", self.cfg.dedup_window_sec))
        } else {
            None
        };
        if let Some(hint) = problem {
            self.status_hint = hint;
            return (true, SessionEffect::None);
        }
        let recipient = self.wechat_recipient.clone();
        self.compose_step(if send { SEND } else { FILL }, recipient, text, new_epoch)
    }

    /// 「重说」: same chat, new text.
    pub(super) fn redo_draft(&mut self, new_epoch: u64) -> bool {
        if self.state != VoiceState::PreviewWeChatDraft {
            return false;
        }
        let recipient = std::mem::take(&mut self.wechat_recipient);
        self.start_dictation(Dictation::WeChat { recipient }, new_epoch, "wechat_redo");
        true
    }

    fn sent_key(&self) -> String {
        format!("微信:{}", self.wechat_recipient)
    }

    fn was_just_sent(&self, text: &str) -> bool {
        let window = Duration::from_secs(self.cfg.dedup_window_sec);
        self.last_sent.as_ref().is_some_and(|(to, body, at)| {
            *to == self.sent_key() && *body == strip_punct_and_space(text) && at.elapsed() < window
        })
    }

    /// `status`: `ok`, `not_sent` (certainly nothing went out) or anything else (nobody can tell).
    pub fn on_compose_result(&mut self, epoch: u64, ok: bool, status: &str, title: &str, detail: &str) -> (bool, String, bool) {
        let ignored = (false, String::new(), false);
        let mode = match &self.pending_switch {
            Some(p) if p.action == ACTION_WECHAT_COMPOSE && epoch == self.epoch => p.label.clone(),
            _ => return ignored,
        };
        let (recipient, text) = (self.wechat_recipient.clone(), self.pending_prompt.clone());
        let title = title.trim();
        match (mode.as_str(), ok) {
            (PROBE, true) if !title.is_empty() => {
                if text.trim().is_empty() {
                    self.start_dictation(Dictation::WeChat { recipient: title.to_string() }, epoch + 1, "wechat_dictate");
                } else {
                    self.enter_draft(title.to_string(), text, DRAFT_HINT.to_string());
                }
                (true, String::new(), false)
            }
            (PROBE, _) => {
                self.enter_reading_app(AppReadingMode::WeChat, "wechat_probe_failed");
                let why = if detail.trim().is_empty() { "没有看清微信聊天标题，请先打开一个聊天" } else { detail.trim() };
                (true, why.to_string(), true)
            }
            (FILL, true) => {
                self.enter_reading_app(AppReadingMode::WeChat, "wechat_filled");
                (true, format!("已填入，未发送 · {recipient}"), false)
            }
            (_, true) => {
                self.finish_send(&text, true, format!("已发送到微信 · {recipient}"));
                (true, String::new(), false)
            }
            (_, false) if status == "not_sent" => {
                let why = if detail.trim().is_empty() { "没有完成" } else { detail.trim() };
                self.enter_draft(recipient, text, format!("{why} · 内容未发出，可再试或关闭"));
                (true, String::new(), true)
            }
            _ => {
                self.compose_unknown();
                (true, String::new(), true)
            }
        }
    }

    /// The click may or may not have worked. Offering to send again could send twice.
    pub(super) fn compose_unknown(&mut self) {
        let text = self.pending_prompt.clone();
        let sending = self.pending_switch.as_ref().is_some_and(|p| p.label == SEND);
        let what = if sending { "是否发出" } else { "是否填入" };
        self.finish_send(&text, false, format!("不能确定{what}，请看一眼微信"));
    }

    fn finish_send(&mut self, text: &str, ok: bool, receipt: String) {
        if self.pending_switch.as_ref().is_some_and(|p| p.label == SEND) {
            self.last_sent = Some((self.sent_key(), strip_punct_and_space(text), Instant::now()));
        }
        self.last_sent_bot = None;
        self.pending_prompt.clear();
        self.toast_ok = ok;
        self.toast_text = receipt;
        self.toast_until = Some(Instant::now() + Duration::from_millis(if ok { 1800 } else { 3500 }));
        self.post_toast_action = PostToastAction::Bar(AppReadingMode::WeChat);
        self.set_state(VoiceState::Toast, "wechat_send_finished");
    }
}
