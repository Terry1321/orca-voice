use crate::app_control::AppReadingMode;
use crate::app_switch::{AppTarget, SwitchCatalog};
use crate::config::AppConfig;
use crate::llama::{LlamaServerManager, RouterDecision};
use crate::logger;
use crate::orca_cli::{BotEntry, NeedsYouItem};
use crate::state_machine_reading::PostToastAction;
use crate::state_machine_control::AppControlRequest;
use crate::state_machine_switch::PendingSwitch;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WETYPE_FINAL_WAIT_TIMEOUT_SECS: f32 = 3.0;
const FALLBACK_ASR_TIMEOUT_SECS: f32 = 15.0;
const ENROLLING_TIMEOUT_SECS: u64 = 60;
const COMMAND_PALETTE_IDLE_SECS: u64 = 60;
const LOADING_NEEDS_YOU_TIMEOUT_SECS: u64 = 8;
const REVIEWING_NEEDS_YOU_IDLE_SECS: u64 = 180;
const PROCESSING_TIMEOUT_SECS: u64 = 25;
const CHOOSING_BOT_IDLE_SECS: u64 = 90;
const CONFIRM_IDLE_SECS: u64 = 120;
const SENDING_TIMEOUT_SECS: u64 = 12;
const OPENING_BOT_TIMEOUT_SECS: u64 = 6;
const READING_ORCA_IDLE_SECS: u64 = 35;
const CHOOSING_BOT_TO_OPEN_IDLE_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceState {
    Standby,
    Enrolling,
    CommandPalette,
    Listening,
    Processing,
    PreviewConfirm,
    ChoosingBot,
    ChoosingBotToOpen,
    LoadingNeedsYou,
    ReviewingNeedsYou,
    ListeningNeedsYouCustom,
    ConfirmingNeedsYouReply,
    OpeningBot,
    SwitchingApp,
    ReadingOrcaChat,
    /// v6.3.1 compact bar operating WeChat or the browser.
    ReadingApp(AppReadingMode),
    Sending,
    Toast,
}

