//! `--e2e-gate3-chaos` and `--e2e-v61-open-live`: recovery, races and the real Orca command line.
use super::default_eval_bots;
use crate::config::AppConfig;
use crate::ipc::{AudioLevelEvent, DictationChannelEvent, IpcBroadcaster, ReleaseWetypeEvent, UiCommand};
use crate::llama::LlamaServerManager;
use crate::plugins::orca::cli::{BotEntry, DispatchResult, NeedsYouFetchResult, NeedsYouItem, OrcaCli};
use crate::session::{ListeningFastAction, SessionEffect, VoiceState, VoiceStateMachine};
use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Gate 3 Chaos & Watchdog Suite (CE-3, CE-4, CE-6, CE-8).
pub fn run_gate3_chaos(cfg: &AppConfig) -> Result<(), String> {
    println!("=== GATE 3: Chaos & Watchdog Recovery (CE-3, CE-4, CE-6, CE-8) ===");
    let bots = default_eval_bots(cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));

    // Chaos 1 (CE-3): wetype_release_requested=true with NO WetypeFinal for 4s -> 3.0s watchdog auto-recovers
    {
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.wake_with_preselected_bot(1, bots[0].clone(), "ce3");
        let t0 = Instant::now();
        sm.request_wetype_release(t0);
        let (changed_early, _) = sm.tick_at(t0 + Duration::from_secs(2), false);
        if changed_early || sm.state != VoiceState::Listening {
            return Err("CE-3 FAIL: prematurely exited before 3.0s".to_string());
        }
        let (changed_3s, reason) = sm.tick_at(t0 + Duration::from_millis(3200), false);
        if !changed_3s || sm.state == VoiceState::Listening {
            return Err(format!(
                "CE-3 FAIL: deadlocked in {:?} after 3.2s",
                sm.state
            ));
        }
        // Also verify stale WetypeFinal is strictly rejected once out of Listening!
        let stale = sm.on_wetype_final("延迟到达的旧文本", 1);
        if stale != crate::session::WetypeFinalOutcome::None {
            return Err("CE-3 FAIL: stale WetypeFinal was not guarded!".to_string());
        }
        println!("  [CE-3 PASS] 3.0s wetype_release_requested recovery -> {:?} ({:?})", sm.state, reason);
    }

    // Chaos 2 (CE-4): Manual edit sync + voice send uses edited text + failed send allows immediate retry
    {
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.pending_prompt = "旧草稿".to_string();
        sm.enter_preview_confirm(bots[0].clone());
        assert!(sm.update_draft_text("修改后的新正文", sm.epoch));
        // v6.2.0: Bare 2-char "发送" MUST be rejected for ALL bots; full "确认发送" dispatches!
        let (_, bare_act) = sm.on_command("发送", sm.epoch + 1);
        if !matches!(bare_act, SessionEffect::None) {
            return Err("CE-4 FAIL: bare 2-char 发送 must be blocked in v6.2.0!".to_string());
        }
        let (changed, act) = sm.on_command("确认发送", sm.epoch + 1);
        if !changed {
            return Err("CE-4 FAIL: voice 确认发送 did not trigger".to_string());
        }
        match act {
            SessionEffect::SendBot(ep, _bot, body) => {
                if body != "修改后的新正文" {
                    return Err(format!("CE-4 FAIL: sent '{}' instead of '修改后的新正文'", body));
                }
                // Simulate send failure -> must return to PreviewConfirm and allow IMMEDIATE retry!
                sm.on_send_finished(
                    ep,
                    DispatchResult {
                        ok: false,
                        dry_run: true,
                        command_preview: String::new(),
                        message: "模拟网络抖动失败".to_string(),
                    },
                );
                if sm.state != VoiceState::PreviewConfirm {
                    return Err(format!("CE-4 FAIL: expected PreviewConfirm on failure, got {:?}", sm.state));
                }
                let retry = sm.prepare_confirmed_send("修改后的新正文", sm.epoch);
                if retry.is_none() {
                    return Err("CE-4 FAIL: failed send blocked immediate retry!".to_string());
                }
                // Now succeed -> dedup lock activates!
                sm.on_send_finished(
                    sm.epoch,
                    DispatchResult {
                        ok: true,
                        dry_run: true,
                        command_preview: String::new(),
                        message: "已发送".to_string(),
                    },
                );
                sm.enter_preview_confirm(bots[0].clone());
                let dup = sm.prepare_confirmed_send("修改后的新正文", sm.epoch);
                if dup.is_some() {
                    return Err("CE-4 FAIL: succeeded send did NOT activate 10s dedup lock!".to_string());
                }
            }
            _ => return Err("CE-4 FAIL: expected SendBot action".to_string()),
        }
        println!("  [CE-4 PASS] Edited draft sent accurately; failed send allows immediate retry; succeeded send locks dedup");
    }

    // Chaos 3 (CE-6): Real hanging child process killed within 5s + partial Needs-You offline host reporting
    {
        let t0 = Instant::now();
        let hang_res = OrcaCli::run_command_with_timeout(
            &PathBuf::from("powershell.exe"),
            &[
                "-NoProfile".to_string(),
                "-Command".to_string(),
                "Start-Sleep -Seconds 20".to_string(),
            ],
            Duration::from_secs(2),
            false,
        );
        let elapsed = t0.elapsed();
        if hang_res.is_ok() || elapsed >= Duration::from_secs(4) {
            return Err(format!(
                "CE-6 FAIL: timeout kill failed (res={:?}, elapsed={:?})",
                hang_res, elapsed
            ));
        }

        // Verify partial online + offline host degradation in state machine
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.enter_loading_needs_you(10, "ce6");
        let local_item = NeedsYouItem {
            environment: "local".to_string(),
            host_label: "本机".to_string(),
            bot_name: "主助理".to_string(),
            high_risk: false,
            number: 99,
            event_id: "ev_99".to_string(),
            title: "本机在线待办".to_string(),
            context: "测试内容".to_string(),
            prompt: "是否继续？".to_string(),
            multi: false,
            options: vec![],
            decisions: vec![],
        };
        sm.apply_needs_you_fetched(
            10,
            Ok(NeedsYouFetchResult {
                items: vec![local_item],
                failed_hosts: vec!["Workstation-B".to_string()],
                ..Default::default()
            }),
        );
        if sm.state != VoiceState::ReviewingNeedsYou
            || sm.needs_you_items.len() != 1
            || sm.failed_hosts != vec!["Workstation-B".to_string()]
        {
            return Err("CE-6 FAIL: partial Needs-You failed_hosts degradation incorrect".to_string());
        }
        println!(
            "  [CE-6 PASS] Hanging 20s child killed in {}ms; partial offline host reported honestly",
            elapsed.as_millis()
        );
    }

    // Chaos 4 (CE-8 + P1-1): Priority-bounded IPC under levels flood:
    // Flood 100 levels frames, then send critical control events (`state`, `release_wetype`, `dictation_channel`),
    // and assert 100% control events arrive intact (0 drops) while audio thread never blocks!
    {
        let (tx, _rx) = mpsc::channel::<UiCommand>();
        let test_port = 18799u16;
        let ipc = IpcBroadcaster::start(test_port, tx)?;
        let client_stream = TcpStream::connect(("127.0.0.1", test_port))
            .map_err(|e| format!("CE-8 connect failed: {}", e))?;
        let _ = client_stream.set_read_timeout(Some(Duration::from_millis(800)));
        std::thread::sleep(Duration::from_millis(60));

        let t0 = Instant::now();
        for _ in 0..100 {
            ipc.broadcast_levels(&AudioLevelEvent {
                event: "levels",
                raw_rms: 0.01,
                bars: [0.3; 7],
                speech_active: false,
            });
        }
        // Immediately enqueue critical control events while levels queue is saturated
        let sm_snap = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone()).snapshot();
        ipc.broadcast_json(&sm_snap);
        ipc.broadcast_json(&ReleaseWetypeEvent {
            event: "release_wetype",
            epoch: 99,
            reason: "ce8_priority_check".to_string(),
        });
        ipc.broadcast_json(&DictationChannelEvent {
            event: "dictation_channel",
            epoch: 99,
            channel: "fallback_local_asr".to_string(),
            message: "priority_ok".to_string(),
        });
        let elapsed = t0.elapsed();
        if elapsed > Duration::from_millis(200) {
            return Err(format!("CE-8 FAIL: broadcast blocked for {:?}", elapsed));
        }

        let mut reader = BufReader::new(client_stream);
        let mut saw_state = false;
        let mut saw_release = false;
        let mut saw_channel = false;
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            if line.contains("\"event\":\"state\"") {
                saw_state = true;
            } else if line.contains("\"event\":\"release_wetype\"")
                && line.contains("ce8_priority_check")
            {
                saw_release = true;
            } else if line.contains("\"event\":\"dictation_channel\"")
                && line.contains("priority_ok")
            {
                saw_channel = true;
            }
            line.clear();
            if saw_state && saw_release && saw_channel {
                break;
            }
        }
        let dropped = ipc.dropped_levels_count();
        if !saw_state || !saw_release || !saw_channel {
            return Err(format!(
                "P1-1 FAIL: control event dropped under levels flood (state={}, release={}, channel={})",
                saw_state, saw_release, saw_channel
            ));
        }
        println!(
            "  [CE-8 + P1-1 PASS] 100 levels + 3 control events in {}ms (non-blocking), dropped_levels={}, control_delivered=3/3",
            elapsed.as_millis(),
            dropped
        );
    }

    // Chaos 5 (P0-1 + P0-2 + P2-3): Fallback fast-finish, error channel, 15s fallback watchdog, Sending 12s draft preservation
    {
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.wake_with_preselected_bot(21, bots[0].clone(), "p02_fast_finish");
        assert!(sm.on_wetype_probe_result(21, "fallback_local_asr", "sim"));
        sm.speech_started_in_listening = true;
        // v6.2.0: Mid-speech "说完了" / "查看待处理" MUST NEVER interrupt Listening!
        let act = sm.on_listening_command("说完了", 21);
        if act != ListeningFastAction::None {
            return Err(format!("v6.2.0 FAIL: mid-speech 说完了 returned {:?}", act));
        }
        let act_ny = sm.on_listening_command("查看待处理", 22);
        if act_ny != ListeningFastAction::None {
            return Err(format!("v6.2.0 FAIL: mid-speech 查看待处理 returned {:?}", act_ny));
        }
        // Fallback ASR failure must report failed channel honestly and exit Listening cleanly
        assert!(sm.on_fallback_asr_failed(21, "mock_onnx_fail"));
        if sm.dictation_channel != "failed" || sm.state != VoiceState::ChoosingBot {
            return Err("P0-1 FAIL: fallback error did not set failed channel or exit Listening".to_string());
        }
        // Sending 12s watchdog preserves draft back to PreviewConfirm
        sm.pending_prompt = "重要草稿不可丢".to_string();
        sm.enter_preview_confirm(bots[0].clone());
        assert!(sm.prepare_confirmed_send("重要草稿不可丢", sm.epoch).is_some());
        let entered = sm.state_entered_at;
        let (chg, _) = sm.tick_at(entered + Duration::from_secs(13), false);
        if !chg || sm.state != VoiceState::PreviewConfirm || sm.pending_prompt != "重要草稿不可丢" {
            return Err("P2-3 FAIL: Sending 12s watchdog lost draft or failed to return to PreviewConfirm".to_string());
        }
        println!("  [P0-1/P0-2/P2-3 PASS] fallback fast-finish, failed channel error reporting, and Sending 12s draft preservation verified");
    }

    // Chaos 6 (CE-V61-1 + CE-V61-2 + CE-V61-3): Locked-bot invariant, OpenBotWindow parser, 7s watchdog & error JSON
    {
        let sample_long_body = "我现在遇到一个问题，就是现在小卡同学已经可以正常发送，以及可以看需要我做什么了。但是下一个问题面临着就是我现在为什么会用语音？肯定是因为我不方便用手，但我想在欧卡上打对应的一个列表，它不能帮我自动打开，可以帮我完善这个功能吗？例如，我要打开开发助手的主聊天窗口，询问他的进度，看他的回复";
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.wake_with_preselected_bot(30, bots[0].clone(), "ce_v61_1");
        let t0 = Instant::now();
        let out = sm.on_wetype_final(sample_long_body, 30);
        let dt = t0.elapsed();
        if out != crate::session::WetypeFinalOutcome::None
            || sm.state != VoiceState::PreviewConfirm
            || sm.selected_bot.as_ref().map(|b| b.name.as_str()) != Some("主助理")
            || sm.pending_prompt != sample_long_body
            || dt >= Duration::from_millis(50)
        {
            return Err(format!("CE-V61-1 FAIL: state={:?}, bot={:?}, dt={:?}", sm.state, sm.selected_bot, dt));
        }

        // CE-V61-2: OpenBotWindow state machine dispatch & OpeningBot 7s watchdog recovery
        sm.wake_command_palette(31, false, "ce_v61_2");
        let (chg, act) = sm.on_command("打开:开发助手", 32);
        if !chg || sm.state != VoiceState::OpeningBot {
            return Err("CE-V61-2 FAIL: 打开:开发助手 did not enter OpeningBot".to_string());
        }
        match act {
            SessionEffect::OpenBotWindow(ep, b) if ep == 32 && b.name == "开发助手" => {}
            other => return Err(format!("CE-V61-2 FAIL: unexpected action {:?}", other)),
        }
        let entered = sm.state_entered_at;
        let (wd_chg, _) = sm.tick_at(entered + Duration::from_secs(8), false);
        if !wd_chg || sm.state != VoiceState::Toast || sm.toast_ok {
            return Err("CE-V61-3 FAIL: OpeningBot 7s watchdog did not fail-closed to Toast".to_string());
        }
        // Error JSON strict rejection
        if crate::plugins::orca::open::parse_open_bot_json(r#"{"ok":false,"error":{"message":"Bot not found"}}"#).is_ok() {
            return Err("CE-V61-3 FAIL: parse_open_bot_json accepted ok=false".to_string());
        }
        println!("  [CE-V61-1/2/3 PASS] Locked bot 0-LLM (<50ms), OpenBotWindow dispatch, 7s watchdog & strict JSON check verified");
    }

    println!("=== GATE 3 PASS ===");
    Ok(())
}

