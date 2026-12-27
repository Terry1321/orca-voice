//! v6.3.0 second opinion for app switching (docs/V63_APP_SWITCH_CONTRACT.md §一.4).
//! The small streaming model clips short phrases such as 「切欧卡」 or spelled letters such as 「WPS」.
//! When a short card utterance matched nothing, the same audio is transcribed once more by the
//! already shipped SenseVoiceSmall on a background thread. Only an app switch may come out of it:
//! never a contact, a bot, a send or a close.
use crate::app_switch::{
    arbitrate_switch, has_question_or_negation, is_app_command, normalize_name, starts_with_app_verb,
    SwitchArbitration, SwitchCatalog, SWITCH_STATES,
};
use crate::audio_pipeline::AudioPipeline;
use crate::daemon_bg::{describe_cmd_receipt, sync_session_epoch, BgEvent};
use crate::ipc::{IpcBroadcaster, LiveCaptionEvent, SwitchAppEvent};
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

/// The streaming text keeps its veto: a negation or question heard by either model stops the switch.
pub fn worth_retry(heard: &str, state: &str, samples: usize) -> bool {
    let chars = normalize_name(heard).chars().count();
    SWITCH_STATES.contains(&state)
        && (1..=MAX_HEARD_CHARS).contains(&chars)
        && (MIN_SAMPLES..UTTERANCE_CAP_SAMPLES).contains(&samples)
        && !has_question_or_negation(heard)
}

/// `Some("软件:<id>")` only when the second transcript is a complete switch phrase.
pub fn resolve_retry(
    text: &str,
    retry: &AppRetry,
    catalog: &SwitchCatalog,
    bots: &[BotEntry],
) -> Option<String> {
    let state = retry.state.as_str();
    if !worth_retry(&retry.heard, state, retry.samples.len()) {
        return None;
    }
    if let SwitchArbitration::Command(cmd, _) =
        arbitrate_switch(text, retry.kws.as_deref(), state, catalog, bots)
    {
        return is_app_command(&cmd).then_some(cmd);
    }
    // Both models heard 「打开/切…」 and the noun is a known mishearing of exactly one target.
    if starts_with_app_verb(&retry.heard) {
        return catalog.command_for_near_homophone(text);
    }
    None
}

/// Runs the slow model off the audio loop. Skipped while the model is busy, so requests never queue.
pub fn spawn_app_retry(
    sv_mgr: Arc<Mutex<LazySenseVoiceManager>>,
    epoch: u64,
    retry: AppRetry,
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
) {
    let started = Instant::now();
    std::thread::spawn(move || {
        let result = match sv_mgr.try_lock() {
            Ok(mut mgr) => mgr.transcribe(&retry.samples),
            Err(_) => return,
        };
        match result {
            Ok(text) if session_epoch.load(Ordering::SeqCst) == epoch => {
                let _ = bg_tx.send(BgEvent::AppRetryFinished {
                    epoch,
                    retry,
                    text,
                    started,
                });
            }
            Ok(_) => {}
            Err(e) => logger::log_event("app_retry_unavailable", json!({ "error": e })),
        }
    });
}

/// Applies a finished second opinion if the user is still where they were when they spoke.
#[allow(clippy::too_many_arguments)]
pub fn apply_app_retry(
    sm: &mut VoiceStateMachine,
    pipeline: &mut AudioPipeline,
    session_epoch: &AtomicU64,
    ipc: &IpcBroadcaster,
    epoch: u64,
    retry: &AppRetry,
    text: &str,
    started: Instant,
) {
    if sm.epoch != epoch
        || sm.state != retry.state
        || !pipeline.is_latest_utterance(retry.seq)
        || started.elapsed() > MAX_AGE
    {
        return;
    }
    let Some(cmd) = resolve_retry(text, retry, &pipeline.switch_catalog, &sm.bots) else {
        return;
    };
    let next_ep = session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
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
    if let KwsDispatchAction::SwitchApp(ep, target) = act {
        ipc.broadcast_json(&SwitchAppEvent::app(ep, target));
    }
}
