//! Work that must not block the microphone loop, and the events it answers with.
use super::voice::Heard;
use crate::asr::language::LanguageMode;
use crate::asr::{AsrMode, AsrOutput};
use crate::audio_front::models::Kind;
use crate::audio_front::VoiceFront;
use super::owner::OwnerNews;
use crate::config::AppConfig;
use crate::dpapi;
use crate::eval_recordings;
use crate::enrollment::EnrollmentProfile;
use crate::host::llm_planner;
use crate::host::tool::ActionPlan;
use crate::ipc::{CloudModelsEvent, CloudTestEvent, SettingsSnapshotEvent, VoiceAbStatusEvent, CORE_VERSION, PROTOCOL_VERSION};
use crate::llama::{IntentRouter, LlamaServerManager, RouterDecision};
use crate::logger;
use crate::plugins::browser::bookmarks::BookmarkIndex;
use crate::plugins::orca::cli::{BotEntry, DispatchResult, NeedsYouFetchResult, NeedsYouItem, OrcaCli};
use crate::plugins::orca::names::resolve_open_bot_for_keyword;
use crate::session::control::{is_desktop_command, HOME_CMD, scroll_direction};
use crate::session::{VoiceState, VoiceStateMachine};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};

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
    Owner(OwnerNews),
    VoiceAb(VoiceAbStatusEvent),
    /// One sentence as text. Never sent for a session that has ended.
    Heard(Heard, Result<AsrOutput, String>),
    Planned {
        epoch: u64,
        /// The sentence the plan answers; a newer sentence makes it worthless.
        utterance: u64,
        result: Result<ActionPlan, String>,
    },
    BookmarksIndexed(BookmarkIndex),
}

pub fn make_settings_snapshot(
    cfg: &AppConfig,
    profile: Option<&EnrollmentProfile>,
    llm_loaded: bool,
    front: &VoiceFront,
    owner_enrolled: bool,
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
        asr_mode: AsrMode::parse(&cfg.asr_mode).as_str().to_string(),
        asr_cloud_base_url: cfg.asr_cloud_base_url.clone(),
        asr_cloud_model: cfg.asr_cloud_model.clone(),
        has_asr_api_key: dpapi::has_saved_secret(&AppConfig::asr_key_path()),
        asr_language_mode: LanguageMode::parse(&cfg.asr_language_mode).as_str().to_string(),
        eval_recording: cfg.eval_recording,
        eval_recording_count: eval_recordings::count(&AppConfig::eval_recordings_dir()),
        denoise_mode: cfg.denoise_mode.clone(),
        owner_focus_enabled: cfg.owner_focus_enabled,
        owner_voiceprint_enabled: cfg.owner_voiceprint_enabled,
        owner_voiceprint_level: cfg.owner_voiceprint_level.clone(),
        owner_enrolled,
        denoise_state: front.state(Kind::Denoiser).as_str(),
        owner_focus_state: front.state(Kind::OwnerFocus).as_str(),
        speaker_state: front.state(Kind::Speaker).as_str(),
    }
}

pub fn describe_cmd_receipt(kw: &str, sm: &VoiceStateMachine) -> (String, i32) {
    if (is_desktop_command(kw) && kw != HOME_CMD)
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
                VoiceState::PreviewConfirm
                    | VoiceState::ConfirmingNeedsYouReply
            ) {
                ("需说「确认发送」".to_string(), -2)
            } else {
                ("已确认发送".to_string(), -1)
            }
        }
        "确认发送" | "填入" if sm.state == VoiceState::PreviewWeChatDraft => (sm.status_hint.clone(), -2),
        "填入" => ("正在填入".to_string(), -1),
        "确认发送" => ("已确认发送".to_string(), -1),
        "换机器人" | "切换机器人" => ("切换机器人".to_string(), -1),
        "重选" => ("返回选项".to_string(), -1),
        "继续说" => ("接着录入".to_string(), -1),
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

/// Reading every browser profile takes a moment, so the last index is used until the new one is there.
pub fn spawn_index_bookmarks(bg_tx: mpsc::Sender<BgEvent>) {
    std::thread::spawn(move || {
        let _ = bg_tx.send(BgEvent::BookmarksIndexed(BookmarkIndex::load()));
    });
}

pub fn spawn_plan(url: String, body: Value, api_key: String, epoch: u64, utterance: u64, bg_tx: mpsc::Sender<BgEvent>) {
    std::thread::spawn(move || {
        let result = llm_planner::ask(&url, &body, &api_key);
        let _ = bg_tx.send(BgEvent::Planned { epoch, utterance, result });
    });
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