/// CE-V61-3 Live Real Orca CLI Open-Bot E2E (dynamically selects first local bot + first remote bot from `orca bot list`).
pub fn run_v61_open_live(cfg: &AppConfig) -> Result<(), String> {
    println!("=== CE-V61-3 LIVE: Real Orca CLI Open-Bot (Local + Remote + Reuse + Error) ===");
    let cli = OrcaCli::new(false, cfg.high_risk_bots.clone())
        .with_sender_name(cfg.resolved_sender_name());
    let bots = cli.list_bots()?;
    let local_bot = bots
        .iter()
        .find(|b| b.server_on.is_none())
        .cloned()
        .ok_or_else(|| "Missing local bot in `orca bot list`".to_string())?;
    let remote_bot = bots
        .iter()
        .find(|b| b.server_on.is_some())
        .cloned()
        .ok_or_else(|| "Missing remote paired bot in `orca bot list`".to_string())?;

    let r1 = cli.open_bot_window(&local_bot);
    println!(
        "  [Local Open] ok={} status={} host={} elapsed={}ms key={:?} msg={}",
        r1.ok, r1.status, r1.host_selector, r1.elapsed_ms, r1.window_key, r1.message
    );
    if !r1.ok {
        return Err(format!("CE-V61-3 FAIL local open: {}", r1.message));
    }

    let r2 = cli.open_bot_window(&remote_bot);
    println!(
        "  [Remote Open] ok={} status={} host={} elapsed={}ms key={:?} msg={}",
        r2.ok, r2.status, r2.host_selector, r2.elapsed_ms, r2.window_key, r2.message
    );
    if !r2.ok {
        return Err(format!("CE-V61-3 FAIL remote open: {}", r2.message));
    }

    // Second open of remote bot MUST reuse existing window via `focused_existing` (<1s, zero duplicate)!
    let r2_again = cli.open_bot_window(&remote_bot);
    println!(
        "  [Remote Reuse] ok={} status={} elapsed={}ms key={:?}",
        r2_again.ok, r2_again.status, r2_again.elapsed_ms, r2_again.window_key
    );
    if !r2_again.ok || r2_again.status != "focused_existing" {
        return Err(format!(
            "CE-V61-3 FAIL expected focused_existing on repeat open, got ok={} status={}",
            r2_again.ok, r2_again.status
        ));
    }

    // Bogus host MUST honestly fail (never fake green)
    let bad_bot = BotEntry {
        index: 99,
        id: "nonexistent".to_string(),
        name: "不存在的机器人".to_string(),
        specialty: String::new(),
        server_on: Some("OFFLINE-GHOST-HOST".to_string()),
        location_label: "OFFLINE-GHOST-HOST".to_string(),
        high_risk: false,
    };
    let r_bad = cli.open_bot_window(&bad_bot);
    println!(
        "  [Negative Error] ok={} status={} msg={}",
        r_bad.ok, r_bad.status, r_bad.message
    );
    if r_bad.ok || r_bad.status != "failed" {
        return Err("CE-V61-3 FAIL ghost host did not return Failed".to_string());
    }

    println!("=== CE-V61-3 LIVE PASS ===");
    Ok(())
}
