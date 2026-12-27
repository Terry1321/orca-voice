//! v6.3.0 second opinion for app switching (docs/V63_APP_SWITCH_CONTRACT.md §一.4).
//! The small streaming model clips short phrases such as 「切欧卡」 or spelled letters such as 「WPS」.
//! When a short card utterance matched nothing, the same audio is transcribed once more by the
//! already shipped SenseVoiceSmall on a background thread. Only an app switch or (v6.3.1) a tab or WeChat
//! window command may come out of it: never a contact, a bot, a send or a close.
use crate::app_control::{allows_control, control_for_near_homophone, is_control_command, mentions_control};
use crate::app_switch::{
    arbitrate_switch, is_app_command, is_lone_negation, normalize_name, starts_with_app_verb,
    SwitchArbitration, SwitchCatalog, SWITCH_STATES,
};
use crate::audio_pipeline::AudioPipeline;
use crate::daemon_bg::{describe_cmd_receipt, sync_session_epoch, BgEvent};
use crate::ipc::{AppControlEvent, IpcBroadcaster, LiveCaptionEvent, SwitchAppEvent};
use crate::logger;
use crate::orca_cli::BotEntry;
use crate::sensevoice::LazySenseVoiceManager;
use crate::state_machine::{KwsDispatchAction, VoiceState, VoiceStateMachine};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub const RETRY_SOURCE: &str = "sensevoice_retry";
/// Longer speech is not one of our phrases; it also bounds the decode cost.
const MAX_HEARD_CHARS: usize = 6;
const MAX_HEARD_CONTROL_CHARS: usize = 9;
const MIN_SAMPLES: usize = 16000 / 4;
/// The pipeline caps the utterance buffer here, so a full buffer may have lost its ending.
pub const UTTERANCE_CAP_SAMPLES: usize = 16000 * 3;
/// A later answer would surprise the user.
const MAX_AGE: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, PartialEq)]
pub struct AppRetry {
    /// Identifies the utterance; any newer utterance or card change invalidates it.
    pub seq: u64,
    pub state: VoiceState,
    pub heard: String,
    pub kws: Option<String>,
    pub samples: Vec<f32>,
}

/// A finished second transcription waiting to be applied.
#[derive(Debug, Clone)]
pub struct FinishedRetry {
    pub epoch: u64,
    pub retry: AppRetry,
    pub text: String,
    pub started: Instant,
}

/// Speech detection lags the voice by a few frames, so a result waits this long (8 x 32ms) in silence
/// before it counts. Someone who has just started to speak is therefore always noticed first.
pub const QUIET_FRAMES: u32 = 8;
/// The speech detector needs a few frames to notice a voice. A frame this much louder than the room
/// is not quiet, whatever the detector says.
const LOUD_OVER_ROOM: f32 = 2.5;
const MIN_ROOM_RMS: f32 = 0.00003;
/// After a lone 「别」 the next sentence must not switch anything if it starts within this time.
const NEGATION_HOLD: Duration = Duration::from_millis(1500);

/// Decides whether a late result still belongs to the last thing the user said.
#[derive(Debug, Default)]
pub struct RetryGate {
    seq: u64,
    vad: bool,
    loud: bool,
    room_rms: Option<f32>,
    hold_until: Option<Instant>,
    held: bool,
    parked: Option<(FinishedRetry, u32)>,
}

impl RetryGate {
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Everything requested before this moment is void.
    pub fn invalidate(&mut self) {
        self.seq += 1;
        self.parked = None;
    }

    /// Once per audio frame, before anything else.
    pub fn on_frame(&mut self, vad_speech: bool, raw_rms: f32) {
        if vad_speech && !self.vad {
            self.invalidate();
        }
        self.vad = vad_speech;
        let room = self.room_rms.unwrap_or(raw_rms).max(MIN_ROOM_RMS);
        self.loud = raw_rms > room * LOUD_OVER_ROOM;
        if !vad_speech {
            // Rises slowly enough not to mistake a voice for the room, yet follows a room that became
            // louder, so steady noise cannot block results for good.
            self.room_rms = Some((room * 0.95 + raw_rms * 0.05).min(room * 1.05));
        }
    }

    /// The command recogniser opened a new sentence.
    pub fn begin_sentence(&mut self, now: Instant) {
        self.invalidate();
        self.held = self.hold_until.take().is_some_and(|t| now <= t);
    }

    pub fn end_sentence(&mut self, text: &str, now: Instant) {
        self.invalidate();
        if is_lone_negation(text) {
            self.hold_until = Some(now + NEGATION_HOLD);
        }
    }

    /// The current sentence directly follows a lone negation.
    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn park(&mut self, done: FinishedRetry) {
        if done.retry.seq == self.seq {
            self.parked = Some((done, QUIET_FRAMES));
        }
    }

    /// Once per frame after processing it. `busy`: a sentence is open or has unfinished text.
    pub fn take_ready(&mut self, busy: bool) -> Option<FinishedRetry> {
        if busy {
            self.parked = None;
            return None;
        }
        let sound = self.vad || self.loud;
        let (_, left) = self.parked.as_mut()?;
        if sound {
            // The tail of the same sentence, a noise, or a voice the detector has not noticed yet;
            // in the last case `on_frame` voids the result as soon as it does. Count from here.
            *left = QUIET_FRAMES;
            return None;
        }
        *left = left.saturating_sub(1);
        if *left > 0 {
            return None;
        }
        self.parked.take().map(|(done, _)| done)
    }
}