impl VoiceState {
    pub fn as_str(&self) -> &'static str {
        match self {
            VoiceState::Standby => "standby",
            VoiceState::Enrolling => "enrolling",
            VoiceState::CommandPalette => "command_palette",
            VoiceState::Listening => "listening",
            VoiceState::Processing => "processing",
            VoiceState::PreviewConfirm => "preview_confirm",
            VoiceState::ChoosingBot => "choosing_bot",
            VoiceState::ChoosingBotToOpen => "choosing_bot_to_open",
            VoiceState::LoadingNeedsYou => "loading_needs_you",
            VoiceState::ReviewingNeedsYou => "reviewing_needs_you",
            VoiceState::ListeningNeedsYouCustom => "listening_needs_you_custom",
            VoiceState::ConfirmingNeedsYouReply => "confirming_needs_you_reply",
            VoiceState::OpeningBot => "opening_bot",
            VoiceState::SwitchingApp => "switching_app",
            VoiceState::ReadingOrcaChat => "reading_orca_chat",
            VoiceState::ReadingApp(mode) => mode.state_str(),
            VoiceState::Sending => "sending",
            VoiceState::Toast => "toast",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UiSnapshot {
    pub event: String,
    pub state: String,
    pub epoch: u64,
    pub live_text: String,
    pub pending_prompt: String,
    pub status_hint: String,
    pub selected_bot: Option<BotEntry>,
    pub reading_bot: Option<BotEntry>,
    pub bots: Vec<BotEntry>,
    pub toast_text: String,
    pub toast_ok: bool,
    pub toast_can_open_bot: bool,
    pub wetype_active: bool,
    pub wake_via_hotkey: bool,
    pub llm_loaded: bool,
    pub needs_you_items: Vec<NeedsYouItem>,
    pub needs_you_index: usize,
    pub needs_you_reply_text: String,
    pub needs_you_reply_option_index: Option<usize>,
    pub failed_hosts: Vec<String>,
    pub dictation_channel: String,
    pub dictation_channel_note: String,
    pub retry_prompt_only: bool,
    pub continuous_mode: bool,
    pub continuous_timeout_sec: u64,
}

pub struct VoiceStateMachine {
    pub cfg: AppConfig,
    pub state: VoiceState,
    pub epoch: u64,
    pub live_text: String,
    pub pending_prompt: String,
    pub selected_bot: Option<BotEntry>,
    pub reading_bot: Option<BotEntry>,
    pub bots: Vec<BotEntry>,
    pub status_hint: String,
    pub toast_text: String,
    pub toast_ok: bool,
    pub last_sent_bot: Option<BotEntry>,
    pub wetype_active: bool,
    pub wake_via_hotkey: bool,

    pub needs_you_items: Vec<NeedsYouItem>,
    pub needs_you_index: usize,
    pub needs_you_reply_text: String,
    pub needs_you_reply_option_index: Option<usize>,
    pub failed_hosts: Vec<String>,

    /// "pending" | "wetype_active" | "fallback_local_asr" | "failed"
    pub dictation_channel: String,
    pub dictation_channel_note: String,
    pub retry_prompt_only: bool,
    pub continuous_mode: bool,
    pub(crate) return_to_reading_bot: Option<BotEntry>,
    pub(crate) post_toast_action: PostToastAction,
    pub(crate) switch_catalog: Arc<SwitchCatalog>,
    pub(crate) pending_switch: Option<PendingSwitch>,

    pub state_entered_at: Instant,
    pub last_activity_at: Instant,
    pub listening_started_at: Option<Instant>,
    pub speech_started_in_listening: bool,
    pub listening_speech_run_ms: u64,
    pub last_speech_at: Option<Instant>,
    pub last_tick_at: Option<Instant>,
    pub wetype_release_requested: bool,
    pub wetype_release_requested_at: Option<Instant>,
    pub fallback_asr_transcribing: bool,
    pub(crate) toast_until: Option<Instant>,

    /// Committed ONLY when `res.ok == true`! Never locks out retries after failure.
    pub(crate) last_sent: Option<(String, String, Instant)>,
    pub(crate) pending_send_dedup: Option<(String, String)>,
    pub(crate) pending_replied_key: Option<(String, u64, String)>,
    /// 120s local cache of replied Needs-You items `(env, number, event_id, replied_at)`.
    pub(crate) recently_replied: Vec<(String, u64, String, Instant)>,

    pub llama: Arc<LlamaServerManager>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListeningFastAction {
    None,
    CancelStandby,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WetypeFinalOutcome {
    None,
    Route(u64, String),
    CheckNeedsYou(u64),
}

#[derive(Debug, Clone)]
pub enum KwsDispatchAction {
    None,
    SendBot(u64, BotEntry, String),
    SendNeedsYou(u64, NeedsYouItem, String),
    FetchNeedsYou(u64),
    OpenBotWindow(u64, BotEntry),
    ScrollOrcaChat(u64, &'static str),
    ScrollNeedsYou(&'static str),
    SwitchApp(u64, AppTarget),
    AppControl(AppControlRequest),
    /// (epoch, exact whitelisted WeChat name, WeChat window target)
    OpenWechatContact(u64, String, AppTarget),
}

impl VoiceStateMachine {
    pub fn new(cfg: AppConfig, llama: Arc<LlamaServerManager>, bots: Vec<BotEntry>) -> Self {
        let now = Instant::now();
        Self {
            cfg,
            state: VoiceState::Standby,
            epoch: 0,
            live_text: String::new(),
            pending_prompt: String::new(),
            selected_bot: None,
            reading_bot: None,
            bots,
            status_hint: String::new(),
            toast_text: String::new(),
            toast_ok: true,
            last_sent_bot: None,
            wetype_active: false,
            wake_via_hotkey: false,
            needs_you_items: Vec::new(),
            needs_you_index: 0,
            needs_you_reply_text: String::new(),
            needs_you_reply_option_index: None,
            failed_hosts: Vec::new(),
            dictation_channel: "pending".to_string(),
            dictation_channel_note: String::new(),
            retry_prompt_only: false,
            continuous_mode: false,
            return_to_reading_bot: None,
            post_toast_action: PostToastAction::Standby,
            switch_catalog: Arc::new(SwitchCatalog::default()),
            pending_switch: None,
            state_entered_at: now,
            last_activity_at: now,
            listening_started_at: None,
            speech_started_in_listening: false,
            listening_speech_run_ms: 0,
            last_speech_at: None,
            last_tick_at: None,
            wetype_release_requested: false,
            wetype_release_requested_at: None,
            fallback_asr_transcribing: false,
            toast_until: None,
            last_sent: None,
            pending_send_dedup: None,
            pending_replied_key: None,
            recently_replied: Vec::new(),
            llama,
        }
    }

    pub fn snapshot(&self) -> UiSnapshot {
        UiSnapshot {
            event: "state".to_string(),
            state: self.state.as_str().to_string(),
            epoch: self.epoch,
            live_text: self.live_text.clone(),
            pending_prompt: self.pending_prompt.clone(),
            status_hint: self.status_hint.clone(),
            selected_bot: self.selected_bot.clone(),
            reading_bot: self.reading_bot.clone(),
            bots: self.bots.clone(),
            toast_text: self.toast_text.clone(),
            toast_ok: self.toast_ok,
            toast_can_open_bot: self.state == VoiceState::Toast
                && self.toast_ok
                && self.last_sent_bot.is_some(),
            wetype_active: self.wetype_active,
            wake_via_hotkey: self.wake_via_hotkey,
            llm_loaded: self.llama.is_running(),
            needs_you_items: self.needs_you_items.clone(),
            needs_you_index: self.needs_you_index,
            needs_you_reply_text: self.needs_you_reply_text.clone(),
            needs_you_reply_option_index: self.needs_you_reply_option_index,
            failed_hosts: self.failed_hosts.clone(),
            dictation_channel: self.dictation_channel.clone(),
            dictation_channel_note: self.dictation_channel_note.clone(),
            retry_prompt_only: self.retry_prompt_only,
            continuous_mode: self.continuous_mode,
            continuous_timeout_sec: if self.continuous_mode {
                self.cfg.continuous_listen_sec
            } else {
                0
            },
        }
    }

    pub(crate) fn set_state(&mut self, next: VoiceState, reason: &str) {
        let prev = self.state;
        let now = Instant::now();
        self.state = next;
        self.state_entered_at = now;
        self.last_activity_at = now;
        if next != VoiceState::ChoosingBot {
            self.retry_prompt_only = false;
        }
        if next != VoiceState::CommandPalette {
            self.continuous_mode = false;
        }
        if next != VoiceState::SwitchingApp {
            self.pending_switch = None;
        }
        if next != VoiceState::Toast {
            self.post_toast_action = PostToastAction::Standby;
        }
        if !matches!(
            next,
            VoiceState::ReadingOrcaChat
                | VoiceState::Listening
                | VoiceState::Processing
                | VoiceState::PreviewConfirm
                | VoiceState::Sending
                | VoiceState::Toast
        ) {
            self.return_to_reading_bot = None;
        }
        logger::log_event(
            "state_transition",
            json!({
                "from": prev.as_str(),
                "to": next.as_str(),
                "epoch": self.epoch,
                "reason": reason,
            }),
        );
    }

    #[allow(dead_code)]
    pub fn touch_activity(&mut self, now: Instant) {
        self.last_activity_at = now;
    }

    pub fn wake_command_palette(&mut self, new_epoch: u64, via_hotkey: bool, trigger_label: &str) {
        self.epoch = new_epoch;
        self.live_text.clear();
        self.pending_prompt.clear();
        self.selected_bot = None;
        self.reading_bot = None;
        self.return_to_reading_bot = None;
        self.continuous_mode = false;
        self.last_sent_bot = None;
        self.toast_until = None;
        self.wetype_active = false;
        self.wake_via_hotkey = via_hotkey;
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
        self.status_hint = "说「需要我的 / 第一个~第六个 / 打开+机器人名 / 往上滚 / 往下滚 / 关闭」".to_string();
        self.set_state(VoiceState::CommandPalette, trigger_label);
    }

    pub fn wake_with_preselected_bot(
        &mut self,
        new_epoch: u64,
        bot: BotEntry,
        trigger_label: &str,
    ) {
        self.epoch = new_epoch;
        self.live_text.clear();
        self.pending_prompt.clear();
        if self.return_to_reading_bot.as_ref().map(|b| b.name.as_str()) != Some(bot.name.as_str()) {
            self.return_to_reading_bot = None;
        }
        self.selected_bot = Some(bot.clone());
        self.toast_until = None;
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
        self.status_hint = format!(
            "发给 {} · 请直接说话（说完停顿 {:.1} 秒自动整理）",
            bot.name,
            self.cfg.wetype_silence_release_sec.max(1.8)
        );
        self.set_state(VoiceState::Listening, trigger_label);
        logger::log_event(
            "wetype_start",
            json!({
                "epoch": self.epoch,
                "trigger": trigger_label,
                "preselected_bot": bot.name,
            }),
        );
    }

    pub fn enter_enrolling(&mut self, new_epoch: u64) {
        self.epoch = new_epoch;
        self.live_text.clear();
        self.pending_prompt.clear();
        self.selected_bot = None;
        self.return_to_reading_bot = None;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.set_state(VoiceState::Enrolling, "start_enroll");
    }

    pub fn apply_hot_config(&mut self, new_cfg: AppConfig) {
        let switched_to_cloud =
            self.cfg.router_backend != "cloud_api" && new_cfg.router_backend == "cloud_api";
        self.cfg = new_cfg;
        // Re-sync high_risk flags on cached bot list strictly from config!
        for b in &mut self.bots {
            b.high_risk = self.cfg.is_high_risk(&b.name);
        }
        if let Some(ref mut sb) = self.selected_bot {
            sb.high_risk = self.cfg.is_high_risk(&sb.name);
        }
        if switched_to_cloud {
            self.llama.stop();
            logger::log_event(
                "llama_lifecycle",
                json!({ "action": "unloaded_on_switch_to_cloud" }),
            );
        }
    }

    pub fn cancel_to_standby(&mut self, new_epoch: u64, reason: &str) {
        let prev = self.state;
        self.epoch = new_epoch;
        self.live_text.clear();
        self.pending_prompt.clear();
        self.selected_bot = None;
        self.reading_bot = None;
        self.return_to_reading_bot = None;
        self.continuous_mode = false;
        self.post_toast_action = PostToastAction::Standby;
        self.last_sent_bot = None;
        self.toast_until = None;
        self.wetype_active = false;
        self.wake_via_hotkey = false;
        self.needs_you_items.clear();
        self.needs_you_index = 0;
        self.needs_you_reply_text.clear();
        self.needs_you_reply_option_index = None;
        self.failed_hosts.clear();
        self.listening_started_at = None;
        self.speech_started_in_listening = false;
        self.listening_speech_run_ms = 0;
        self.last_speech_at = None;
        self.last_tick_at = None;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.pending_send_dedup = None;
        self.pending_replied_key = None;
        self.dictation_channel = "pending".to_string();
        self.dictation_channel_note.clear();
        self.status_hint.clear();
        self.set_state(VoiceState::Standby, reason);
        if prev != VoiceState::Standby {
            logger::log_event(
                "cancel_preempt",
                json!({ "prev_state": prev.as_str(), "new_epoch": new_epoch, "reason": reason }),
            );
        }
    }

    pub fn retry_speak(&mut self, new_epoch: u64, reason: &str) {
        if let Some(bot) = self.selected_bot.clone() {
            self.wake_with_preselected_bot(new_epoch, bot, reason);
        } else {
            self.wake_command_palette(new_epoch, false, reason);
        }
    }

    /// Record objective Win32 WeType probe result (P0-3 three-state protocol).
    pub fn on_wetype_probe_result(&mut self, epoch: u64, status: &str, reason: &str) -> bool {
        if !matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) || epoch != self.epoch
        {
            return false;
        }
        logger::log_event(
            "wetype_probe_result",
            json!({ "epoch": epoch, "status": status, "reason": reason }),
        );
        match status {
            "active" => {
                self.dictation_channel = "wetype_active".to_string();
                self.dictation_channel_note = "微信语音收音中".to_string();
                true
            }
            "fallback_local_asr" => {
                self.dictation_channel = "fallback_local_asr".to_string();
                self.dictation_channel_note = "本机语音识别中（微信语音未弹出）".to_string();
                self.status_hint = "微信语音未弹出，已自动切换本机识别 · 请直接说话".to_string();
                true
            }
            _ => {
                self.dictation_channel = "failed".to_string();
                self.dictation_channel_note = format!("收音启动失败：{}", reason);
                self.status_hint = format!("收音通道异常（{}），请点「重说」或「关闭」", reason);
                true
            }
        }
    }

    /// Sync manual edits from `_previewEditBox` / `_nyConfEditBox` (150ms debounced, P1 CE-4).
    pub fn update_draft_text(&mut self, text: &str, epoch: u64) -> bool {
        if epoch != self.epoch {
            return false;
        }
        self.last_activity_at = Instant::now();
        match self.state {
            VoiceState::PreviewConfirm if self.pending_prompt != text => {
                self.pending_prompt = text.to_string();
                return true;
            }
            VoiceState::ConfirmingNeedsYouReply if self.needs_you_reply_text != text => {
                self.needs_you_reply_text = text.to_string();
                return true;
            }
            _ => {}
        }
        false
    }

    pub fn on_wetype_partial(&mut self, text: &str, epoch: u64) -> bool {
        if !matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) || epoch != self.epoch
        {
            return false;
        }
        if self.live_text != text {
            self.live_text = text.to_string();
            if !text.trim().is_empty() {
                self.speech_started_in_listening = true;
                self.last_speech_at = Some(Instant::now());
            }
            return true;
        }
        false
    }

    pub fn on_wetype_progress(&mut self, len: usize, epoch: u64, now: Instant) -> bool {
        if !matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) || epoch != self.epoch
        {
            return false;
        }
        if len > 0 {
            self.speech_started_in_listening = true;
            self.last_speech_at = Some(now);
            return true;
        }
        false
    }

    pub fn request_wetype_release(&mut self, now: Instant) {
        if !self.wetype_release_requested {
            self.wetype_release_requested = true;
            self.wetype_release_requested_at = Some(now);
        }
    }

    /// True whenever Listening/ListeningNeedsYouCustom should pre-record or continue recording
    /// raw 16kHz audio into `fallback_buf` (from 0ms of Listening until WeType is confirmed active).
    pub fn should_record_fallback(&self) -> bool {
        matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) && matches!(
            self.dictation_channel.as_str(),
            "pending" | "fallback_local_asr"
        ) && !self.fallback_asr_transcribing
    }

    /// Mark that local SenseVoiceSmall cold-load + inference has started (15.0s watchdog, not 3.0s WeType IPC).
    pub fn begin_fallback_transcribe(&mut self, now: Instant) {
        self.wetype_release_requested = true;
        self.wetype_release_requested_at = Some(now);
        self.fallback_asr_transcribing = true;
        self.status_hint = "正在本机识别语音内容...".to_string();
    }

    /// Honest error reporting when SenseVoiceSmall fails (P0-1: zero error swallowing).
    pub fn on_fallback_asr_failed(&mut self, epoch: u64, err: &str) -> bool {
        if !matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) || epoch != self.epoch
        {
            return false;
        }
        let was_ny = self.state == VoiceState::ListeningNeedsYouCustom;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        self.dictation_channel = "failed".to_string();
        self.dictation_channel_note = format!("本机识别失败：{}", err);
        logger::log_event(
            "fallback_asr_error",
            json!({ "epoch": epoch, "state": self.state.as_str(), "error": err }),
        );
        if was_ny {
            self.status_hint = format!("本机识别失败（{}），请重选或点击「0 其他」", err);
            self.set_state(VoiceState::ReviewingNeedsYou, "fallback_asr_failed_ny");
        } else if self.selected_bot.is_some() {
            self.retry_prompt_only = true;
            self.status_hint = format!("本机识别失败（{}），说「重说」或点击重试", err);
            self.set_state(VoiceState::ChoosingBot, "fallback_asr_failed");
        } else {
            self.toast_ok = false;
            self.toast_text = format!("本机语音识别失败：{}", err);
            self.toast_until = Some(Instant::now() + Duration::from_millis(2600));
            self.set_state(VoiceState::Toast, "fallback_asr_failed_toast");
        }
        true
    }

    /// Called when WeType OR FallbackLocalAsr produces final stabilized text.
    /// STRICT GUARD (P0-4): ignores any event unless state is `Listening | ListeningNeedsYouCustom` AND `epoch == self.epoch`!
    pub fn on_wetype_final(&mut self, text: &str, epoch: u64) -> WetypeFinalOutcome {
        if !matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) || epoch != self.epoch
        {
            logger::log_event(
                "stale_wetype_final_discarded",
                json!({ "epoch": epoch, "current_epoch": self.epoch, "state": self.state.as_str() }),
            );
            return WetypeFinalOutcome::None;
        }

        let was_needs_you_custom = self.state == VoiceState::ListeningNeedsYouCustom;
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;

        let trimmed_raw = text.trim();
        let (stripped_tail, _) = crate::llama::strip_trailing_send_word(trimmed_raw);
        let trimmed = if stripped_tail.is_empty() {
            trimmed_raw.to_string()
        } else {
            stripped_tail
        };
        logger::log_event(
            "wetype_text",
            json!({
                "epoch": epoch,
                "text": trimmed,
                "len": trimmed.chars().count(),
                "channel": self.dictation_channel,
                "mode": if was_needs_you_custom { "needs_you_custom" } else { "listening" },
                "preselected_bot": self.selected_bot.as_ref().map(|b| &b.name),
            }),
        );

        if was_needs_you_custom {
            if trimmed.is_empty() {
                self.live_text.clear();
                self.status_hint = "未收到自定义回复，请重选或点击「0 其他」".to_string();
                self.set_state(VoiceState::ReviewingNeedsYou, "needs_you_custom_empty");
                return WetypeFinalOutcome::None;
            }
            if crate::llama::is_cancel_intent(&trimmed) {
                self.cancel_to_standby(self.epoch + 1, "needs_you_custom_cancel");
                return WetypeFinalOutcome::None;
            }
            self.live_text = trimmed.clone();
            self.needs_you_reply_text = trimmed;
            self.needs_you_reply_option_index = None;
            self.enter_confirming_needs_you_reply("needs_you_custom_dictated");
            return WetypeFinalOutcome::None;
        }

        if trimmed.is_empty() {
            self.live_text.clear();
            self.pending_prompt.clear();
            if self.selected_bot.is_some() {
                self.retry_prompt_only = true;
                self.status_hint =
                    "未录到内容，说「重说」再次开启语音，或说「关闭」退出".to_string();
                self.set_state(VoiceState::ChoosingBot, "wetype_empty_retry_or_close");
            } else {
                self.selected_bot = None;
                self.toast_ok = false;
                self.toast_text = "未收到语音文字".to_string();
                self.toast_until = Some(Instant::now() + Duration::from_millis(1800));
                self.set_state(VoiceState::Toast, "wetype_empty_toast");
            }
            return WetypeFinalOutcome::None;
        }

        if self.selected_bot.is_none() && crate::llama::is_check_needs_you_intent(&trimmed) {
            self.enter_loading_needs_you(epoch, "wetype_fast_check_needs_you");
            return WetypeFinalOutcome::CheckNeedsYou(epoch);
        }

        // v6.1 Invariant I-5 (P0):
        // Once `selected_bot` (preselected_bot) is explicitly locked in Stage 1 or ChangeBot,
        // NEVER invoke 0.6B/cloud routing, NEVER reassign target, and NEVER strip bot names
        // mentioned inside the body! Only pure short cancel / retry commands exit; everything
        // else goes straight to PreviewConfirm (<50ms) preserving the body verbatim!
        if let Some(locked_bot) = self.selected_bot.clone() {
            if crate::llama::is_exact_short_cancel(&trimmed) {
                self.cancel_to_standby(self.epoch + 1, "stage2_cancel_intent");
                return WetypeFinalOutcome::None;
            }
            if crate::llama::is_clear_retry_intent(&trimmed) {
                self.wake_with_preselected_bot(self.epoch + 1, locked_bot, "stage2_retry_intent");
                return WetypeFinalOutcome::None;
            }
            self.live_text = trimmed.clone();
            self.pending_prompt = trimmed;
            logger::log_event(
                "fast_locked_bot_preview",
                json!({
                    "epoch": epoch,
                    "bot": locked_bot.name,
                    "len": self.pending_prompt.chars().count(),
                    "locked_invariant": true
                }),
            );
            self.enter_preview_confirm(locked_bot);
            return WetypeFinalOutcome::None;
        }

        self.live_text = trimmed.clone();
        self.pending_prompt = trimmed.clone();
        self.status_hint = "正在理解指令...".to_string();
        self.set_state(VoiceState::Processing, "wetype_final_received");
        WetypeFinalOutcome::Route(epoch, trimmed)
    }

