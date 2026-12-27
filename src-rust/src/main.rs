mod audio;
mod audio_pipeline;
mod card_arbitration;
mod cloud_api;
mod cmd_enrollment;
mod command_parser;
mod config;
mod daemon_bg;
mod daemon_enroll;
mod daemon_ui_cmd;
mod dpapi;
mod e2e_harness;
mod enrollment;
mod ipc;
mod llama;
mod logger;
mod orca_cli;
mod orca_open;
mod ordinal_eval;
mod sensevoice;
mod sherpa_ffi;
mod state_machine;
mod state_machine_kws;
mod state_machine_needs_you;
mod state_machine_reading;
#[cfg(test)]
mod tests_unit;
#[cfg(test)]
mod tests_v612;

use audio::{MicCapture, FRAME_SAMPLES};
use audio_pipeline::{AudioAction, AudioPipeline, AudioPipelineContext};
use cmd_enrollment::{CmdEnrollSession, CommandEnrollmentProfile};
use config::AppConfig;
use daemon_bg::{
    describe_cmd_receipt, dispatch_fallback_transcribe, handle_wetype_final,
    resolve_bot_for_keyword, spawn_async_send, spawn_fetch_needs_you, spawn_refresh_bots,
    spawn_send_needs_you_reply, sync_session_epoch, BgEvent,
};
use daemon_enroll::{
    make_cmd_enroll_status, process_cmd_enrollment_frame, process_enrollment_frame,
    EnrollmentSession,
};
use daemon_ui_cmd::{handle_ui_command, DaemonUiContext};
use enrollment::EnrollmentProfile;
use ipc::{
    AudioLevelEvent, DictationChannelEvent, HideSettingsEvent, IpcBroadcaster, LiveCaptionEvent,
    ReleaseWetypeEvent, ScrollNeedsYouEvent, ScrollOrcaChatEvent, SwitchOrcaBotInplaceEvent,
    UiCommand, CORE_VERSION, PROTOCOL_VERSION,
};
use llama::LlamaServerManager;
use orca_cli::{BotEntry, OrcaCli};
use sensevoice::LazySenseVoiceManager;
use serde_json::json;
use sherpa_ffi::{KeywordSpotter, SherpaLib, SileroVad, StreamingAsr};
use state_machine::{KwsDispatchAction, ListeningFastAction, VoiceState, VoiceStateMachine};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