/// The streaming text keeps its veto: a negation or question heard by either model stops the switch.
pub fn worth_retry(heard: &str, state: &str, samples: usize, catalog: &SwitchCatalog) -> bool {
    let norm = normalize_name(heard);
    let chars = norm.chars().count();
    // Our longer phrases (「聚焦微信输入框」) are only worth it when one of our nouns came through.
    let limit = if mentions_control(&norm, &[]) { MAX_HEARD_CONTROL_CHARS } else { MAX_HEARD_CHARS };
    SWITCH_STATES.contains(&state)
        && (1..=limit).contains(&chars)
        && (MIN_SAMPLES..UTTERANCE_CAP_SAMPLES).contains(&samples)
        && !catalog.is_vetoed(heard)
}

/// Some app switch or control command only when the second transcript is a complete phrase of ours.
pub fn resolve_retry(
    text: &str,
    retry: &AppRetry,
    catalog: &SwitchCatalog,
    bots: &[BotEntry],
) -> Option<String> {
    let state = retry.state.as_str();
    if !worth_retry(&retry.heard, state, retry.samples.len(), catalog) || catalog.is_vetoed(text) {
        return None;
    }
    if let SwitchArbitration::Command(cmd, _) =
        arbitrate_switch(text, retry.kws.as_deref(), state, catalog, bots)
    {
        return (is_app_command(&cmd) || is_control_command(&cmd)).then_some(cmd);
    }
    // Both models misheard 「标签」, or one did and the keyword spotter names the same command.
    if let Some(cmd) = control_for_near_homophone(text, state) {
        let agrees = retry.kws.as_deref() == Some(cmd.as_str())
            || control_for_near_homophone(&retry.heard, state).as_deref() == Some(cmd.as_str());
        return (agrees && allows_control(state)).then_some(cmd);
    }
    // Both models heard 「打开/切…」 and the noun is a known mishearing of exactly one target.
    if starts_with_app_verb(&retry.heard) {
        return catalog.command_for_near_homophone(text);
    }
    None
}

/// Runs the slow model off the audio loop. Skipped while the model is busy, so requests never queue.
/// The model is shared with fallback dictation: a request that went stale while the model was loading
/// is dropped before decoding, so dictation only ever waits for the load it needs itself.
pub fn spawn_app_retry(
    sv_mgr: Arc<Mutex<LazySenseVoiceManager>>,
    epoch: u64,
    retry: AppRetry,
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
) {
    let started = Instant::now();
    std::thread::spawn(move || {
        let current = || session_epoch.load(Ordering::SeqCst) == epoch;
        let result = match sv_mgr.try_lock() {
            Ok(mut mgr) if current() => mgr.ensure_loaded().and_then(|()| {
                if current() {
                    mgr.transcribe(&retry.samples).map(Some)
                } else {
                    Ok(None)
                }
            }),
            _ => return,
        };
        match result {
            Ok(Some(text)) => {
                let _ = bg_tx.send(BgEvent::AppRetryFinished(FinishedRetry {
                    epoch,
                    retry,
                    text,
                    started,
                }));
            }
            Ok(None) => {}
            Err(e) => logger::log_event("app_retry_unavailable", json!({ "error": e })),
        }
    });
}

/// Applies a second opinion released by `RetryGate::take_ready`, which already proved that nobody
/// spoke since. The rest of the situation is checked again here.
pub fn apply_app_retry(
    sm: &mut VoiceStateMachine,
    pipeline: &mut AudioPipeline,
    session_epoch: &AtomicU64,
    ipc: &IpcBroadcaster,
    done: &FinishedRetry,
) {
    let (retry, text, started) = (&done.retry, done.text.as_str(), done.started);
    if sm.epoch != done.epoch
        || session_epoch.load(Ordering::SeqCst) != done.epoch
        || sm.state != retry.state
        || !pipeline.is_idle_since(retry.seq)
        || started.elapsed() > MAX_AGE
    {
        return;
    }
    let Some(cmd) = resolve_retry(text, retry, &pipeline.switch_catalog, &sm.bots) else {
        return;
    };
    // An action inside the open bar keeps its epoch, so a slower earlier result still counts.
    let next_ep = if is_app_command(&cmd) || sm.control_leaves_card(&cmd) {
        session_epoch.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        sm.epoch
    };
    let (changed, act) = sm.on_kws_command(&cmd, next_ep);
    sync_session_epoch(session_epoch, sm);
    logger::log_event(
        "app_retry_hit",
        json!({ "keyword": cmd, "source": RETRY_SOURCE, "elapsed_ms": started.elapsed().as_millis() as u64 }),
    );
    let (matched_action, highlight_index) = describe_cmd_receipt(&cmd, sm);
    ipc.broadcast_json(&LiveCaptionEvent {
        event: "live_caption",
        text: text.to_string(),
        is_final: true,
        matched_action,
        highlight_index,
        speech_active: true,
        rms_level: 0.0,
    });
    if changed {
        pipeline.arm_entry_guard_for_state(sm.state, Instant::now());
        ipc.broadcast_json(&sm.snapshot());
    }
    match act {
        KwsDispatchAction::SwitchApp(ep, target) => ipc.broadcast_json(&SwitchAppEvent::app(ep, target)),
        KwsDispatchAction::AppControl(request) => ipc.broadcast_json(&AppControlEvent::from(request)),
        _ => {}
    }
}
