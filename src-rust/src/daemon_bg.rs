use crate::app_control::{is_control_command, scroll_direction};
use crate::app_retry::FinishedRetry;
use crate::app_switch::{is_app_command, is_contact_command, SwitchCatalog};
use crate::audio_pipeline::AudioPipeline;
use crate::config::AppConfig;
use crate::dpapi;
use crate::enrollment::EnrollmentProfile;
use crate::ipc::{
    CloudModelsEvent, CloudTestEvent, IpcBroadcaster, SettingsSnapshotEvent, CORE_VERSION,
    PROTOCOL_VERSION,
};
use crate::llama::{IntentRouter, LlamaServerManager, RouterDecision};
use crate::logger;
use crate::orca_cli::{BotEntry, DispatchResult, NeedsYouFetchResult, NeedsYouItem, OrcaCli};
use crate::sensevoice::LazySenseVoiceManager;
use crate::state_machine::{VoiceState, VoiceStateMachine, WetypeFinalOutcome};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};

pub enum BgEvent {
    BotsRefreshed(Vec<BotEntry>),
    RouteFinished {
        epoch: u64,
        result: Result<RouterDecision, String>,
    },
    SendFinished {
        epoch: u64,
        result: DispatchResult,
    },
    CloudModelsFetched(CloudModelsEvent),
    CloudTestFinished(CloudTestEvent),
    NeedsYouFetched {
        epoch: u64,
        result: Result<NeedsYouFetchResult, String>,
    },
    NeedsYouSendFinished {
        epoch: u64,
        result: DispatchResult,
    },
    FallbackAsrFinished {
        epoch: u64,
        result: Result<String, String>,
    },
    AppRetryFinished(FinishedRetry),
}

pub fn make_settings_snapshot(
    cfg: &AppConfig,
    profile: Option<&EnrollmentProfile>,
    llm_loaded: bool,
) -> SettingsSnapshotEvent {
    SettingsSnapshotEvent {
        event: "settings_snapshot",
        protocol_version: PROTOCOL_VERSION,
        core_version: CORE_VERSION,
        wake_word: cfg.wake_word.clone(),
        router_backend: cfg.router_backend.clone(),
        cloud_wire_api: cfg.cloud_wire_api.clone(),
        cloud_base_url: cfg.cloud_base_url.clone(),
        cloud_model: cfg.cloud_model.clone(),
        cloud_reasoning_effort: cfg.cloud_reasoning_effort.clone(),
        has_api_key: dpapi::has_saved_secret(&AppConfig::dpapi_key_path()),
        enrolled: profile.is_some(),
        enrolled_count: profile.map(|p| p.templates.len()).unwrap_or(0),
        dtw_threshold: profile.map(|p| p.dtw_threshold).unwrap_or(0.0),
        kws_self_check_hits: profile.map(|p| p.kws_self_check_hits).unwrap_or(0),
        llm_loaded,
        wake_hotkey: cfg.wake_hotkey.clone(),
        continuous_listen_sec: cfg.continuous_listen_sec,
    }
}