fn run_daemon(mut cfg: AppConfig, dry_run_override: bool) -> Result<(), String> {
    if dry_run_override {
        cfg.dry_run = true;
    }
    logger::init();
    let mut enroll_profile = EnrollmentProfile::load(&AppConfig::enrollment_dir());
    logger::log_event(
        "core_boot",
        json!({
            "version": CORE_VERSION,
            "protocol_version": PROTOCOL_VERSION,
            "wake_word": cfg.wake_word,
            "ipc_port": cfg.ipc_port,
            "llama_port": cfg.llama_port,
            "dry_run": cfg.dry_run,
            "router_backend": cfg.router_backend,
            "has_api_key": dpapi::has_saved_secret(&AppConfig::dpapi_key_path()),
            "enrolled": enroll_profile.is_some(),
            "sensevoice_model_exists": std::path::Path::new(&cfg.sensevoice_model).exists(),
        }),
    );

    let lib = Arc::new(SherpaLib::load(&cfg.libs_dir)?);
    let kws_wake = KeywordSpotter::new(
        Arc::clone(&lib),
        &cfg.kws_encoder,
        &cfg.kws_decoder,
        &cfg.kws_joiner,
        &cfg.kws_tokens,
        &cfg.kws_wake_keywords,
        cfg.kws_score,
        cfg.kws_threshold,
        1,
    )?;
    let kws_cmd = KeywordSpotter::new(
        Arc::clone(&lib),
        &cfg.kws_encoder,
        &cfg.kws_decoder,
        &cfg.kws_joiner,
        &cfg.kws_tokens,
        &cfg.kws_cmd_keywords,
        cfg.kws_score,
        cfg.kws_threshold,
        1,
    )?;
    let asr_live = match StreamingAsr::new(
        Arc::clone(&lib),
        &cfg.asr_encoder,
        &cfg.asr_decoder,
        &cfg.asr_joiner,
        &cfg.asr_tokens,
        2,
    ) {
        Ok(a) => {
            logger::log_event("asr_boot", json!({ "ok": true, "model": cfg.asr_encoder }));
            Some(a)
        }
        Err(e) => {
            logger::log_event("asr_boot", json!({ "ok": false, "error": e }));
            None
        }
    };
    let vad = SileroVad::new(
        Arc::clone(&lib),
        &cfg.silero_vad_model,
        cfg.vad_threshold,
        cfg.vad_min_silence_sec,
        cfg.vad_min_speech_sec,
        45.0,
    )?;

    let mut pipeline = AudioPipeline::new(&cfg, vad, kws_wake, kws_cmd, asr_live);
    let sv_mgr = Arc::new(Mutex::new(LazySenseVoiceManager::new(
        Arc::clone(&lib),
        cfg.sensevoice_model.clone(),
        cfg.sensevoice_tokens.clone(),
        cfg.sensevoice_idle_unload_sec,
    )));

    let orca = Arc::new(
        OrcaCli::new(cfg.dry_run, cfg.high_risk_bots.clone())
            .with_sender_name(cfg.resolved_sender_name()),
    );
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(
        cfg.clone(),
        Arc::clone(&llama),
        e2e_harness::default_eval_bots(&cfg),
    );

    let (cmd_tx, cmd_rx) = mpsc::channel::<UiCommand>();
    let (bg_tx, bg_rx) = mpsc::channel::<BgEvent>();
    let ipc = IpcBroadcaster::start(cfg.ipc_port, cmd_tx)?;
    let session_epoch = Arc::new(AtomicU64::new(0));

    spawn_refresh_bots(Arc::clone(&orca), bg_tx.clone());

    let (mic, audio_rx) = MicCapture::start()?;
    logger::log_event(
        "audio_boot",
        json!({
            "sherpa_version": lib.version(),
            "device": mic.device_name,
            "sample_rate": mic.sample_rate,
            "channels": mic.channels,
            "noise_floor_gate": cfg.noise_floor_gate,
            "agc_max_gain": cfg.agc_max_gain,
        }),
    );

    let mut pending_samples: Vec<f32> = Vec::with_capacity(FRAME_SAMPLES * 4);
    let mut last_tick = Instant::now();
    let mut last_level_push = Instant::now();
    let mut last_caption_log = Instant::now() - Duration::from_secs(1);
    let mut last_dropped_log = Instant::now();
    let mut last_logged_dropped = 0u64;
    let mut vad_speech_active = false;
    let mut enroll_sess = EnrollmentSession::new();
    let mut cmd_enroll_profile = CommandEnrollmentProfile::load(&AppConfig::cmd_enrollment_dir());
    let mut cmd_enroll_sess = CmdEnrollSession::new();
    let mut settings_visible = false;
    let mut should_exit_daemon = false;
    let mut pending_palette_listen: Option<(Instant, BotEntry, u64, String)> = None;

    loop {
        if should_exit_daemon {
            break;
        }

        // 1) Drain UI commands immediately (non-blocking)
        while let Ok(cmd) = cmd_rx.try_recv() {
            let mut ui_ctx = DaemonUiContext {
                cfg: &mut cfg,
                sm: &mut sm,
                pipeline: &mut pipeline,
                enroll_profile: &mut enroll_profile,
                enroll_sess: &mut enroll_sess,
                cmd_enroll_profile: &mut cmd_enroll_profile,
                cmd_enroll_sess: &mut cmd_enroll_sess,
                pending_samples: &mut pending_samples,
                pending_palette_listen: &mut pending_palette_listen,
                settings_visible: &mut settings_visible,
                should_exit_daemon: &mut should_exit_daemon,
                audio_rx: &audio_rx,
                sv_mgr: &sv_mgr,
                llama: &llama,
                orca: &orca,
                session_epoch: &session_epoch,
                bg_tx: &bg_tx,
                ipc: &ipc,
            };
            handle_ui_command(cmd, &mut ui_ctx);
            sync_session_epoch(&session_epoch, &sm);
        }

        // 2) Drain async background worker results
        while let Ok(ev) = bg_rx.try_recv() {
            match ev {
                BgEvent::BotsRefreshed(mut list) => {
                    for b in &mut list {
                        b.high_risk = cfg.is_high_risk(&b.name);
                    }
                    sm.bots = list;
                    if sm.state != VoiceState::Standby && sm.state != VoiceState::Enrolling {
                        ipc.broadcast_json(&sm.snapshot());
                    }
                }
                BgEvent::RouteFinished { epoch, result } => {
                    if sm.apply_async_route_result(epoch, result) {
                        sync_session_epoch(&session_epoch, &sm);
                        if matches!(
                            sm.state,
                            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
                        ) {
                            pipeline.clear_fallback_buffer();
                            pipeline.reset_for_state_change(false);
                            pipeline.arm_listening_kws_mute(
                                Instant::now(),
                                Duration::from_millis(500),
                            );
                        } else if sm.state == VoiceState::Standby {
                            pipeline.clear_fallback_buffer();
                            pipeline.reset_for_state_change(true);
                        } else {
                            pipeline.arm_card_entry_guard(Instant::now());
                        }
                        ipc.broadcast_json(&sm.snapshot());
                    }
                }
                BgEvent::SendFinished { epoch, result } => {
                    if sm.on_send_finished(epoch, result) {
                        if sm.state == VoiceState::Toast {
                            pipeline.arm_card_entry_guard(Instant::now());
                        }
                        ipc.broadcast_json(&sm.snapshot());
                    }
                }
                BgEvent::CloudModelsFetched(m) => ipc.broadcast_json(&m),
                BgEvent::CloudTestFinished(t) => ipc.broadcast_json(&t),
                BgEvent::NeedsYouFetched { epoch, result } => {
                    if sm.apply_needs_you_fetched(epoch, result) {
                        pipeline.arm_card_entry_guard(Instant::now());
                        ipc.broadcast_json(&sm.snapshot());
                    }
                }
                BgEvent::NeedsYouSendFinished { epoch, result } => {
                    if sm.on_needs_you_send_finished(epoch, result) {
                        pipeline.reset_for_state_change(false);
                        ipc.broadcast_json(&sm.snapshot());
                    }
                }
                BgEvent::FallbackAsrFinished { epoch, result } => match result {
                    Ok(text) => {
                        handle_wetype_final(
                            &mut sm,
                            &mut pipeline,
                            &cfg,
                            &llama,
                            &orca,
                            &session_epoch,
                            &bg_tx,
                            &ipc,
                            &text,
                            epoch,
                        );
                    }
                    Err(err) => {
                        if sm.on_fallback_asr_failed(epoch, &err) {
                            pipeline.reset_for_state_change(false);
                            ipc.broadcast_json(&DictationChannelEvent {
                                event: "dictation_channel",
                                epoch,
                                channel: sm.dictation_channel.clone(),
                                message: sm.dictation_channel_note.clone(),
                            });
                            ipc.broadcast_json(&sm.snapshot());
                        }
                    }
                },
            }
        }

        // 3) Process incoming WASAPI audio chunks via SINGLE production `AudioPipeline::process_audio_frame`
        match audio_rx.recv_timeout(Duration::from_millis(20)) {
            Ok((samples_16k, _, _)) => {
                pending_samples.extend_from_slice(&samples_16k);
                while pending_samples.len() >= FRAME_SAMPLES {
                    let frame: Vec<f32> = pending_samples.drain(0..FRAME_SAMPLES).collect();
                    let now = Instant::now();

                    if sm.state == VoiceState::Enrolling {
                        if cmd_enroll_sess.active {
                            process_cmd_enrollment_frame(
                                &frame,
                                &mut pipeline,
                                &mut sm,
                                &mut cmd_enroll_profile,
                                &mut cmd_enroll_sess,
                                &mut last_level_push,
                                &session_epoch,
                                &ipc,
                            );
                        } else {
                            process_enrollment_frame(
                                &frame,
                                &mut pipeline,
                                &mut cfg,
                                &mut sm,
                                &mut enroll_profile,
                                &mut enroll_sess,
                                &mut last_level_push,
                                &session_epoch,
                                &llama,
                                &ipc,
                            );
                        }
                        continue;
                    }

                    let high_risk_confirm = match sm.state {
                        VoiceState::PreviewConfirm => sm
                            .selected_bot
                            .as_ref()
                            .map(|b| cfg.is_high_risk(&b.name))
                            .unwrap_or(false),
                        VoiceState::ConfirmingNeedsYouReply => sm
                            .needs_you_items
                            .get(sm.needs_you_index)
                            .map(|it| cfg.is_high_risk(&it.bot_name))
                            .unwrap_or(false),
                        _ => false,
                    };
                    let ctx = AudioPipelineContext {
                        state: sm.state,
                        settings_visible,
                        fallback_asr_recording: sm.should_record_fallback(),
                        enroll_profile: enroll_profile.as_ref(),
                        cmd_enroll_profile: Some(&cmd_enroll_profile),
                        high_risk_confirm,
                        bots: &sm.bots,
                    };
                    let out = pipeline.process_audio_frame(&frame, now, &ctx);
                    vad_speech_active = out.vad_speech;

                    if sm.state != VoiceState::Standby
                        && last_level_push.elapsed() >= Duration::from_millis(55)
                    {
                        last_level_push = Instant::now();
                        ipc.broadcast_levels(&AudioLevelEvent {
                            event: "levels",
                            raw_rms: out.stats.raw_rms,
                            bars: out.stats.bars,
                            speech_active: out.vad_speech || out.stats.speech_energy,
                        });
                    }

                    if !matches!(out.action, AudioAction::CardCommand { .. }) {
                        if let Some(cap) = out.caption {
                            if cap.is_final
                                || last_caption_log.elapsed() >= Duration::from_millis(280)
                            {
                                last_caption_log = Instant::now();
                                logger::log_event(
                                    "asr_live_caption",
                                    json!({
                                        "state": sm.state.as_str(),
                                        "text": cap.text,
                                        "is_final": cap.is_final,
                                        "raw_rms": out.stats.raw_rms,
                                    }),
                                );
                            }
                            ipc.broadcast_json(&LiveCaptionEvent {
                                event: "live_caption",
                                text: cap.text,
                                is_final: cap.is_final,
                                matched_action: String::new(),
                                highlight_index: -1,
                                speech_active: true,
                                rms_level: cap.rms_level,
                            });
                        }
                    }

                    match out.action {
                        AudioAction::None => {}
                        AudioAction::WakeKws {
                            keyword,
                            raw_rms,
                            agc_gain,
                        } => {
                            pending_palette_listen = None;
                            logger::log_event(
                                "kws_hit",
                                json!({ "mode": "wake", "keyword": keyword, "raw_rms": raw_rms, "agc_gain": agc_gain }),
                            );
                            let ep = session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                            pipeline.arm_card_entry_guard(now);
                            sm.wake_command_palette(ep, false, &format!("kws_wake:{}", keyword));
                            ipc.broadcast_json(&sm.snapshot());
                            spawn_refresh_bots(Arc::clone(&orca), bg_tx.clone());
                            break;
                        }
                        AudioAction::WakeDtw {
                            hits,
                            avg_score,
                            max_score,
                            threshold,
                            raw_rms_peak,
                            dur_ms,
                        } => {
                            pending_palette_listen = None;
                            logger::log_event(
                                "enrollment_dtw_wake",
                                json!({
                                    "hits": hits,
                                    "avg_score": avg_score,
                                    "max_score": max_score,
                                    "threshold": threshold,
                                    "raw_rms_peak": raw_rms_peak,
                                    "dur_ms": dur_ms,
                                }),
                            );
                            let ep = session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
                            pipeline.arm_card_entry_guard(now);
                            sm.wake_command_palette(ep, false, "enrollment_dtw_wake");
                            ipc.broadcast_json(&sm.snapshot());
                            spawn_refresh_bots(Arc::clone(&orca), bg_tx.clone());
                            break;
                        }
                        AudioAction::SettingsVoiceHide { keyword } => {
                            settings_visible = false;
                            logger::log_event("settings_voice_hide", json!({ "keyword": keyword }));
                            ipc.broadcast_json(&HideSettingsEvent {
                                event: "hide_settings",
                                reason: "voice_close_or_hide".to_string(),
                            });
                            break;
                        }
                        AudioAction::ListeningFastCommand { keyword } => {
                            let will_bump = matches!(
                                keyword.as_str(),
                                "关闭窗口" | "取消发送" | "取消操作" | "切换机器人" | "查看待处理"
                            );
                            let candidate_ep = if will_bump {
                                session_epoch.load(Ordering::SeqCst) + 1
                            } else {
                                sm.epoch
                            };
                            let old_ep = sm.epoch;
                            match sm.on_kws_listening_command(&keyword, candidate_ep) {
                                ListeningFastAction::None => {}
                                ListeningFastAction::CancelStandby => {
                                    pipeline.clear_fallback_buffer();
                                    session_epoch.store(candidate_ep, Ordering::SeqCst);
                                    pipeline.reset_for_state_change(true);
                                    ipc.broadcast_json(&ReleaseWetypeEvent {
                                        event: "release_wetype",
                                        epoch: old_ep,
                                        reason: "kws_fast_cancel".to_string(),
                                    });
                                    ipc.broadcast_json(&sm.snapshot());
                                    break;
                                }
                                ListeningFastAction::CheckNeedsYou => {
                                    pipeline.clear_fallback_buffer();
                                    session_epoch.store(candidate_ep, Ordering::SeqCst);
                                    pipeline.reset_for_state_change(false);
                                    ipc.broadcast_json(&ReleaseWetypeEvent {
                                        event: "release_wetype",
                                        epoch: old_ep,
                                        reason: "kws_fast_needs_you".to_string(),
                                    });
                                    ipc.broadcast_json(&sm.snapshot());
                                    spawn_fetch_needs_you(
                                        Arc::clone(&orca),
                                        sm.bots.clone(),
                                        candidate_ep,
                                        Arc::clone(&session_epoch),
                                        bg_tx.clone(),
                                    );
                                    break;
                                }
                                ListeningFastAction::EnterChoosingBot => {
                                    pipeline.clear_fallback_buffer();
                                    session_epoch.store(candidate_ep, Ordering::SeqCst);
                                    pipeline.reset_for_state_change(false);
                                    ipc.broadcast_json(&ReleaseWetypeEvent {
                                        event: "release_wetype",
                                        epoch: old_ep,
                                        reason: "kws_fast_change_bot".to_string(),
                                    });
                                    ipc.broadcast_json(&sm.snapshot());
                                    break;
                                }
                                ListeningFastAction::LockedBotStartListening => {
                                    pipeline.clear_fallback_buffer();
                                    session_epoch.store(candidate_ep, Ordering::SeqCst);
                                    pipeline.reset_for_state_change(false);
                                    ipc.broadcast_json(&ReleaseWetypeEvent {
                                        event: "release_wetype",
                                        epoch: old_ep,
                                        reason: "kws_fast_select_bot".to_string(),
                                    });
                                    ipc.broadcast_json(&sm.snapshot());
                                    break;
                                }
                                ListeningFastAction::FastFinishWetype => {
                                    if sm.dictation_channel == "fallback_local_asr" {
                                        let ep = sm.epoch;
                                        dispatch_fallback_transcribe(
                                            &mut sm,
                                            &mut pipeline,
                                            &sv_mgr,
                                            &cfg,
                                            &llama,
                                            &orca,
                                            &session_epoch,
                                            &bg_tx,
                                            &ipc,
                                            ep,
                                        );
                                    } else {
                                        ipc.broadcast_json(&ReleaseWetypeEvent {
                                            event: "release_wetype",
                                            epoch: sm.epoch,
                                            reason: "kws_fast_finish".to_string(),
                                        });
                                    }
                                    break;
                                }
                            }
                        }
                        AudioAction::AmbiguousOrdinalHint { spoken_display } => {
                            ipc.broadcast_json(&LiveCaptionEvent {
                                event: "live_caption",
                                text: spoken_display,
                                is_final: true,
                                matched_action: "没听清编号，请说「第一个/一号」或机器人名".to_string(),
                                highlight_index: -2,
                                speech_active: true,
                                rms_level: out.stats.raw_rms * out.stats.agc_gain,
                            });
                        }
                        AudioAction::CardCommand {
                            keyword,
                            spoken_display,
                            source,
                        } => {
                            let is_open_cmd = command_parser::is_open_bot_command(&keyword);
                            let selects_palette_bot = sm.state == VoiceState::CommandPalette
                                && sm.pending_prompt.trim().is_empty()
                                && !is_open_cmd
                                && (command_parser::is_bot_name_command(&keyword)
                                    || matches!(
                                        keyword.as_str(),
                                        "第一" | "第一个" | "选一" | "第二" | "第二个" | "选二"
                                            | "第三" | "第三个" | "选三" | "第四" | "第四个" | "选四"
                                            | "第五" | "第五个" | "选五" | "第六" | "第六个" | "选六"
                                    ));
                            let enters_reading_scroll = sm.state == VoiceState::CommandPalette
                                && command_parser::is_scroll_command(&keyword);
                            let enters_switch_picker = matches!(
                                sm.state,
                                VoiceState::CommandPalette | VoiceState::ReadingOrcaChat
                            ) && matches!(keyword.as_str(), "切换机器人" | "换机器人");
                            let selects_switch_picker = sm.state == VoiceState::ChoosingBotToOpen;
                            let next_ep = if selects_palette_bot
                                || is_open_cmd
                                || enters_reading_scroll
                                || enters_switch_picker
                                || selects_switch_picker
                                || (sm.state == VoiceState::ReadingOrcaChat && keyword == "回复")
                                || matches!(keyword.as_str(), "查看待处理" | "第零个")
                                || (sm.state == VoiceState::CommandPalette && keyword == "其他")
                                || (sm.state == VoiceState::ReviewingNeedsYou && keyword == "其他")
                                || matches!(
                                    keyword.as_str(),
                                    "关闭" | "取消" | "退出" | "算了" | "关闭窗口" | "取消发送" | "取消操作" | "重说"
                                ) {
                                session_epoch.fetch_add(1, Ordering::SeqCst) + 1
                            } else {
                                sm.epoch
                            };

                            if selects_palette_bot {
                                if let Some(bot) = resolve_bot_for_keyword(&keyword, &sm.bots) {
                                    logger::log_event(
                                        "kws_cmd_hit",
                                        json!({ "state": "command_palette", "keyword": keyword, "source": source, "bot": bot.name, "epoch": sm.epoch }),
                                    );
                                    ipc.broadcast_json(&LiveCaptionEvent {
                                        event: "live_caption",
                                        text: spoken_display,
                                        is_final: true,
                                        matched_action: format!("✓ 已选中：{}", bot.name),
                                        highlight_index: bot.index as i32,
                                        speech_active: true,
                                        rms_level: out.stats.raw_rms * out.stats.agc_gain,
                                    });
                                    pipeline.reset_for_state_change(false);
                                    pending_palette_listen = Some((
                                        Instant::now() + Duration::from_millis(160),
                                        bot,
                                        next_ep,
                                        format!("palette_select:{}", keyword),
                                    ));
                                    break;
                                }
                            }

                            // v6.1 Hygiene P2: clear fallback buffer on voice "重说" (and any Listening entry)
                            if keyword == "重说" {
                                pipeline.clear_fallback_buffer();
                            }

                            let (changed, dispatch_act) = sm.on_kws_command(&keyword, next_ep);
                            sync_session_epoch(&session_epoch, &sm);
                            let (receipt, hl_idx) = describe_cmd_receipt(&keyword, &sm);
                            ipc.broadcast_json(&LiveCaptionEvent {
                                event: "live_caption",
                                text: spoken_display,
                                is_final: true,
                                matched_action: receipt,
                                highlight_index: hl_idx,
                                speech_active: true,
                                rms_level: out.stats.raw_rms * out.stats.agc_gain,
                            });
                            if changed {
                                if matches!(
                                    sm.state,
                                    VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
                                ) {
                                    pipeline.clear_fallback_buffer();
                                    pipeline.reset_for_state_change(false);
                                    pipeline.arm_listening_kws_mute(now, Duration::from_millis(500));
                                } else {
                                    pipeline.reset_for_state_change(false);
                                }
                                ipc.broadcast_json(&sm.snapshot());
                            }
                            match dispatch_act {
                                KwsDispatchAction::None => {}
                                KwsDispatchAction::FetchNeedsYou(ep) => {
                                    spawn_fetch_needs_you(
                                        Arc::clone(&orca),
                                        sm.bots.clone(),
                                        ep,
                                        Arc::clone(&session_epoch),
                                        bg_tx.clone(),
                                    );
                                }
                                KwsDispatchAction::OpenBotWindow(ep, bot) => {
                                    ipc.broadcast_json(&SwitchOrcaBotInplaceEvent {
                                        event: "switch_orca_bot_inplace",
                                        epoch: ep,
                                        bot_name: bot.name,
                                        host_name: bot.server_on.unwrap_or_else(|| "local".to_string()),
                                    });
                                }
                                KwsDispatchAction::ScrollOrcaChat(ep, dir) => {
                                    pipeline.reset_for_state_change(false);
                                    ipc.broadcast_json(&ScrollOrcaChatEvent {
                                        event: "scroll_orca_chat",
                                        epoch: ep,
                                        direction: dir.to_string(),
                                    });
                                }
                                KwsDispatchAction::ScrollNeedsYou(dir) => {
                                    pipeline.reset_for_state_change(false);
                                    ipc.broadcast_json(&ScrollNeedsYouEvent {
                                        event: "scroll_needs_you",
                                        direction: dir.to_string(),
                                    });
                                }
                                KwsDispatchAction::SendBot(ep, bot, body) => {
                                    spawn_async_send(
                                        Arc::clone(&orca),
                                        ep,
                                        bot,
                                        body,
                                        Arc::clone(&session_epoch),
                                        bg_tx.clone(),
                                    );
                                }
                                KwsDispatchAction::SendNeedsYou(ep, item, body) => {
                                    spawn_send_needs_you_reply(
                                        Arc::clone(&orca),
                                        ep,
                                        item,
                                        body,
                                        Arc::clone(&session_epoch),
                                        bg_tx.clone(),
                                    );
                                }
                            }
                            break;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        // 3.5) Deferred 160ms CommandPalette -> Listening transition
        if let Some((due_at, _, _, _)) = pending_palette_listen {
            if Instant::now() >= due_at {
                if let Some((_, bot, ep, reason)) = pending_palette_listen.take() {
                    if sm.state == VoiceState::CommandPalette {
                        pipeline.clear_fallback_buffer();
                        pipeline.reset_for_state_change(false);
                        pipeline.arm_listening_kws_mute(Instant::now(), Duration::from_millis(500));
                        vad_speech_active = false;
                        sm.wake_with_preselected_bot(ep, bot, &reason);
                        ipc.broadcast_json(&sm.snapshot());
                    }
                }
            }
        }

        // 4) 50ms periodic watchdog tick
        if last_tick.elapsed() >= Duration::from_millis(50) {
            last_tick = Instant::now();
            let (changed, release_reason) = sm.tick(vad_speech_active);
            sync_session_epoch(&session_epoch, &sm);
            if let Some(reason) = release_reason {
                let is_fallback = sm.dictation_channel == "fallback_local_asr";
                logger::log_event(
                    "wetype_release",
                    json!({ "epoch": sm.epoch, "reason": reason, "fallback_asr": is_fallback }),
                );
                if is_fallback && matches!(reason.as_str(), "post_speech_silence" | "watchdog_45s")
                {
                    let ep = sm.epoch;
                    dispatch_fallback_transcribe(
                        &mut sm,
                        &mut pipeline,
                        &sv_mgr,
                        &cfg,
                        &llama,
                        &orca,
                        &session_epoch,
                        &bg_tx,
                        &ipc,
                        ep,
                    );
                } else {
                    ipc.broadcast_json(&ReleaseWetypeEvent {
                        event: "release_wetype",
                        epoch: sm.epoch,
                        reason,
                    });
                }
            }
            if changed {
                if sm.state == VoiceState::Standby {
                    pending_palette_listen = None;
                    pipeline.clear_fallback_buffer();
                    pipeline.reset_for_state_change(true);
                    vad_speech_active = false;
                    // P1-1: Never leave cmd_enroll_sess or wake enroll_sess orphaned when watchdog exits Enrolling!
                    if cmd_enroll_sess.active {
                        cmd_enroll_sess.stop();
                        ipc.broadcast_json(&make_cmd_enroll_status(
                            &cmd_enroll_profile,
                            &cmd_enroll_sess,
                            format!(
                                "录入已超时自动停止（当前已校准 {}/12）",
                                cmd_enroll_profile.enrolled_count()
                            ),
                            true,
                        ));
                    }
                    if !enroll_sess.recordings.is_empty() || enroll_sess.in_speech {
                        enroll_sess.reset_all();
                        ipc.broadcast_json(&ipc::EnrollStatusEvent {
                            event: "enroll_status",
                            active: false,
                            step: 0,
                            total: 3,
                            hint: "声音校准超时已自动退出".to_string(),
                            completed: false,
                            ok: true,
                            kws_hits: 0,
                            threshold: 0.0,
                            median_rms: 0.0,
                        });
                    }
                }
                ipc.broadcast_json(&sm.snapshot());
            }

            if sm.state == VoiceState::Standby {
                if let Ok(mut mgr) = sv_mgr.try_lock() {
                    let _ = mgr.maybe_unload_if_idle(true);
                }
            }

            if last_dropped_log.elapsed() >= Duration::from_secs(30) {
                last_dropped_log = Instant::now();
                let dropped = ipc.dropped_levels_count();
                if dropped > last_logged_dropped {
                    logger::log_event(
                        "ipc_dropped_levels",
                        json!({ "delta": dropped - last_logged_dropped, "total": dropped }),
                    );
                    last_logged_dropped = dropped;
                }
            }
        }
    }

    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cfg = AppConfig::load_or_create();
    logger::init();

    let mut dry_run = cfg.dry_run;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            "--e2e-gate1-audio" => {
                if let Err(e) = e2e_harness::run_gate1_audio(&cfg) {
                    eprintln!("GATE 1 FAILED: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            "--e2e-gate1-mic-silence" => {
                let secs: u64 = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(30);
                if let Err(e) = e2e_harness::run_gate1_mic_silence(&cfg, secs) {
                    eprintln!("GATE 1 MIC SILENCE FAILED: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            "--e2e-ordinal-matrix" => {
                if let Err(e) = e2e_harness::run_ordinal_matrix_only(&cfg) {
                    eprintln!("ORDINAL MATRIX FAILED: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            "--e2e-gate3-chaos" => {
                if let Err(e) = e2e_harness::run_gate3_chaos(&cfg) {
                    eprintln!("GATE 3 FAILED: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            "--e2e-v61-open-live" => {
                if let Err(e) = e2e_harness::run_v61_open_live(&cfg) {
                    eprintln!("V6.1 OPEN LIVE FAILED: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            _ => i += 1,
        }
    }

    if let Err(e) = run_daemon(cfg, dry_run) {
        logger::log_event("fatal", json!({ "error": e }));
        eprintln!("FATAL: {}", e);
        std::process::exit(1);
    }
}
