use crate::app_control::{AppReadingMode, FOCUS_CMD};
use crate::audio_pipeline::AudioPipeline;
use crate::cloud_api;
use crate::cmd_enrollment::{CmdEnrollSession, CommandEnrollmentProfile};
use crate::config::AppConfig;
use crate::daemon_bg::{
    dispatch_fallback_transcribe, handle_wetype_final, make_settings_snapshot,
    reload_switch_catalog, resolve_api_key_for_probe, spawn_async_send, spawn_fetch_needs_you, spawn_refresh_bots,
    spawn_send_needs_you_reply, BgEvent,
};
use crate::daemon_enroll::{make_cmd_enroll_status, EnrollmentSession};
use crate::dpapi;
use crate::enrollment::EnrollmentProfile;
use crate::ipc::{
    AppControlEvent,
    CloudModelsEvent, CloudTestEvent, DictationChannelEvent, EnrollStatusEvent, IpcBroadcaster,
    LiveCaptionEvent, OpenSettingsEvent, ReleaseWetypeEvent, ScrollOrcaChatEvent,
    SwitchOrcaBotInplaceEvent, UiCommand, PROTOCOL_VERSION,
};
use crate::llama::LlamaServerManager;
use crate::logger;
use crate::orca_cli::{BotEntry, OrcaCli};
use crate::sensevoice::LazySenseVoiceManager;
use crate::state_machine::{KwsDispatchAction, VoiceState, VoiceStateMachine};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub struct DaemonUiContext<'a> {
    pub cfg: &'a mut AppConfig,
    pub sm: &'a mut VoiceStateMachine,
    pub pipeline: &'a mut AudioPipeline,
    pub enroll_profile: &'a mut Option<EnrollmentProfile>,
    pub enroll_sess: &'a mut EnrollmentSession,
    pub cmd_enroll_profile: &'a mut CommandEnrollmentProfile,
    pub cmd_enroll_sess: &'a mut CmdEnrollSession,
    pub pending_samples: &'a mut Vec<f32>,
    pub pending_palette_listen: &'a mut Option<(Instant, BotEntry, u64, String)>,
    pub settings_visible: &'a mut bool,
    pub should_exit_daemon: &'a mut bool,
    pub audio_rx: &'a mpsc::Receiver<(Vec<f32>, usize, usize)>,
    pub sv_mgr: &'a Arc<Mutex<LazySenseVoiceManager>>,
    pub llama: &'a Arc<LlamaServerManager>,
    pub orca: &'a Arc<OrcaCli>,
    pub session_epoch: &'a Arc<AtomicU64>,
    pub bg_tx: &'a mpsc::Sender<BgEvent>,
    pub ipc: &'a IpcBroadcaster,
}

/// P1-1: Cleanly stop any active command or wake enrollment session and notify UI
/// whenever an external command (WakeHotkey / ManualClose / CheckNeedsYou / StartEnroll) interrupts Enrolling.
fn abort_active_enroll_sessions(ctx: &mut DaemonUiContext<'_>, hint: &str) {
    if ctx.cmd_enroll_sess.active {
        ctx.cmd_enroll_sess.stop();
        ctx.ipc.broadcast_json(&make_cmd_enroll_status(
            ctx.cmd_enroll_profile,
            ctx.cmd_enroll_sess,
            format!(
                "{}（当前已校准 {}/11）",
                hint,
                ctx.cmd_enroll_profile.enrolled_count()
            ),
            true,
        ));
    }
    if ctx.sm.state == VoiceState::Enrolling
        && (!ctx.enroll_sess.recordings.is_empty() || ctx.enroll_sess.in_speech)
    {
        ctx.enroll_sess.reset_all();
        ctx.ipc.broadcast_json(&EnrollStatusEvent {
            event: "enroll_status",
            active: false,
            step: 0,
            total: 3,
            hint: hint.to_string(),
            completed: false,
            ok: true,
            kws_hits: 0,
            threshold: 0.0,
            median_rms: 0.0,
        });
    }
}