pub fn describe_cmd_receipt(kw: &str, sm: &VoiceStateMachine) -> (String, i32) {
    if is_control_command(kw)
        || (matches!(sm.state, VoiceState::ReadingApp(_)) && scroll_direction(kw).is_some())
    {
        return sm.describe_control_receipt(kw);
    }
    match kw {
        "关闭" | "取消" | "退出" | "算了" | "关闭窗口" | "取消发送" | "取消操作"
        | "退出小冰" | "退出小卡" => ("已关闭".to_string(), -1),
        "查看待处理" | "第零个" => ("查看待处理任务".to_string(), 0),
        "下一个" | "上一个" => {
            if !sm.needs_you_items.is_empty() {
                (
                    format!(
                        "切换至 {}/{}",
                        sm.needs_you_index + 1,
                        sm.needs_you_items.len()
                    ),
                    -1,
                )
            } else {
                (kw.to_string(), -1)
            }
        }
        "往下翻" | "往下滚" => ("向下翻页".to_string(), -1),
        "往上翻" | "往上滚" => ("向上翻页".to_string(), -1),
        "滚到底部" => ("滚到底部".to_string(), -1),
        "滚到顶部" => ("滚到顶部".to_string(), -1),
        "回复" => ("开始说话".to_string(), -1),
        "第一" | "第一个" | "选一" => ("已选中 1".to_string(), 1),
        "第二" | "第二个" | "选二" => ("已选中 2".to_string(), 2),
        "第三" | "第三个" | "选三" => ("已选中 3".to_string(), 3),
        "第四" | "第四个" | "选四" => ("已选中 4".to_string(), 4),
        "第五" | "第五个" | "选五" => ("已选中 5".to_string(), 5),
        "第六" | "第六个" | "选六" => ("已选中 6".to_string(), 6),
        "其他" => ("自定义回复".to_string(), 0),
        "发送" | "发出去" => {
            // Bug 4: If high-risk guard kept us in PreviewConfirm / ConfirmingNeedsYouReply,
            // show explicit amber warning receipt (`highlight_index = -2`) instead of false green!
            if matches!(
                sm.state,
                crate::state_machine::VoiceState::PreviewConfirm
                    | crate::state_machine::VoiceState::ConfirmingNeedsYouReply
            ) {
                ("需说「确认发送」".to_string(), -2)
            } else {
                ("已确认发送".to_string(), -1)
            }
        }
        "确认发送" => ("已确认发送".to_string(), -1),
        "换机器人" | "切换机器人" => ("切换机器人".to_string(), -1),
        "重选" => ("返回选项".to_string(), -1),
        "重说" => ("重新收音".to_string(), -1),
        "打开窗口" => {
            if let Some(ref b) = sm.selected_bot {
                (format!("正在切到 {}", b.name), -1)
            } else {
                ("正在切到主聊天页".to_string(), -1)
            }
        }
        other if other.starts_with("打开:") => {
            if let Some(b) = resolve_open_bot_for_keyword(other, &sm.bots) {
                (format!("正在切到 {}", b.name), b.index as i32)
            } else {
                ("正在切到主聊天页".to_string(), -1)
            }
        }
        other if is_app_command(other) || is_contact_command(other) => {
            sm.describe_switch_receipt(other)
        }
        other => (format!("已选中 {}", other), -1),
    }
}

pub fn resolve_api_key_for_probe(provided: Option<String>) -> Option<String> {
    if let Some(k) = provided {
        let t = k.trim().to_string();
        if !t.is_empty() {
            return Some(t);
        }
    }
    dpapi::load_secret_from_file(&AppConfig::dpapi_key_path())
        .ok()
        .flatten()
}

pub fn resolve_bot_for_keyword(kw: &str, bots: &[BotEntry]) -> Option<BotEntry> {
    match kw {
        "第一" | "第一个" | "选一" => bots.iter().find(|b| b.index == 1).cloned(),
        "第二" | "第二个" | "选二" => bots.iter().find(|b| b.index == 2).cloned(),
        "第三" | "第三个" | "选三" => bots.iter().find(|b| b.index == 3).cloned(),
        "第四" | "第四个" | "选四" => bots.iter().find(|b| b.index == 4).cloned(),
        "第五" | "第五个" | "选五" => bots.iter().find(|b| b.index == 5).cloned(),
        "第六" | "第六个" | "选六" => bots.iter().find(|b| b.index == 6).cloned(),
        "本机" => bots
            .iter()
            .find(|b| b.server_on.is_none())
            .or_else(|| bots.first())
            .cloned(),
        raw => {
            let needle = raw.strip_prefix("机器人:").unwrap_or(raw).trim();
            if needle.is_empty() {
                return None;
            }
            let needle_low = needle.to_lowercase();
            // 1) Exact match (case-insensitive)
            if let Some(exact) = bots.iter().find(|b| b.name.to_lowercase() == needle_low) {
                return Some(exact.clone());
            }
            // 2) Generic bilingual alias equivalence (AssistantBot/主助理, DevBot/开发助手, OpsBot/运维助手, ResearchBot/研究助手)
            let eq_pair: Option<&[&str]> = match needle_low.as_str() {
                "主助理" | "assistantbot" | "assistant" => Some(&["主助理", "assistantbot"]),
                "开发助手" | "devbot" | "研发助手" => Some(&["开发助手", "devbot"]),
                "运维助手" | "opsbot" => Some(&["运维助手", "opsbot"]),
                "研究助手" | "researchbot" => Some(&["研究助手", "researchbot"]),
                _ => None,
            };
            if let Some(eqs) = eq_pair {
                if let Some(found) = bots.iter().find(|b| {
                    let bl = b.name.to_lowercase();
                    eqs.iter().any(|e| bl == *e)
                }) {
                    return Some(found.clone());
                }
            }
            // 3) Unique substring match against live `orca bot list` entries
            let matches: Vec<&BotEntry> = bots
                .iter()
                .filter(|b| b.name.to_lowercase().contains(&needle_low))
                .collect();
            if matches.len() == 1 {
                return Some(matches[0].clone());
            }
            None
        }
    }
}

