use crate::plugins::windows_desktop::apps::AppTarget;
use crate::session::control::AppControlRequest;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const PROTOCOL_VERSION: u32 = 6;
pub const CORE_VERSION: &str = "7.1.0";
const CLIENT_QUEUE_CAPACITY: usize = 64;
const LEVELS_WATERMARK: usize = 48;
const CONTROL_HARD_LIMIT: usize = 128;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
// `UpdateSettings` is large, but only a click in the settings ever sends one.
#[allow(clippy::large_enum_variant)]
pub enum UiCommand {
    Hello {
        protocol_version: u32,
        #[serde(default)]
        client: String,
    },
    WakeHotkey,
    WetypePartial {
        text: String,
        epoch: u64,
    },
    WetypeProgress {
        len: usize,
        epoch: u64,
    },
    WetypeFinal {
        text: String,
        epoch: u64,
    },
    /// v6.0 WeType Win32 window probe result: "active" | "fallback_local_asr" | "failed"
    WetypeProbeResult {
        epoch: u64,
        status: String,
        #[serde(default)]
        reason: String,
    },
    /// v6.0 Debounced (150ms) manual text edit sync from PreviewConfirm / ConfirmingNeedsYouReply
    UpdateDraftText {
        text: String,
        epoch: u64,
    },
    ManualFinishListening {
        epoch: u64,
    },
    ConfirmSend {
        text: String,
        epoch: u64,
    },
    ChangeBot,
    SelectBot {
        index: usize,
    },
    /// v6.1: Open specific bot's Home Chat window by 1-based index (from CommandPalette "打开" pill)
    OpenBotWindow {
        index: usize,
    },
    /// v6.1: Open active PreviewConfirm or just-sent Toast bot's Home Chat window
    OpenActiveBotWindow,
    /// v6.1.1: Scroll active Orca Main Window chat page ("up" | "down" | "top" | "bottom")
    ScrollOrcaPage {
        direction: String,
    },
    /// A button of the compact bar; see `Daemon::press_bar`.
    AppBarAction {
        action: String,
    },
    /// Buttons of a card with a text: "send" | "fill" | "redo" for WeChat, "continue" on every one.
    DraftAction {
        action: String,
        #[serde(default)]
        text: String,
        epoch: u64,
    },
    /// v6.1.2: Enter ChoosingBotToOpen (numbered 1..6 picker for in-place switch, NEVER Listening)
    EnterSwitchBotPicker,
    /// v6.1.1: Start speaking to the currently read bot (from ReadingOrcaChat "说话" pill)
    ReadingStartSpeak,
    /// v6.1.1: Three-state result reported back by UI OrcaMainWindowBridge (never blocks UI thread)
    OrcaActionResult {
        epoch: u64,
        action: String,
        ok: bool,
        status: String,
        #[serde(default)]
        bot_name: String,
        #[serde(default)]
        detail: String,
        /// After `run_plan`: the program in front, "wechat" | "browser" | "screen" or empty.
        #[serde(default)]
        app: String,
    },
    RetrySpeak,
    ManualClose,
    RefreshBots,
    Ping,

    OpenSettings {
        #[serde(default)]
        tab: String,
    },
    GetSettings,
    UpdateSettings {
        router_backend: String,
        cloud_wire_api: String,
        cloud_base_url: String,
        cloud_model: String,
        cloud_reasoning_effort: String,
        #[serde(default)]
        api_key: Option<String>,
        #[serde(default)]
        wake_hotkey: Option<String>,
        #[serde(default)]
        continuous_listen_sec: Option<u64>,
        #[serde(default)]
        asr_mode: Option<String>,
        #[serde(default)]
        asr_cloud_base_url: Option<String>,
        #[serde(default)]
        asr_cloud_model: Option<String>,
        #[serde(default)]
        asr_api_key: Option<String>,
        #[serde(default)]
        asr_language_mode: Option<String>,
        #[serde(default)]
        eval_recording: Option<bool>,
        #[serde(default)]
        denoise_mode: Option<String>,
        #[serde(default)]
        owner_focus_enabled: Option<bool>,
        #[serde(default)]
        owner_voiceprint_enabled: Option<bool>,
        #[serde(default)]
        owner_voiceprint_level: Option<String>,
    },
    StartOwnerEnroll,
    CancelOwnerEnroll,
    ClearOwnerVoice,
    /// One sentence against the enrolled voice; nothing is kept.
    TestOwnerVoice,
    /// The user's own evaluation recordings, read plain and cleaned. Shows counts only.
    RunVoiceAb,
    CancelVoiceAb,
    /// Deletes every evaluation recording now.
    ClearEvalRecordings,
    FetchCloudModels {
        base_url: String,
        #[serde(default)]
        api_key: Option<String>,
    },
    TestCloudConnection {
        base_url: String,
        wire_api: String,
        model: String,
        reasoning_effort: String,
        #[serde(default)]
        api_key: Option<String>,
    },
    TestAsrConnection {
        base_url: String,
        model: String,
        #[serde(default)]
        api_key: Option<String>,
    },
    StartEnroll,
    EnrollRetryStep,
    EnrollClear,
    EnrollCancel,
    /// v6.2.0: 11-navigation-command personal DTW enrollment (isolated under enrollment/commands/)
    GetCmdEnrollStatus,
    StartCmdEnroll {
        slug: String,
    },
    StartCmdEnrollAll,
    ClearCmdEnroll {
        slug: String,
    },
    ClearAllCmdEnroll,
    CancelCmdEnroll,