pub fn handle_ui_command(cmd: UiCommand, ctx: &mut DaemonUiContext<'_>) {
    match cmd {
        UiCommand::Hello {
            protocol_version,
            client,
        } => {
            let compat = protocol_version == PROTOCOL_VERSION;
            logger::log_event(
                "ipc_hello",
                json!({ "client": client, "client_protocol": protocol_version, "compatible": compat }),
            );
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            ctx.ipc.broadcast_json(&make_settings_snapshot(
                ctx.cfg,
                ctx.enroll_profile.as_ref(),
                ctx.llama.is_running(),
            ));
            ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                ctx.cmd_enroll_profile,
                ctx.cmd_enroll_sess,
                format!(
                    "已校准 {}/11 个常用口令",
                    ctx.cmd_enroll_profile.enrolled_count()
                ),
                true,
            ));
        }
        UiCommand::OpenSettings { tab } => {
            ctx.ipc.broadcast_json(&OpenSettingsEvent {
                event: "open_settings",
                tab: if tab.is_empty() {
                    "enroll".to_string()
                } else {
                    tab
                },
            });
            ctx.ipc.broadcast_json(&make_settings_snapshot(
                ctx.cfg,
                ctx.enroll_profile.as_ref(),
                ctx.llama.is_running(),
            ));
        }
        UiCommand::GetSettings => {
            ctx.ipc.broadcast_json(&make_settings_snapshot(
                ctx.cfg,
                ctx.enroll_profile.as_ref(),
                ctx.llama.is_running(),
            ));
        }
        UiCommand::UpdateSettings {
            router_backend,
            cloud_wire_api,
            cloud_base_url,
            cloud_model,
            cloud_reasoning_effort,
            api_key,
            wake_hotkey,
            continuous_listen_sec,
        } => {
            ctx.cfg.router_backend = if router_backend == "cloud_api" {
                "cloud_api".to_string()
            } else {
                "local_qwen3_0.6b".to_string()
            };
            ctx.cfg.cloud_wire_api = if cloud_wire_api == "chat_completions" {
                "chat_completions".to_string()
            } else {
                "responses".to_string()
            };
            ctx.cfg.cloud_base_url = cloud_base_url.trim().to_string();
            ctx.cfg.cloud_model = cloud_model.trim().to_string();
            ctx.cfg.cloud_reasoning_effort = match cloud_reasoning_effort.trim() {
                "low" | "medium" | "high" => cloud_reasoning_effort.trim().to_string(),
                _ => "none".to_string(),
            };
            if let Some(ref hk) = wake_hotkey {
                ctx.cfg.wake_hotkey = match hk.trim() {
                    "alt_shift_space" | "f9" | "disabled" => hk.trim().to_string(),
                    _ => "ctrl_alt_space".to_string(),
                };
            }
            if let Some(sec) = continuous_listen_sec {
                ctx.cfg.continuous_listen_sec = crate::config::sanitize_continuous_listen_sec(sec);
            }
            if let Some(ref k) = api_key {
                if !k.trim().is_empty() {
                    if let Err(e) = dpapi::save_secret_to_file(&AppConfig::dpapi_key_path(), k) {
                        logger::log_event("dpapi_error", json!({ "error": e }));
                    }
                }
            }
            let _ = ctx.cfg.save();
            ctx.sm.apply_hot_config(ctx.cfg.clone());
            ctx.ipc.broadcast_json(&make_settings_snapshot(
                ctx.cfg,
                ctx.enroll_profile.as_ref(),
                ctx.llama.is_running(),
            ));
        }
        UiCommand::FetchCloudModels { base_url, api_key } => {
            let tx = ctx.bg_tx.clone();
            let key_opt = resolve_api_key_for_probe(api_key);
            std::thread::spawn(move || {
                let ev = match cloud_api::fetch_models(&base_url, key_opt.as_deref()) {
                    Ok(models) => CloudModelsEvent {
                        event: "cloud_models",
                        ok: true,
                        models,
                        error: String::new(),
                    },
                    Err(e) => CloudModelsEvent {
                        event: "cloud_models",
                        ok: false,
                        models: Vec::new(),
                        error: e,
                    },
                };
                let _ = tx.send(BgEvent::CloudModelsFetched(ev));
            });
        }
        UiCommand::TestCloudConnection {
            base_url,
            wire_api,
            model,
            reasoning_effort,
            api_key,
        } => {
            let tx = ctx.bg_tx.clone();
            let key_str = resolve_api_key_for_probe(api_key).unwrap_or_default();
            std::thread::spawn(move || {
                let res = cloud_api::test_connection(
                    &base_url,
                    &wire_api,
                    &model,
                    &reasoning_effort,
                    &key_str,
                );
                let _ = tx.send(BgEvent::CloudTestFinished(CloudTestEvent {
                    event: "cloud_test",
                    ok: res.ok,
                    latency_ms: res.latency_ms,
                    model: res.model,
                    message: res.message,
                }));
            });
        }
        UiCommand::StartEnroll => {
            *ctx.pending_palette_listen = None;
            if ctx.cmd_enroll_sess.active {
                ctx.cmd_enroll_sess.stop();
                ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                    ctx.cmd_enroll_profile,
                    ctx.cmd_enroll_sess,
                    format!(
                        "已切换至唤醒词校准（当前已校准 {}/11）",
                        ctx.cmd_enroll_profile.enrolled_count()
                    ),
                    true,
                ));
            }
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.enroll_sess.reset_all();
            ctx.pipeline.reset_for_state_change(true);
            ctx.sm.enter_enrolling(ep);
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            ctx.ipc.broadcast_json(&EnrollStatusEvent {
                event: "enroll_status",
                active: true,
                step: 1,
                total: 3,
                hint: format!(
                    "请用平时自然的语气，说出「{}」（第 1/3 遍）",
                    ctx.cfg.wake_word
                ),
                completed: false,
                ok: true,
                kws_hits: 0,
                threshold: 0.0,
                median_rms: 0.0,
            });
        }
        UiCommand::EnrollRetryStep => {
            if ctx.sm.state == VoiceState::Enrolling {
                ctx.enroll_sess.reset_current_pass();
                ctx.pipeline.vad.reset();
                let step = ctx.enroll_sess.recordings.len() + 1;
                ctx.ipc.broadcast_json(&EnrollStatusEvent {
                    event: "enroll_status",
                    active: true,
                    step,
                    total: 3,
                    hint: format!(
                        "已清空本遍，请自然说出「{}」（第 {}/3 遍）",
                        ctx.cfg.wake_word, step
                    ),
                    completed: false,
                    ok: true,
                    kws_hits: 0,
                    threshold: 0.0,
                    median_rms: 0.0,
                });
            }
        }
        UiCommand::EnrollClear => {
            EnrollmentProfile::clear(&AppConfig::enrollment_dir());
            *ctx.enroll_profile = None;
            ctx.enroll_sess.reset_all();
            logger::log_event("enrollment_cleared", json!({}));
            ctx.ipc.broadcast_json(&make_settings_snapshot(
                ctx.cfg,
                ctx.enroll_profile.as_ref(),
                ctx.llama.is_running(),
            ));
            ctx.ipc.broadcast_json(&EnrollStatusEvent {
                event: "enroll_status",
                active: false,
                step: 0,
                total: 3,
                hint: "已清除专属声音模板，当前使用通用唤醒".to_string(),
                completed: false,
                ok: true,
                kws_hits: 0,
                threshold: 0.0,
                median_rms: 0.0,
            });
        }
        UiCommand::EnrollCancel => {
            if ctx.sm.state == VoiceState::Enrolling {
                let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                ctx.enroll_sess.reset_all();
                ctx.cmd_enroll_sess.stop();
                ctx.pipeline.reset_for_state_change(true);
                ctx.sm.cancel_to_standby(ep, "enroll_cancelled");
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                ctx.ipc.broadcast_json(&EnrollStatusEvent {
                    event: "enroll_status",
                    active: false,
                    step: 0,
                    total: 3,
                    hint: "已退出声音校准".to_string(),
                    completed: false,
                    ok: true,
                    kws_hits: 0,
                    threshold: 0.0,
                    median_rms: 0.0,
                });
            }
        }
        UiCommand::GetCmdEnrollStatus => {
            ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                ctx.cmd_enroll_profile,
                ctx.cmd_enroll_sess,
                format!(
                    "已校准 {}/11 个常用口令",
                    ctx.cmd_enroll_profile.enrolled_count()
                ),
                true,
            ));
        }
        UiCommand::StartCmdEnroll { slug } => {
            ctx.enroll_sess.reset_all();
            if let Some(spec) = ctx.cmd_enroll_sess.start_single(&slug) {
                let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                ctx.pipeline.reset_for_state_change(true);
                ctx.pending_samples.clear();
                while ctx.audio_rx.try_recv().is_ok() {}
                ctx.sm.enter_enrolling(ep);
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                    ctx.cmd_enroll_profile,
                    ctx.cmd_enroll_sess,
                    format!("请自然说一遍「{}」（说完停顿即可保存）", spec.label),
                    true,
                ));
            }
        }
        UiCommand::StartCmdEnrollAll => {
            ctx.enroll_sess.reset_all();
            let first = ctx.cmd_enroll_sess.start_batch_all();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.pipeline.reset_for_state_change(true);
            ctx.pending_samples.clear();
            while ctx.audio_rx.try_recv().is_ok() {}
            ctx.sm.enter_enrolling(ep);
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                ctx.cmd_enroll_profile,
                ctx.cmd_enroll_sess,
                format!("一键连续录入已开始 · 请说「{}」（1/11）", first.label),
                true,
            ));
        }
        UiCommand::ClearCmdEnroll { slug } => {
            ctx.cmd_enroll_profile
                .clear_command(&AppConfig::cmd_enrollment_dir(), &slug);
            ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                ctx.cmd_enroll_profile,
                ctx.cmd_enroll_sess,
                format!(
                    "已清除该口令模板（当前 {}/11）",
                    ctx.cmd_enroll_profile.enrolled_count()
                ),
                true,
            ));
        }
        UiCommand::ClearAllCmdEnroll => {
            ctx.cmd_enroll_sess.stop();
            ctx.cmd_enroll_profile
                .clear_all(&AppConfig::cmd_enrollment_dir());
            if ctx.sm.state == VoiceState::Enrolling {
                let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                ctx.pipeline.reset_for_state_change(true);
                ctx.sm.cancel_to_standby(ep, "cmd_enroll_cleared");
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
            ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                ctx.cmd_enroll_profile,
                ctx.cmd_enroll_sess,
                "已清空全部常用口令模板（唤醒词校准未受影响）".to_string(),
                true,
            ));
        }
        UiCommand::CancelCmdEnroll => {
            if ctx.cmd_enroll_sess.active {
                ctx.cmd_enroll_sess.stop();
                if ctx.sm.state == VoiceState::Enrolling {
                    let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                    ctx.pipeline.reset_for_state_change(true);
                    ctx.sm.cancel_to_standby(ep, "cmd_enroll_cancelled");
                    ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                }
                ctx.ipc.broadcast_json(&make_cmd_enroll_status(
                    ctx.cmd_enroll_profile,
                    ctx.cmd_enroll_sess,
                    format!(
                        "已停止录入（当前已校准 {}/11）",
                        ctx.cmd_enroll_profile.enrolled_count()
                    ),
                    true,
                ));
            }
        }
        UiCommand::WakeHotkey => {
            *ctx.pending_palette_listen = None;
            abort_active_enroll_sessions(ctx, "已退出录入");
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.pipeline.reset_for_state_change(true);
            ctx.pending_samples.clear();
            while ctx.audio_rx.try_recv().is_ok() {}
            reload_switch_catalog(ctx.sm, ctx.pipeline);
            ctx.sm.wake_command_palette(ep, true, "hotkey_wake");
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            spawn_refresh_bots(Arc::clone(ctx.orca), ctx.bg_tx.clone());
        }
        UiCommand::WetypeProbeResult {
            epoch,
            status,
            reason,
        } => {
            if ctx.sm.on_wetype_probe_result(epoch, &status, &reason) {
                if status != "fallback_local_asr" {
                    ctx.pipeline.clear_fallback_buffer();
                }
                if status == "active" {
                    ctx.pipeline
                        .arm_listening_kws_mute(Instant::now(), Duration::from_millis(500));
                }
                ctx.ipc.broadcast_json(&DictationChannelEvent {
                    event: "dictation_channel",
                    epoch,
                    channel: ctx.sm.dictation_channel.clone(),
                    message: ctx.sm.dictation_channel_note.clone(),
                });
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::UpdateDraftText { text, epoch } => {
            let _ = ctx.sm.update_draft_text(&text, epoch);
        }
        UiCommand::WetypePartial { text, epoch } => {
            if ctx.sm.on_wetype_partial(&text, epoch) {
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::WetypeProgress { len, epoch } => {
            ctx.sm.on_wetype_progress(len, epoch, Instant::now());
        }
        UiCommand::WetypeFinal { text, epoch } => {
            ctx.pipeline.clear_fallback_buffer();
            handle_wetype_final(
                ctx.sm,
                ctx.pipeline,
                ctx.cfg,
                ctx.llama,
                ctx.orca,
                ctx.session_epoch,
                ctx.bg_tx,
                ctx.ipc,
                &text,
                epoch,
            );
        }
        UiCommand::ManualFinishListening { epoch } => {
            if matches!(
                ctx.sm.state,
                VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
            ) && epoch == ctx.sm.epoch
            {
                if ctx.sm.dictation_channel == "fallback_local_asr" {
                    dispatch_fallback_transcribe(
                        ctx.sm,
                        ctx.pipeline,
                        ctx.sv_mgr,
                        ctx.cfg,
                        ctx.llama,
                        ctx.orca,
                        ctx.session_epoch,
                        ctx.bg_tx,
                        ctx.ipc,
                        epoch,
                    );
                } else {
                    ctx.sm.request_wetype_release(Instant::now());
                    ctx.ipc.broadcast_json(&ReleaseWetypeEvent {
                        event: "release_wetype",
                        epoch,
                        reason: "manual_finish_btn".to_string(),
                    });
                }
            }
        }
        UiCommand::CheckNeedsYou => {
            *ctx.pending_palette_listen = None;
            abort_active_enroll_sessions(ctx, "已退出录入");
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.pipeline.reset_for_state_change(false);
            ctx.sm.enter_loading_needs_you(ep, "ui_check_needs_you");
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            spawn_fetch_needs_you(
                Arc::clone(ctx.orca),
                ctx.sm.bots.clone(),
                ep,
                Arc::clone(ctx.session_epoch),
                ctx.bg_tx.clone(),
            );
        }
        UiCommand::NeedsYouNext => {
            if ctx.sm.needs_you_next() {
                ctx.pipeline.reset_for_state_change(false);
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::NeedsYouPrev => {
            if ctx.sm.needs_you_prev() {
                ctx.pipeline.reset_for_state_change(false);
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::SelectNeedsYouOption { index } => {
            *ctx.pending_palette_listen = None;
            let next_ep = if index == 0 {
                ctx.pipeline.clear_fallback_buffer();
                ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1
            } else {
                ctx.sm.epoch
            };
            if ctx.sm.select_needs_you_option(index, next_ep) {
                if index == 0 {
                    ctx.pipeline
                        .arm_listening_kws_mute(Instant::now(), Duration::from_millis(500));
                } else {
                    ctx.pipeline
                        .arm_entry_guard_for_state(ctx.sm.state, Instant::now());
                }
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::StartNeedsYouCustom => {
            *ctx.pending_palette_listen = None;
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            if ctx.sm.start_needs_you_custom_reply(ep) {
                ctx.pipeline
                    .arm_listening_kws_mute(Instant::now(), Duration::from_millis(500));
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::ConfirmNeedsYouReply { text, epoch } => {
            if let Some((ep, item, body)) = ctx.sm.prepare_needs_you_send(&text, epoch) {
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                spawn_send_needs_you_reply(
                    Arc::clone(ctx.orca),
                    ep,
                    item,
                    body,
                    Arc::clone(ctx.session_epoch),
                    ctx.bg_tx.clone(),
                );
            } else {
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::NeedsYouBackToOptions => {
            if ctx.sm.needs_you_back_to_options() {
                ctx.pipeline.reset_for_state_change(false);
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::SettingsVisibility { visible } => {
            *ctx.settings_visible = visible;
            if visible {
                ctx.pipeline.kws_cmd.reset_stream();
            }
        }
        UiCommand::HotkeyStatus {
            mode,
            registered,
            error,
        } => {
            logger::log_event(
                "hotkey_status",
                json!({ "mode": mode, "registered": registered, "error": error }),
            );
        }
        UiCommand::ShutdownCore => {
            logger::log_event("core_shutdown", json!({ "reason": "ui_exit" }));
            ctx.llama.stop();
            *ctx.should_exit_daemon = true;
        }
        UiCommand::ConfirmSend { text, epoch } => {
            if let Some((ep, bot, body)) = ctx.sm.prepare_confirmed_send(&text, epoch) {
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                spawn_async_send(
                    Arc::clone(ctx.orca),
                    ep,
                    bot,
                    body,
                    Arc::clone(ctx.session_epoch),
                    ctx.bg_tx.clone(),
                );
            } else {
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::ChangeBot => {
            *ctx.pending_palette_listen = None;
            if ctx.sm.state == VoiceState::PreviewConfirm {
                ctx.pipeline.reset_for_state_change(false);
                ctx.sm.enter_choosing_bot("user_clicked_change_bot");
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::SelectBot { index } => {
            *ctx.pending_palette_listen = None;
            ctx.pipeline.clear_fallback_buffer();
            let is_palette_zero = ctx.sm.state == VoiceState::CommandPalette && index == 0;
            let next_ep =
                if is_palette_zero || (ctx.sm.pending_prompt.trim().is_empty() && index > 0) {
                    ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1
                } else {
                    ctx.sm.epoch
                };
            if ctx.sm.select_bot_by_index(index, next_ep) {
                if ctx.sm.state == VoiceState::Listening {
                    ctx.pipeline
                        .arm_listening_kws_mute(Instant::now(), Duration::from_millis(500));
                } else {
                    ctx.pipeline
                        .arm_entry_guard_for_state(ctx.sm.state, Instant::now());
                }
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                if is_palette_zero {
                    spawn_fetch_needs_you(
                        Arc::clone(ctx.orca),
                        ctx.sm.bots.clone(),
                        next_ep,
                        Arc::clone(ctx.session_epoch),
                        ctx.bg_tx.clone(),
                    );
                }
            }
        }
        UiCommand::EnterSwitchBotPicker => {
            if !matches!(
                ctx.sm.state,
                VoiceState::CommandPalette | VoiceState::ReadingOrcaChat
            ) {
                return;
            }
            *ctx.pending_palette_listen = None;
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.pipeline.arm_card_entry_guard(Instant::now());
            ctx.sm
                .enter_choosing_bot_to_open(ep, "ui_click_switch_bot_picker");
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
        }
        UiCommand::OpenBotWindow { index } => {
            // P1-3 + v6.1.2: Strictly idempotent state guard — allow CommandPalette & ChoosingBotToOpen ONLY!
            if !matches!(
                ctx.sm.state,
                VoiceState::CommandPalette | VoiceState::ChoosingBotToOpen
            ) {
                return;
            }
            *ctx.pending_palette_listen = None;
            ctx.pipeline.clear_fallback_buffer();
            if let Some(bot) = ctx.sm.bots.iter().find(|b| b.index == index).cloned() {
                let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                ctx.pipeline.reset_for_state_change(false);
                ctx.sm
                    .enter_opening_bot(ep, bot.clone(), "ui_click_open_bot");
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                ctx.ipc.broadcast_json(&SwitchOrcaBotInplaceEvent {
                    event: "switch_orca_bot_inplace",
                    epoch: ep,
                    bot_name: bot.name.clone(),
                    host_name: bot.server_on.unwrap_or_else(|| "local".to_string()),
                });
            }
        }
        UiCommand::OpenActiveBotWindow => {
            *ctx.pending_palette_listen = None;
            ctx.pipeline.clear_fallback_buffer();
            let target = match ctx.sm.state {
                VoiceState::PreviewConfirm => ctx.sm.selected_bot.clone(),
                VoiceState::Toast => ctx.sm.last_sent_bot.clone(),
                _ => None,
            };
            if let Some(bot) = target {
                let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                ctx.pipeline.reset_for_state_change(false);
                ctx.sm
                    .enter_opening_bot(ep, bot.clone(), "ui_click_open_active_bot");
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
                ctx.ipc.broadcast_json(&SwitchOrcaBotInplaceEvent {
                    event: "switch_orca_bot_inplace",
                    epoch: ep,
                    bot_name: bot.name.clone(),
                    host_name: bot.server_on.unwrap_or_else(|| "local".to_string()),
                });
            }
        }
        UiCommand::ScrollOrcaPage { direction } => {
            if !matches!(
                ctx.sm.state,
                VoiceState::ReadingOrcaChat | VoiceState::CommandPalette
            ) {
                return;
            }
            let dir = if direction.eq_ignore_ascii_case("up") {
                "up"
            } else if direction.eq_ignore_ascii_case("top") {
                "top"
            } else if direction.eq_ignore_ascii_case("bottom") {
                "bottom"
            } else {
                "down"
            };
            if ctx.sm.state == VoiceState::CommandPalette {
                let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                ctx.pipeline.arm_card_entry_guard(Instant::now());
                ctx.sm
                    .enter_reading_orca_chat(ep, None, "ui_click_scroll_from_palette");
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            } else {
                ctx.sm.last_activity_at = Instant::now();
            }
            ctx.ipc.broadcast_json(&ScrollOrcaChatEvent {
                event: "scroll_orca_chat",
                epoch: ctx.sm.epoch,
                direction: dir.to_string(),
            });
        }
        UiCommand::AppBarAction { action } => {
            let kw = match (ctx.sm.state, action.as_str()) {
                (VoiceState::ReadingApp(_), "up") => "往上滚",
                (VoiceState::ReadingApp(_), "down") => "往下滚",
                (VoiceState::ReadingApp(_), "bottom") => "滚到底部",
                (VoiceState::ReadingApp(AppReadingMode::Browser), "next") => "标签:next",
                (VoiceState::ReadingApp(AppReadingMode::Browser), "prev") => "标签:prev",
                (VoiceState::ReadingApp(AppReadingMode::WeChat), "focus") => FOCUS_CMD,
                _ => return,
            };
            // A button always belongs to its own bar, so the epoch and the state stay.
            if let (_, KwsDispatchAction::AppControl(request)) = ctx.sm.on_kws_command(kw, ctx.sm.epoch) {
                ctx.ipc.broadcast_json(&AppControlEvent::from(request));
            }
        }
        UiCommand::ReadingStartSpeak => {
            if ctx.sm.state != VoiceState::ReadingOrcaChat {
                return;
            }
            *ctx.pending_palette_listen = None;
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            if ctx.sm.start_speak_from_reading(ep, "ui_click_reading_speak") {
                if ctx.sm.state == VoiceState::Listening {
                    ctx.pipeline.reset_for_state_change(false);
                    ctx.pipeline
                        .arm_listening_kws_mute(Instant::now(), Duration::from_millis(500));
                } else {
                    ctx.pipeline.arm_card_entry_guard(Instant::now());
                }
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
        }
        UiCommand::OrcaActionResult {
            epoch,
            action,
            ok,
            status,
            bot_name,
            detail,
        } => {
            let (changed, receipt, is_warn) = ctx
                .sm
                .on_orca_action_result(epoch, &action, ok, &status, &bot_name, &detail);
            if changed {
                ctx.pipeline.arm_card_entry_guard(Instant::now());
                ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            }
            if !receipt.is_empty() {
                ctx.ipc.broadcast_json(&LiveCaptionEvent {
                    event: "live_caption",
                    text: String::new(),
                    is_final: true,
                    matched_action: receipt,
                    highlight_index: if is_warn { -2 } else { -1 },
                    speech_active: false,
                    rms_level: 0.0,
                });
            }
        }
        UiCommand::RetrySpeak => {
            *ctx.pending_palette_listen = None;
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.pipeline.reset_for_state_change(true);
            ctx.pending_samples.clear();
            while ctx.audio_rx.try_recv().is_ok() {}
            ctx.sm.retry_speak(ep, "user_clicked_retry");
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
        }
        UiCommand::ManualClose => {
            *ctx.pending_palette_listen = None;
            abort_active_enroll_sessions(ctx, "已退出录入");
            ctx.pipeline.clear_fallback_buffer();
            let ep = ctx.session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            ctx.pipeline.reset_for_state_change(true);
            ctx.pending_samples.clear();
            while ctx.audio_rx.try_recv().is_ok() {}
            ctx.sm.cancel_to_standby(ep, "manual_close_or_esc");
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
        }
        UiCommand::RefreshBots => {
            spawn_refresh_bots(Arc::clone(ctx.orca), ctx.bg_tx.clone());
        }
        UiCommand::Ping => {
            ctx.ipc.broadcast_json(&ctx.sm.snapshot());
            ctx.ipc.broadcast_json(&make_settings_snapshot(
                ctx.cfg,
                ctx.enroll_profile.as_ref(),
                ctx.llama.is_running(),
            ));
        }
    }
}