pub fn resolve_open_bot_for_keyword(kw: &str, bots: &[BotEntry]) -> Option<BotEntry> {
    let target = kw.strip_prefix("打开:")?;
    match target {
        "1" => bots.iter().find(|b| b.index == 1).cloned(),
        "2" => bots.iter().find(|b| b.index == 2).cloned(),
        "3" => bots.iter().find(|b| b.index == 3).cloned(),
        "4" => bots.iter().find(|b| b.index == 4).cloned(),
        "5" => bots.iter().find(|b| b.index == 5).cloned(),
        "6" => bots.iter().find(|b| b.index == 6).cloned(),
        other => resolve_bot_for_keyword(other, bots),
    }
}

/// Re-read app targets and the WeChat whitelist. Pipeline and state machine share one snapshot,
/// so a `微信找:<index>` command can never resolve against a different list.
pub fn reload_switch_catalog(sm: &mut VoiceStateMachine, pipeline: &mut AudioPipeline) {
    let catalog = Arc::new(SwitchCatalog::load());
    pipeline.switch_catalog = Arc::clone(&catalog);
    sm.set_switch_catalog(catalog);
}

pub fn spawn_refresh_bots(orca: Arc<OrcaCli>, bg_tx: mpsc::Sender<BgEvent>) {
    std::thread::spawn(move || {
        if let Ok(list) = orca.list_bots() {
            if !list.is_empty() {
                let _ = bg_tx.send(BgEvent::BotsRefreshed(list));
            }
        }
    });
}

pub fn spawn_async_route(
    cfg: AppConfig,
    llama: Arc<LlamaServerManager>,
    bots: Vec<BotEntry>,
    epoch: u64,
    text: String,
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
) {
    std::thread::spawn(move || {
        if session_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let router = IntentRouter::new(cfg, llama);
        let res = router.route("listening", &text, &bots).map(|t| t.decision);
        if session_epoch.load(Ordering::SeqCst) == epoch {
            let _ = bg_tx.send(BgEvent::RouteFinished { epoch, result: res });
        }
    });
}

pub fn spawn_async_send(
    orca: Arc<OrcaCli>,
    epoch: u64,
    bot: BotEntry,
    body: String,
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
) {
    std::thread::spawn(move || {
        if session_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let res = orca.send_to_bot(&bot, None, &body);
        logger::log_event(
            "dispatch_bot",
            json!({
                "epoch": epoch,
                "bot": bot.name,
                "ok": res.ok,
                "dry_run": res.dry_run,
                "len": body.chars().count(),
                "message": res.message,
            }),
        );
        let _ = bg_tx.send(BgEvent::SendFinished { epoch, result: res });
    });
}

pub fn spawn_fetch_needs_you(
    orca: Arc<OrcaCli>,
    bots: Vec<BotEntry>,
    epoch: u64,
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
) {
    std::thread::spawn(move || {
        if session_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let res = orca.fetch_all_needs_you(&bots);
        if session_epoch.load(Ordering::SeqCst) == epoch {
            let _ = bg_tx.send(BgEvent::NeedsYouFetched { epoch, result: res });
        }
    });
}

pub fn spawn_send_needs_you_reply(
    orca: Arc<OrcaCli>,
    epoch: u64,
    item: NeedsYouItem,
    reply_text: String,
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
) {
    std::thread::spawn(move || {
        if session_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let res = orca.send_needs_you_reply(&item, &reply_text);
        logger::log_event(
            "dispatch_needs_you_reply",
            json!({
                "epoch": epoch,
                "bot": item.bot_name,
                "env": item.environment,
                "item": item.number,
                "ok": res.ok,
                "dry_run": res.dry_run,
                "message": res.message,
            }),
        );
        let _ = bg_tx.send(BgEvent::NeedsYouSendFinished { epoch, result: res });
    });
}

pub fn spawn_fallback_transcribe(
    sv_mgr: Arc<Mutex<LazySenseVoiceManager>>,
    epoch: u64,
    samples: Vec<f32>,
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
) {
    std::thread::spawn(move || {
        if session_epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        let result = match sv_mgr.lock() {
            Ok(mut mgr) => mgr.transcribe(&samples),
            Err(_) => Err("sensevoice_mutex_poisoned".to_string()),
        };
        if session_epoch.load(Ordering::SeqCst) == epoch {
            let _ = bg_tx.send(BgEvent::FallbackAsrFinished { epoch, result });
        }
    });
}