    CheckNeedsYou,
    NeedsYouNext,
    NeedsYouPrev,
    SelectNeedsYouOption {
        index: usize,
    },
    StartNeedsYouCustom,
    ConfirmNeedsYouReply {
        text: String,
        epoch: u64,
    },
    NeedsYouBackToOptions,
    SettingsVisibility {
        visible: bool,
    },
    HotkeyStatus {
        mode: String,
        registered: bool,
        #[serde(default)]
        error: String,
    },
    ShutdownCore,
}

#[derive(Debug, Clone, Serialize)]
pub struct HelloAckEvent {
    pub event: &'static str,
    pub protocol_version: u32,
    pub core_version: &'static str,
    pub compatible: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioLevelEvent {
    pub event: &'static str,
    pub raw_rms: f32,
    pub bars: [f32; 7],
    pub speech_active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseWetypeEvent {
    pub event: &'static str,
    pub epoch: u64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DictationChannelEvent {
    pub event: &'static str,
    pub epoch: u64,
    pub channel: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct OpenSettingsEvent {
    pub event: &'static str,
    pub tab: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HideSettingsEvent {
    pub event: &'static str,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScrollNeedsYouEvent {
    pub event: &'static str,
    pub direction: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SwitchOrcaBotInplaceEvent {
    pub event: &'static str,
    pub epoch: u64,
    pub bot_name: String,
    pub host_name: String,
}

/// v6.3.0: raise a desktop app window (`switch_app`), or additionally open one whitelisted
/// WeChat chat (`open_wechat_contact`, the only event with a non-empty `wechat_name`).
#[derive(Debug, Clone, Serialize)]
pub struct SwitchAppEvent {
    pub event: &'static str,
    pub epoch: u64,
    pub target_id: String,
    pub label: String,
    pub processes: Vec<String>,
    pub window_classes: Vec<String>,
    pub window_titles: Vec<String>,
    pub wechat_name: String,
}

impl SwitchAppEvent {
    pub fn app(epoch: u64, t: AppTarget) -> Self {
        Self {
            event: "switch_app",
            epoch,
            target_id: t.id,
            label: t.label,
            processes: t.processes,
            window_classes: t.window_classes,
            window_titles: t.window_titles,
            wechat_name: String::new(),
        }
    }

    pub fn wechat_contact(epoch: u64, wechat_name: String, wechat: AppTarget) -> Self {
        Self {
            event: "open_wechat_contact",
            wechat_name,
            ..Self::app(epoch, wechat)
        }
    }
}

/// v6.3.1: operate a browser tab, a page or the WeChat window.
#[derive(Debug, Clone, Serialize)]
pub struct AppControlEvent {
    #[serde(flatten)]
    pub target: SwitchAppEvent,
    pub action: String,
    pub raise: bool,
}

impl From<AppControlRequest> for AppControlEvent {
    fn from(r: AppControlRequest) -> Self {
        Self {
            target: SwitchAppEvent {
                event: "app_control",
                ..SwitchAppEvent::app(r.epoch, r.target)
            },
            action: r.action,
            raise: r.raise,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ScrollOrcaChatEvent {
    pub event: &'static str,
    pub epoch: u64,
    pub direction: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveCaptionEvent {
    pub event: &'static str,
    pub text: String,
    pub is_final: bool,
    pub matched_action: String,
    pub highlight_index: i32,
    pub speech_active: bool,
    pub rms_level: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingsSnapshotEvent {
    pub event: &'static str,
    pub protocol_version: u32,
    pub core_version: &'static str,
    pub wake_word: String,
    pub router_backend: String,
    pub cloud_wire_api: String,
    pub cloud_base_url: String,
    pub cloud_model: String,
    pub cloud_reasoning_effort: String,
    pub has_api_key: bool,
    pub enrolled: bool,
    pub enrolled_count: usize,
    pub dtw_threshold: f32,
    pub kws_self_check_hits: usize,
    pub llm_loaded: bool,
    pub wake_hotkey: String,
    pub continuous_listen_sec: u64,
    pub asr_mode: String,
    pub asr_cloud_base_url: String,
    pub asr_cloud_model: String,
    pub has_asr_api_key: bool,
    pub asr_language_mode: String,
    pub eval_recording: bool,
    pub eval_recording_count: usize,
    pub denoise_mode: String,
    pub owner_focus_enabled: bool,
    pub owner_voiceprint_enabled: bool,
    pub owner_voiceprint_level: String,
    pub owner_enrolled: bool,
    /// "available" | "loading" | "ready" | "missing" | "invalid" | "failed"
    pub denoise_state: &'static str,
    pub owner_focus_state: &'static str,
    pub speaker_state: &'static str,
}

/// Recording the owner's sentences, or one sentence to try.
#[derive(Debug, Clone, Serialize)]
pub struct OwnerVoiceStatusEvent {
    pub event: &'static str,
    pub active: bool,
    pub step: usize,
    pub total: usize,
    pub hint: String,
    pub ok: bool,
    pub enrolled: bool,
    /// The least alike of the enrolled sentences, 0 to 1; 0 when unknown.
    pub quality: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct OwnerVoiceTestEvent {
    pub event: &'static str,
    pub ok: bool,
    pub score: f32,
    pub level: String,
    pub passed: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceAbRow {
    pub name: &'static str,
    pub understood: usize,
    pub total: usize,
    pub ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceAbStatusEvent {
    pub event: &'static str,
    pub active: bool,
    pub done: usize,
    pub total: usize,
    pub rows: Vec<VoiceAbRow>,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudModelsEvent {
    pub event: &'static str,
    pub ok: bool,
    pub models: Vec<String>,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudTestEvent {
    pub event: &'static str,
    pub ok: bool,
    pub latency_ms: u64,
    pub model: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnrollStatusEvent {
    pub event: &'static str,
    pub active: bool,
    pub step: usize,
    pub total: usize,
    pub hint: String,
    pub completed: bool,
    pub ok: bool,
    pub kws_hits: usize,
    pub threshold: f32,
    pub median_rms: f32,
}

impl EnrollStatusEvent {
    /// A line of text without a result.
    pub fn note(active: bool, step: usize, hint: impl Into<String>) -> Self {
        Self {
            event: "enroll_status",
            active,
            step,
            total: 3,
            hint: hint.into(),
            completed: false,
            ok: true,
            kws_hits: 0,
            threshold: 0.0,
            median_rms: 0.0,
        }
    }
}

/// Any body under an event name.
#[derive(Debug, Serialize)]
pub struct Tagged<'a, T: Serialize> {
    pub event: &'static str,
    #[serde(flatten)]
    pub body: &'a T,
}

#[derive(Debug, Clone, Serialize)]
pub struct CmdEnrollStatusEvent {
    pub event: &'static str,
    pub active: bool,
    pub current_slug: String,
    pub current_label: String,
    pub step: usize,
    pub total: usize,
    pub hint: String,
    pub ok: bool,
    pub enrolled_count: usize,
    pub items: Vec<crate::cmd_enrollment::CmdEnrollItemSummary>,
}

struct ClientQueueState {
    queue: VecDeque<(bool /*is_levels*/, String)>,
    closed: bool,
}

struct ClientQueue {
    state: Mutex<ClientQueueState>,
    cv: Condvar,
}

impl ClientQueue {
    fn new() -> Self {
        Self {
            state: Mutex::new(ClientQueueState {
                queue: VecDeque::with_capacity(CLIENT_QUEUE_CAPACITY),
                closed: false,
            }),
            cv: Condvar::new(),
        }
    }

    /// Non-blocking priority-aware push (P1-1):
    /// - `levels` frames only enqueue while `len < LEVELS_WATERMARK` (48), otherwise drop immediately.
    /// - Control events (`!is_levels`) NEVER drop due to `levels`: if `len >= CLIENT_QUEUE_CAPACITY`,
    ///   evict the oldest `levels` frame first to guarantee control delivery.
    fn push(&self, line: String, is_levels: bool) -> (bool /*alive*/, u64 /*dropped_levels*/) {
        let mut st = match self.state.lock() {
            Ok(g) => g,
            Err(_) => return (false, 0),
        };
        if st.closed {
            return (false, 0);
        }
        if is_levels {
            if st.queue.len() >= LEVELS_WATERMARK {
                return (true, 1);
            }
            st.queue.push_back((true, line));
            self.cv.notify_one();
            return (true, 0);
        }

        let mut evicted_levels = 0u64;
        while st.queue.len() >= CLIENT_QUEUE_CAPACITY {
            if let Some(pos) = st.queue.iter().position(|(lv, _)| *lv) {
                st.queue.remove(pos);
                evicted_levels += 1;
            } else {
                break;
            }
        }
        if st.queue.len() < CONTROL_HARD_LIMIT {
            st.queue.push_back((false, line));
            self.cv.notify_one();
        }
        (true, evicted_levels)
    }

    fn pop_blocking(&self) -> Option<String> {
        let mut st = self.state.lock().ok()?;
        loop {
            if let Some((_, msg)) = st.queue.pop_front() {
                return Some(msg);
            }
            if st.closed {
                return None;
            }
            st = self.cv.wait(st).ok()?;
        }
    }

    fn mark_closed(&self) {
        if let Ok(mut st) = self.state.lock() {
            st.closed = true;
            self.cv.notify_all();
        }
    }
}

struct ClientHandle {
    queue: Arc<ClientQueue>,
}

/// Non-blocking per-client priority-bounded IPC broadcaster (capacity 64, levels watermark 48).
/// Audio main loop NEVER blocks on slow/hung TCP sockets; levels frames are dropped/evicted first
/// so control events (`state`, `release_wetype`, `live_caption`, `dictation_channel`, `hello_ack`)
/// are NEVER dropped due to levels backpressure.
pub struct IpcBroadcaster {
    clients: Arc<Mutex<Vec<ClientHandle>>>,
    dropped_levels: Arc<AtomicU64>,
}

impl IpcBroadcaster {
    pub fn start(port: u16, cmd_tx: Sender<UiCommand>) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("IPC bind 127.0.0.1:{} failed: {}", port, e))?;
        let clients: Arc<Mutex<Vec<ClientHandle>>> = Arc::new(Mutex::new(Vec::new()));
        let clients_accept = Arc::clone(&clients);
        let dropped_levels = Arc::new(AtomicU64::new(0));

        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.set_nodelay(true);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let q = Arc::new(ClientQueue::new());
                if let Ok(read_clone) = stream.try_clone() {
                    let tx = cmd_tx.clone();
                    let q_reader = Arc::clone(&q);
                    std::thread::spawn(move || {
                        let reader = BufReader::new(read_clone);
                        for line in reader.lines().map_while(Result::ok) {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            if let Ok(cmd) = serde_json::from_str::<UiCommand>(trimmed) {
                                // Unicast hello_ack once directly to THIS client on Hello (P2-1)
                                if let UiCommand::Hello {
                                    protocol_version, ..
                                } = &cmd
                                {
                                    let compat = *protocol_version == PROTOCOL_VERSION;
                                    if let Ok(mut ack) = serde_json::to_string(&HelloAckEvent {
                                        event: "hello_ack",
                                        protocol_version: PROTOCOL_VERSION,
                                        core_version: CORE_VERSION,
                                        compatible: compat,
                                    }) {
                                        ack.push('\n');
                                        let _ = q_reader.push(ack, false);
                                    }
                                }
                                let _ = tx.send(cmd);
                            }
                        }
                        q_reader.mark_closed();
                    });
                }
                let q_writer = Arc::clone(&q);
                std::thread::spawn(move || {
                    while let Some(msg) = q_writer.pop_blocking() {
                        if stream.write_all(msg.as_bytes()).is_err() {
                            break;
                        }
                    }
                    q_writer.mark_closed();
                });
                if let Ok(mut list) = clients_accept.lock() {
                    list.push(ClientHandle { queue: q });
                }
            }
        });

        Ok(Self {
            clients,
            dropped_levels,
        })
    }

    pub fn dropped_levels_count(&self) -> u64 {
        self.dropped_levels.load(Ordering::Relaxed)
    }

    /// Broadcast high-priority control/state events (non-blocking, evicts levels if full).
    pub fn broadcast_json<T: Serialize>(&self, payload: &T) {
        self.broadcast_internal(payload, false);
    }

    /// Broadcast high-frequency audio levels (non-blocking, drops immediately above watermark).
    pub fn broadcast_levels(&self, payload: &AudioLevelEvent) {
        self.broadcast_internal(payload, true);
    }

    fn broadcast_internal<T: Serialize>(&self, payload: &T, is_levels: bool) {
        let mut line = match serde_json::to_string(payload) {
            Ok(s) => s,
            Err(_) => return,
        };
        line.push('\n');
        if let Ok(mut list) = self.clients.lock() {
            list.retain(|client| {
                let (alive, dropped) = client.queue.push(line.clone(), is_levels);
                if dropped > 0 {
                    self.dropped_levels.fetch_add(dropped, Ordering::Relaxed);
                }
                alive
            });
        }
    }
}