    pub fn apply_async_route_result(
        &mut self,
        epoch: u64,
        res: Result<RouterDecision, String>,
    ) -> bool {
        if epoch != self.epoch || self.state != VoiceState::Processing {
            logger::log_event(
                "stale_route_discarded",
                json!({ "result_epoch": epoch, "current_epoch": self.epoch, "state": self.state.as_str() }),
            );
            return false;
        }

        let locked_bot = self.selected_bot.clone();
        match res {
            Ok(dec) => match dec.action.as_str() {
                "cancel_exit" => {
                    self.cancel_to_standby(self.epoch + 1, "voice_cancel_in_route");
                    true
                }
                "clear_retry" => {
                    self.retry_speak(self.epoch + 1, "voice_retry_in_route");
                    true
                }
                "continue_listening" => {
                    self.pending_prompt = self.live_text.clone();
                    self.selected_bot = dec
                        .bot_name
                        .as_deref()
                        .and_then(|bn| self.bots.iter().find(|b| b.name == bn).cloned())
                        .or(locked_bot);
                    self.status_hint = "内容不完整，可直接编辑补充或点重说".to_string();
                    self.set_state(VoiceState::PreviewConfirm, "incomplete_to_preview");
                    true
                }
                "send_to_bot" => {
                    let clean = dec
                        .clean_message
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| self.live_text.clone());
                    self.pending_prompt = clean;
                    if let Some(bname) = dec.bot_name {
                        if let Some(bot) = self.bots.iter().find(|b| b.name == bname).cloned() {
                            self.enter_preview_confirm(bot);
                            return true;
                        }
                    }
                    if let Some(bot) = locked_bot {
                        self.enter_preview_confirm(bot);
                        return true;
                    }
                    self.enter_choosing_bot("bot_not_found_fallback");
                    true
                }
                _ => {
                    let clean = dec
                        .clean_message
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| self.live_text.clone());
                    self.pending_prompt = clean;
                    if let Some(bot) = locked_bot {
                        self.enter_preview_confirm(bot);
                        return true;
                    }
                    self.selected_bot = None;
                    self.enter_choosing_bot("route_need_choose_bot");
                    true
                }
            },
            Err(e) => {
                logger::log_event("route_error", json!({ "epoch": epoch, "error": e }));
                self.pending_prompt = self.live_text.clone();
                if let Some(bot) = locked_bot {
                    self.enter_preview_confirm(bot);
                    self.status_hint = "模型暂不可用，已保留原话，确认后可直接发送".to_string();
                    return true;
                }
                self.selected_bot = None;
                self.enter_choosing_bot("route_error_safe_fallback");
                self.status_hint = "云端或模型暂不可用，已保留原话，请直接选择机器人".to_string();
                true
            }
        }
    }

    pub fn enter_preview_confirm(&mut self, mut bot: BotEntry) {
        let is_hr = self.cfg.is_high_risk(&bot.name);
        bot.high_risk = is_hr;
        self.selected_bot = Some(bot.clone());
        self.status_hint = if is_hr {
            format!(
                "{} 涉及生产环境 · 请说「确认发送 / 打开窗口 / 换机器人 / 重说 / 关闭」",
                bot.name
            )
        } else {
            "请说「确认发送 / 打开窗口 / 换机器人 / 重说 / 关闭」或点击".to_string()
        };
        self.set_state(VoiceState::PreviewConfirm, "enter_preview_confirm");
    }

    pub fn enter_choosing_bot(&mut self, reason: &str) {
        self.return_to_reading_bot = None;
        self.retry_prompt_only = self.pending_prompt.trim().is_empty();
        self.status_hint = if self.retry_prompt_only {
            "直接说「重说 / 第一~第六 / 机器人名 / 关闭」或点击（选后自动收音）".to_string()
        } else {
            "直接说「第一~第六 / 机器人名 / 重说 / 关闭」或点击".to_string()
        };
        self.set_state(VoiceState::ChoosingBot, reason);
    }

    pub fn select_bot_by_index(&mut self, index: usize, new_epoch_if_listen: u64) -> bool {
        if index == 0 {
            if self.state == VoiceState::CommandPalette {
                self.enter_loading_needs_you(new_epoch_if_listen, "palette_select_0_needs_you");
                return true;
            }
            self.selected_bot = None;
            self.status_hint = "请编辑待发内容后选择机器人".to_string();
            self.set_state(VoiceState::PreviewConfirm, "select_other_custom");
            return true;
        }
        if let Some(bot) = self.bots.iter().find(|b| b.index == index).cloned() {
            if self.pending_prompt.trim().is_empty() {
                self.wake_with_preselected_bot(new_epoch_if_listen, bot, "select_bot_then_listen");
            } else {
                self.enter_preview_confirm(bot);
            }
            return true;
        }
        false
    }

    pub fn tick(&mut self, vad_speech_only: bool) -> (bool, Option<String>) {
        self.tick_at(Instant::now(), vad_speech_only)
    }

    /// Deterministic all-state watchdog tick (P0-4, CE-3):
    /// - Independent 3.0s recovery timeout AFTER `wetype_release_requested == true`
    /// - Watchdogs for EVERY non-Standby state so nothing can ever deadlock!
    pub fn tick_at(&mut self, now: Instant, vad_speech_only: bool) -> (bool, Option<String>) {
        let mut changed = false;
        let mut release_reason: Option<String> = None;

        if matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) && self.wetype_active
        {
            let dt_ms = self
                .last_tick_at
                .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
                .unwrap_or(50)
                .clamp(10, 250);
            self.last_tick_at = Some(now);

            // INDEPENDENT hard recovery after wetype_release_requested:
            // - WeType IPC wait: 3.0s
            // - Local SenseVoiceSmall cold-load + inference: 15.0s (prevents P0-1 premature kill!)
            if self.wetype_release_requested {
                let req_at = self
                    .wetype_release_requested_at
                    .or(self.listening_started_at)
                    .unwrap_or(now);
                let is_fb = self.fallback_asr_transcribing;
                let limit_secs = if is_fb {
                    FALLBACK_ASR_TIMEOUT_SECS
                } else {
                    WETYPE_FINAL_WAIT_TIMEOUT_SECS
                };
                if now.saturating_duration_since(req_at).as_secs_f32() >= limit_secs {
                    let reason_tag = if is_fb {
                        "watchdog_fallback_asr_15s"
                    } else {
                        "watchdog_wetype_final_3s"
                    };
                    logger::log_event(
                        "watchdog_recovered",
                        json!({
                            "state": self.state.as_str(),
                            "epoch": self.epoch,
                            "reason": reason_tag,
                        }),
                    );
                    self.wetype_active = false;
                    self.wetype_release_requested = false;
                    self.wetype_release_requested_at = None;
                    self.fallback_asr_transcribing = false;
                    if is_fb {
                        self.dictation_channel = "failed".to_string();
                        self.dictation_channel_note = "本机语音识别超时（15s）".to_string();
                    }
                    if self.state == VoiceState::ListeningNeedsYouCustom {
                        self.status_hint = if is_fb {
                            "本机语音识别超时（15s），已自动返回选项".to_string()
                        } else {
                            "自定义收音超时，已自动返回选项".to_string()
                        };
                        self.set_state(VoiceState::ReviewingNeedsYou, reason_tag);
                    } else if self.selected_bot.is_some() {
                        self.retry_prompt_only = true;
                        self.status_hint = if is_fb {
                            "本机语音识别超时（15s），说「重说」或点击重试".to_string()
                        } else {
                            "收音连接超时已自动恢复，说「重说」或点击重试".to_string()
                        };
                        self.set_state(VoiceState::ChoosingBot, reason_tag);
                    } else {
                        self.toast_ok = false;
                        self.toast_text = if is_fb {
                            "本机语音识别超时（15s），请重试".to_string()
                        } else {
                            "收音连接超时，已自动恢复".to_string()
                        };
                        self.toast_until = Some(now + Duration::from_millis(2000));
                        self.set_state(VoiceState::Toast, reason_tag);
                    }
                    return (true, Some(reason_tag.to_string()));
                }
            } else if let Some(started) = self.listening_started_at {
                let total_elapsed = now.saturating_duration_since(started).as_secs_f32();
                if total_elapsed >= 0.40 {
                    if !self.speech_started_in_listening {
                        if vad_speech_only {
                            self.listening_speech_run_ms =
                                self.listening_speech_run_ms.saturating_add(dt_ms);
                            if self.listening_speech_run_ms >= 200 {
                                self.speech_started_in_listening = true;
                                self.last_speech_at = Some(now);
                            }
                        } else {
                            self.listening_speech_run_ms = 0;
                        }
                    } else if vad_speech_only {
                        self.last_speech_at = Some(now);
                    }
                }

                let post_silence = self.cfg.wetype_silence_release_sec.max(1.8);
                let wait_open = self.cfg.wetype_no_speech_timeout_sec.max(12.0);
                if total_elapsed >= self.cfg.wetype_max_hold_sec {
                    self.request_wetype_release(now);
                    release_reason = Some("watchdog_45s".to_string());
                } else if self.speech_started_in_listening {
                    if let Some(last_sp) = self.last_speech_at {
                        if now.saturating_duration_since(last_sp).as_secs_f32() >= post_silence {
                            self.request_wetype_release(now);
                            release_reason = Some("post_speech_silence".to_string());
                        }
                    }
                } else if total_elapsed >= wait_open {
                    self.wetype_active = false;
                    self.request_wetype_release(now);
                    if self.state == VoiceState::ListeningNeedsYouCustom {
                        self.status_hint = "未录到内容，请说编号或点击「0 其他」重录".to_string();
                        self.set_state(
                            VoiceState::ReviewingNeedsYou,
                            "needs_you_custom_12s_timeout",
                        );
                        return (true, Some("needs_you_custom_12s_timeout".to_string()));
                    }
                    if self.selected_bot.is_some() {
                        self.retry_prompt_only = true;
                        self.status_hint =
                            "未录到内容，说「重说」再次开启语音，或说「关闭」退出".to_string();
                        self.set_state(VoiceState::ChoosingBot, "no_speech_12s_retry_or_close");
                        return (true, Some("no_speech_12s_timeout".to_string()));
                    }
                    self.toast_ok = false;
                    self.toast_text = "未录到内容，请重新呼出「小冰小冰」".to_string();
                    self.toast_until = Some(now + Duration::from_millis(2000));
                    self.set_state(VoiceState::Toast, "no_speech_12s_toast");
                    return (true, Some("no_speech_12s_timeout".to_string()));
                }
            }
        }

        // Non-listening state watchdogs (Contract ②)
        let state_age = now.saturating_duration_since(self.state_entered_at);
        let idle_age = now.saturating_duration_since(self.last_activity_at);

        match self.state {
            VoiceState::Enrolling => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(ENROLLING_TIMEOUT_SECS) {
                    logger::log_event(
                        "watchdog_recovered",
                        json!({ "state": "enrolling", "epoch": self.epoch }),
                    );
                    self.cancel_to_standby(self.epoch + 1, "watchdog_enrolling_60s");
                    return (true, None);
                }
            }
            VoiceState::CommandPalette => {
                let limit_secs = if self.continuous_mode && self.cfg.continuous_listen_sec > 0 {
                    self.cfg.continuous_listen_sec
                } else {
                    COMMAND_PALETTE_IDLE_SECS
                };
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(limit_secs) {
                    let reason = if self.continuous_mode {
                        "continuous_palette_idle"
                    } else {
                        "command_palette_60s_idle"
                    };
                    self.cancel_to_standby(self.epoch + 1, reason);
                    return (true, None);
                }
            }
            VoiceState::LoadingNeedsYou
                if state_age >= Duration::from_secs(LOADING_NEEDS_YOU_TIMEOUT_SECS) =>
            {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "loading_needs_you", "epoch": self.epoch }),
                );
                self.toast_ok = false;
                self.toast_text = "拉取待处理任务超时（8s），请重试".to_string();
                self.toast_until = Some(now + Duration::from_millis(2200));
                self.set_state(VoiceState::Toast, "watchdog_loading_needs_you_8s");
                return (true, None);
            }
            VoiceState::ReviewingNeedsYou => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(REVIEWING_NEEDS_YOU_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "reviewing_needs_you_180s_idle");
                    return (true, None);
                }
            }
            VoiceState::Processing if state_age >= Duration::from_secs(PROCESSING_TIMEOUT_SECS) => {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "processing", "epoch": self.epoch }),
                );
                self.pending_prompt = self.live_text.clone();
                if let Some(bot) = self.selected_bot.clone() {
                    self.enter_preview_confirm(bot);
                    self.status_hint = "理解超时（25s），已保留原话供直接发送".to_string();
                } else {
                    self.enter_choosing_bot("watchdog_processing_25s");
                    self.status_hint = "理解超时（25s），请直接选择机器人".to_string();
                }
                return (true, None);
            }
            VoiceState::ChoosingBot => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(CHOOSING_BOT_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "choosing_bot_90s_idle");
                    return (true, None);
                }
            }
            VoiceState::PreviewConfirm | VoiceState::ConfirmingNeedsYouReply => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(CONFIRM_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "confirm_120s_idle");
                    return (true, None);
                }
            }
            VoiceState::OpeningBot
                if state_age >= Duration::from_secs(OPENING_BOT_TIMEOUT_SECS) =>
            {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "opening_bot", "epoch": self.epoch }),
                );
                self.last_sent_bot = None;
                self.toast_ok = false;
                self.toast_text = "切换机器人聊天页超时（6s），请重试".to_string();
                self.toast_until = Some(now + Duration::from_millis(2400));
                self.set_state(VoiceState::Toast, "watchdog_opening_bot_6s");
                return (true, None);
            }
            VoiceState::SwitchingApp
                if state_age >= self.switching_app_timeout() =>
            {
                self.on_switching_app_timeout(now);
                return (true, None);
            }
            VoiceState::ChoosingBotToOpen => {
                if idle_age >= Duration::from_secs(CHOOSING_BOT_TO_OPEN_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "choosing_bot_to_open_60s_idle");
                    return (true, None);
                }
            }
            VoiceState::ReadingOrcaChat => {
                if idle_age >= Duration::from_secs(READING_ORCA_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "reading_orca_chat_35s_idle");
                    return (true, None);
                }
            }
            VoiceState::ReadingApp(_) => {
                if idle_age >= self.app_reading_idle() {
                    self.cancel_to_standby(self.epoch + 1, "reading_app_idle");
                    return (true, None);
                }
            }
            VoiceState::Sending if state_age >= Duration::from_secs(SENDING_TIMEOUT_SECS) => {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "sending", "epoch": self.epoch }),
                );
                let was_ny = self.pending_replied_key.is_some();
                self.pending_send_dedup = None;
                self.pending_replied_key = None;
                if was_ny {
                    self.status_hint = "发送超时（12s），已保留批复正文，可立即重试或关闭".to_string();
                    self.set_state(
                        VoiceState::ConfirmingNeedsYouReply,
                        "watchdog_sending_12s_retryable_ny",
                    );
                } else {
                    self.status_hint = "发送超时（12s），已保留正文，可直接点「确认发送」重试或关闭".to_string();
                    self.set_state(VoiceState::PreviewConfirm, "watchdog_sending_12s_retryable");
                }
                return (true, None);
            }
            VoiceState::Toast => {
                if let Some(until) = self.toast_until {
                    if now >= until {
                        self.on_toast_expired();
                        changed = true;
                    }
                }
            }
            _ => {}
        }

        if self.llama.maybe_unload_if_idle(self.state == VoiceState::Standby) {
            changed = true;
        }

        (changed, release_reason)
    }
}