/// Dispatch local SenseVoiceSmall fallback transcription cleanly (P0-1):
/// - If recorded buffer `< 1600` samples (< 0.1s), immediately completes as empty without waiting for timeout.
/// - Otherwise arms the 15.0s fallback watchdog (`begin_fallback_transcribe`) so 228MB ONNX cold-load
///   is NEVER prematurely killed by the 3.0s WeType IPC watchdog!
#[allow(clippy::too_many_arguments)]
pub fn dispatch_fallback_transcribe(
    sm: &mut VoiceStateMachine,
    pipeline: &mut AudioPipeline,
    sv_mgr: &Arc<Mutex<LazySenseVoiceManager>>,
    cfg: &AppConfig,
    llama: &Arc<LlamaServerManager>,
    orca: &Arc<OrcaCli>,
    session_epoch: &Arc<AtomicU64>,
    bg_tx: &mpsc::Sender<BgEvent>,
    ipc: &IpcBroadcaster,
    epoch: u64,
) {
    let samples = pipeline.take_fallback_buffer();
    if samples.len() < 1600 {
        logger::log_event(
            "fallback_asr_short_audio",
            json!({ "epoch": epoch, "samples": samples.len() }),
        );
        handle_wetype_final(
            sm,
            pipeline,
            cfg,
            llama,
            orca,
            session_epoch,
            bg_tx,
            ipc,
            "",
            epoch,
        );
        return;
    }
    sm.begin_fallback_transcribe(std::time::Instant::now());
    ipc.broadcast_json(&sm.snapshot());
    spawn_fallback_transcribe(
        Arc::clone(sv_mgr),
        epoch,
        samples,
        Arc::clone(session_epoch),
        bg_tx.clone(),
    );
}

pub fn sync_session_epoch(session_epoch: &AtomicU64, sm: &VoiceStateMachine) {
    session_epoch.fetch_max(sm.epoch, Ordering::SeqCst);
}

#[allow(clippy::too_many_arguments)]
pub fn handle_wetype_final(
    sm: &mut VoiceStateMachine,
    pipeline: &mut AudioPipeline,
    cfg: &AppConfig,
    llama: &Arc<LlamaServerManager>,
    orca: &Arc<OrcaCli>,
    session_epoch: &Arc<AtomicU64>,
    bg_tx: &mpsc::Sender<BgEvent>,
    ipc: &IpcBroadcaster,
    text: &str,
    epoch: u64,
) {
    let outcome = sm.on_wetype_final(text, epoch);
    // P0-1: Always keep session_epoch >= sm.epoch after any internal epoch bump (e.g. stage2_retry_intent / cancel)!
    sync_session_epoch(session_epoch, sm);
    match outcome {
        WetypeFinalOutcome::Route(ep, final_text) => {
            ipc.broadcast_json(&sm.snapshot());
            spawn_async_route(
                cfg.clone(),
                Arc::clone(llama),
                sm.bots.clone(),
                ep,
                final_text,
                Arc::clone(session_epoch),
                bg_tx.clone(),
            );
        }
        WetypeFinalOutcome::CheckNeedsYou(ep) => {
            ipc.broadcast_json(&sm.snapshot());
            spawn_fetch_needs_you(
                Arc::clone(orca),
                sm.bots.clone(),
                ep,
                Arc::clone(session_epoch),
                bg_tx.clone(),
            );
        }
        WetypeFinalOutcome::None => {
            if matches!(
                sm.state,
                crate::state_machine::VoiceState::Listening
                    | crate::state_machine::VoiceState::ListeningNeedsYouCustom
            ) {
                pipeline.clear_fallback_buffer();
                pipeline.reset_for_state_change(false);
                pipeline.arm_listening_kws_mute(
                    std::time::Instant::now(),
                    std::time::Duration::from_millis(500),
                );
            } else if sm.state == crate::state_machine::VoiceState::Standby {
                pipeline.clear_fallback_buffer();
                pipeline.reset_for_state_change(true);
            } else {
                pipeline.arm_entry_guard_for_state(sm.state, std::time::Instant::now());
            }
            ipc.broadcast_json(&sm.snapshot());
        }
    }
}
