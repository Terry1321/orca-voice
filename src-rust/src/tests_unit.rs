use crate::audio::SmoothHoldAgc;
use crate::audio::FRAME_SAMPLES;
use crate::audio_pipeline::{arbitrate_card_final_command, CardArbitrationOutcome};
use crate::command_parser::{
    is_command_allowed_in_state, parse_spoken_card_command, parse_spoken_card_command_with_bots,
};
use crate::config::AppConfig;
use crate::e2e_harness::default_eval_bots;
use crate::ipc::{AudioLevelEvent, IpcBroadcaster, ReleaseWetypeEvent, UiCommand};
use crate::llama::LlamaServerManager;
use crate::orca_cli::{DispatchResult, OrcaCli};
use crate::state_machine::{
    KwsDispatchAction, ListeningFastAction, VoiceState, VoiceStateMachine, WetypeFinalOutcome,
};
use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

fn deterministic_room_noise(len: usize, target_rms: f32, seed: u64) -> Vec<f32> {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let u = ((x >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
        out.push(((u * 2.0 - 1.0) as f32) * target_rms * 1.732);
    }
    out
}

#[test]
fn ce1_agc_respects_config_12x_and_vad_6x() {
    let cfg = AppConfig::default();
    let mut agc = SmoothHoldAgc::new(&cfg);
    let noise = deterministic_room_noise(FRAME_SAMPLES, 0.0005, 42);
    let mut max_g = 1.0f32;
    let mut max_v = 1.0f32;
    for _ in 0..60 {
        let (_, _, st) = agc.process_frame(&noise);
        max_g = max_g.max(st.agc_gain);
        max_v = max_v.max(st.vad_gain);
    }
    assert!(max_g <= 12.01, "agc_gain {} exceeded 12x", max_g);
    assert!(max_v <= 6.01, "vad_gain {} exceeded 6x", max_v);
}

#[test]
fn ce2_queren_never_sends_and_state_whitelist_blocks_invalid() {
    assert_eq!(parse_spoken_card_command("确认", "preview_confirm"), None);
    assert_eq!(parse_spoken_card_command("确认一下", "preview_confirm"), None);
    // v6.2.0: Bare 2-char "发送" is rejected for ALL bots; full 4-char "确认发送" is required!
    assert_eq!(parse_spoken_card_command("发送", "preview_confirm"), None);
    assert_eq!(
        parse_spoken_card_command("确认发送", "preview_confirm").as_deref(),
        Some("确认发送")
    );
    assert!(!is_command_allowed_in_state("说完了", "preview_confirm"));
    assert!(!is_command_allowed_in_state("说完了", "reviewing_needs_you"));
    assert!(!is_command_allowed_in_state("说完了", "listening"));
    assert!(!is_command_allowed_in_state("发送", "preview_confirm"));
    assert!(is_command_allowed_in_state("确认发送", "preview_confirm"));
}

#[test]
fn ce3_wetype_release_requested_recovers_in_3s() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.wake_with_preselected_bot(1, bots[0].clone(), "test");
    let t0 = Instant::now();
    sm.request_wetype_release(t0);
    let (changed, _) = sm.tick_at(t0 + Duration::from_secs(4), false);
    assert!(changed);
    assert_ne!(sm.state, VoiceState::Listening);
}

#[test]
fn ce4_draft_sync_and_retry_after_failure() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.pending_prompt = "旧草稿".to_string();
    sm.enter_preview_confirm(bots[0].clone());
    assert!(sm.update_draft_text("修改后的新正文", sm.epoch));
    let (_, act) = sm.on_kws_command("确认发送", sm.epoch + 1);
    if let KwsDispatchAction::SendBot(ep, _, body) = act {
        assert_eq!(body, "修改后的新正文");
        sm.on_send_finished(
            ep,
            DispatchResult {
                ok: false,
                dry_run: true,
                command_preview: String::new(),
                message: "fail".to_string(),
            },
        );
        assert_eq!(sm.state, VoiceState::PreviewConfirm);
        assert!(sm
            .prepare_confirmed_send("修改后的新正文", sm.epoch)
            .is_some());
    } else {
        panic!("expected SendBot");
    }
}

#[test]
fn config_v5_migrates_smoothly_to_v6() {
    let v5_json = r#"{
        "config_version": 5,
        "router_backend": "cloud_api",
        "wetype_silence_release_sec": 1.5,
        "wetype_no_speech_timeout_sec": 8.0,
        "agc_max_gain": 18.0,
        "high_risk_bots": ["自定义生产机器人"]
    }"#;
    let (cfg, migrated) = AppConfig::migrate_from_json_str(v5_json).unwrap();
    assert!(migrated);
    assert_eq!(cfg.config_version, 6);
    assert_eq!(cfg.router_backend, "cloud_api");
    assert!((cfg.wetype_silence_release_sec - 1.8).abs() < 0.01);
    assert!((cfg.wetype_no_speech_timeout_sec - 12.0).abs() < 0.01);
    assert!((cfg.agc_max_gain - 12.0).abs() < 0.01);
    assert!(cfg.is_high_risk("自定义生产机器人"));
    assert!(!cfg.is_high_risk("OpsBot"));
}

#[test]
fn p1_1_ipc_priority_never_drops_control_events_under_levels_flood() {
    let (tx, _rx) = mpsc::channel::<UiCommand>();
    let port = 18798u16;
    let ipc = IpcBroadcaster::start(port, tx).unwrap();
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    std::thread::sleep(Duration::from_millis(50));

    for _ in 0..100 {
        ipc.broadcast_levels(&AudioLevelEvent {
            event: "levels",
            raw_rms: 0.02,
            bars: [0.2; 7],
            speech_active: false,
        });
    }
    ipc.broadcast_json(&ReleaseWetypeEvent {
        event: "release_wetype",
        epoch: 7,
        reason: "unit_ctrl_preserved".to_string(),
    });

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut found = false;
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if line.contains("unit_ctrl_preserved") {
            found = true;
            break;
        }
        line.clear();
    }
    assert!(found, "Control event was dropped under levels flood!");
}

#[test]
fn p0_1_and_p0_2_fallback_15s_watchdog_and_fast_finish() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.wake_with_preselected_bot(5, bots[0].clone(), "unit");
    assert!(sm.should_record_fallback());
    assert!(sm.on_wetype_probe_result(5, "fallback_local_asr", "sim"));
    assert!(sm.should_record_fallback());
    sm.speech_started_in_listening = true;
    // v6.2.0: "说完了" NEVER interrupts Listening mid-sentence!
    assert_eq!(
        sm.on_kws_listening_command("说完了", 5),
        ListeningFastAction::None
    );
    let t0 = Instant::now();
    sm.begin_fallback_transcribe(t0);
    let (chg5, _) = sm.tick_at(t0 + Duration::from_secs(5), false);
    assert!(!chg5);
    assert_eq!(sm.state, VoiceState::Listening);
    let (chg15, reason) = sm.tick_at(t0 + Duration::from_millis(15500), false);
    assert!(chg15);
    assert_eq!(reason.as_deref(), Some("watchdog_fallback_asr_15s"));
    assert_eq!(sm.dictation_channel, "failed");
}

#[test]
fn v601_t1_listening_blocks_2char_cancel_and_allows_4char_escape() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.wake_with_preselected_bot(10, bots[0].clone(), "t1");

    for bad in &["取消", "算了", "关闭", "退出"] {
        assert!(!is_command_allowed_in_state(bad, "listening"));
        assert!(!is_command_allowed_in_state(
            bad,
            "listening_needs_you_custom"
        ));
        assert_eq!(
            sm.on_kws_listening_command(bad, 11),
            ListeningFastAction::None
        );
        assert_eq!(sm.state, VoiceState::Listening);
    }

    for good in &["取消操作", "关闭窗口", "退出小冰", "退出小卡"] {
        assert!(is_command_allowed_in_state(good, "listening"));
        assert!(is_command_allowed_in_state(
            good,
            "listening_needs_you_custom"
        ));
    }
    assert_eq!(
        sm.on_kws_listening_command("关闭窗口", 12),
        ListeningFastAction::CancelStandby
    );
    assert_eq!(sm.state, VoiceState::Standby);

    sm.wake_with_preselected_bot(13, bots[0].clone(), "t1_b");
    assert_eq!(
        sm.on_kws_listening_command("退出小冰", 14),
        ListeningFastAction::CancelStandby
    );
    assert_eq!(sm.state, VoiceState::Standby);
}

#[test]
fn v601_t2_tolerant_leading_bleed_and_conflict_rejection() {
    for s in &["个第一个", "其第一个", "嗯第一个", "选第一个", "要第一个"] {
        assert_eq!(
            parse_spoken_card_command(s, "command_palette").as_deref(),
            Some("第一个"),
            "failed on '{}'",
            s
        );
    }
    assert_eq!(
        parse_spoken_card_command("啊第二个", "command_palette").as_deref(),
        Some("第二个")
    );
    for s in &["好确认发送", "确认发送吧", "个人确认发送"] {
        assert_eq!(
            parse_spoken_card_command(s, "preview_confirm").as_deref(),
            Some("确认发送"),
            "failed on '{}'",
            s
        );
    }
    assert_eq!(
        parse_spoken_card_command("第一个还是第二个", "command_palette"),
        None
    );
    assert_eq!(
        parse_spoken_card_command("第一个或第二个", "command_palette"),
        None
    );
    assert_eq!(
        parse_spoken_card_command("别选第一个", "command_palette"),
        None
    );
    assert_eq!(
        parse_spoken_card_command("发送之前我想改", "preview_confirm"),
        None
    );
    assert_eq!(
        parse_spoken_card_command("确认发送之前先改一下", "preview_confirm"),
        None
    );
    assert_eq!(parse_spoken_card_command("确认", "preview_confirm"), None);
}

#[test]
fn v601_t3_ordinal_asr_priority_arbitration_rejects_contradicting_kws() {
    let k2 = vec!["第二个".to_string()];
    let k1 = vec!["第一个".to_string()];
    let k12 = vec!["第一个".to_string(), "第二个".to_string()];
    let k6 = vec!["第六个".to_string()];

    assert_eq!(
        arbitrate_card_final_command("第一", &k2, None, "command_palette"),
        CardArbitrationOutcome::Command("第一个".to_string(), "streaming_asr")
    );
    assert_eq!(
        arbitrate_card_final_command("个第一个", &k2, None, "command_palette"),
        CardArbitrationOutcome::Command("第一个".to_string(), "streaming_asr")
    );
    assert_eq!(
        arbitrate_card_final_command("这个", &k2, None, "command_palette"),
        CardArbitrationOutcome::AmbiguousOrdinal
    );
    assert_eq!(
        arbitrate_card_final_command("", &k12, None, "command_palette"),
        CardArbitrationOutcome::Command("第一个".to_string(), "kws_ordinal_tail_verified")
    );
    assert_eq!(
        arbitrate_card_final_command("选医", &k1, None, "command_palette"),
        CardArbitrationOutcome::Command("第一个".to_string(), "kws_ordinal_tail_verified")
    );
    assert_eq!(
        arbitrate_card_final_command("一", &k2, None, "command_palette"),
        CardArbitrationOutcome::None
    );
    assert_eq!(
        arbitrate_card_final_command("分手怎么了", &k1, None, "command_palette"),
        CardArbitrationOutcome::None
    );
    assert_eq!(
        arbitrate_card_final_command("", &k6, None, "command_palette"),
        CardArbitrationOutcome::Command("第六个".to_string(), "kws_ordinal_tail_verified")
    );
}

#[test]
fn v601_t4_bot_1based_index_and_high_risk_receipt_guard() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.pending_prompt = "发个嗨".to_string();
    sm.enter_choosing_bot("t4");
    assert!(sm.select_bot_by_index(1, 20));
    assert_eq!(
        sm.selected_bot.as_ref().map(|b| b.name.as_str()),
        Some("主助理")
    );
    sm.enter_choosing_bot("t4_2");
    assert!(sm.select_bot_by_index(2, 21));
    assert_eq!(
        sm.selected_bot.as_ref().map(|b| b.name.as_str()),
        Some("OpsBot")
    );
    let (chg, act) = sm.on_kws_command("发送", 22);
    assert!(chg);
    assert!(matches!(act, KwsDispatchAction::None));
    assert_eq!(sm.state, VoiceState::PreviewConfirm);
    let (receipt, hl) = crate::daemon_bg::describe_cmd_receipt("发送", &sm);
    assert_eq!(receipt, "需说「确认发送」");
    assert_eq!(hl, -2);
}

#[test]
fn needs_you_multi_decision_and_safe_tail_strip() {
    let item_json: serde_json::Value = serde_json::from_str(
        r#"{
            "number": 42,
            "title": "发布前双确认",
            "owner": { "name": "主助理" },
            "question": {
                "eventId": "ev_42",
                "text": "第一段说明是否同意？非常重要。\n第二段补充细节。\n是否同意发布？\n- 同意发布\n- 暂缓发布",
                "decisions": [
                    {
                        "question": "是否同意发布？",
                        "multi": false,
                        "replies": [
                            { "label": "同意发布", "detail": "立刻上线", "recommended": true },
                            { "label": "暂缓发布", "detail": "稍后再看" }
                        ]
                    },
                    {
                        "question": "需要同步通知哪些渠道？",
                        "multi": true,
                        "replies": [
                            { "label": "桌面通知" },
                            { "label": "日志归档" }
                        ]
                    }
                ]
            }
        }"#,
    )
    .unwrap();
    let parsed =
        OrcaCli::parse_needs_you_from_list_item("local", "主助理", &item_json, &[]).unwrap();
    assert_eq!(parsed.decisions.len(), 2);
    assert!(parsed.decisions[1].multi);
    assert!(parsed.context.contains("第二段补充细节"));
    assert!(!parsed.context.ends_with("是否同意发布？"));
}

/// CE-V61-1 (P0 Red-First):
/// Locking `preselected_bot = "主助理"` and speaking a long utterance mentioning
/// `开发助手` (even with "不对/不是" or cloud_api backend!) MUST:
/// - Return `WetypeFinalOutcome::None` (ZERO 0.6B / cloud LLM invocation!)
/// - Stay strictly locked on `主助理`
/// - Preserve `开发助手` verbatim inside `pending_prompt`
/// - Reach `PreviewConfirm` in < 50ms!
#[test]
fn ce_v61_1_locked_bot_never_hijacked_by_other_bot_mention_in_body() {
    let sample_long_text = "我现在遇到一个问题，就是现在小卡同学已经可以正常发送，以及可以看需要我做什么了。但是下一个问题面临着就是我现在为什么会用语音？肯定是因为我不方便用手，但我想在欧卡上打对应的一个列表，它不能帮我自动打开，可以帮我完善这个功能吗？例如，我要打开开发助手的主聊天窗口，询问他的进度，看他的回复";

    for backend in &["local_qwen3_0.6b", "cloud_api"] {
        let cfg = AppConfig {
            router_backend: (*backend).to_string(),
            ..AppConfig::default()
        };
        let bots = default_eval_bots(&cfg);
        let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
        let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());

        sm.wake_with_preselected_bot(15, bots[0].clone(), "palette_select:第一个");
        let t0 = Instant::now();
        let outcome = sm.on_wetype_final(sample_long_text, 15);
        let elapsed = t0.elapsed();

        assert_eq!(
            outcome,
            WetypeFinalOutcome::None,
            "backend={} must NOT trigger LLM routing when bot is locked!",
            backend
        );
        assert_eq!(sm.state, VoiceState::PreviewConfirm);
        assert_eq!(
            sm.selected_bot.as_ref().map(|b| b.name.as_str()),
            Some("主助理")
        );
        assert!(
            sm.pending_prompt.contains("开发助手"),
            "Body must preserve mentioned bot name verbatim!"
        );
        assert_eq!(sm.pending_prompt, sample_long_text);
        assert!(
            elapsed < Duration::from_millis(50),
            "Locked preview took {:?} >= 50ms",
            elapsed
        );
    }

    // Also test body containing "不是" + another bot name + trailing send word "发出去"
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.wake_with_preselected_bot(16, bots[0].clone(), "palette_select:第一个");
    let body_with_not = "不是助理的问题，你帮我把运维助手的日志也看一眼，发出去";
    let outcome = sm.on_wetype_final(body_with_not, 16);
    assert_eq!(outcome, WetypeFinalOutcome::None);
    assert_eq!(sm.state, VoiceState::PreviewConfirm);
    assert_eq!(
        sm.selected_bot.as_ref().map(|b| b.name.as_str()),
        Some("主助理")
    );
    assert_eq!(
        sm.pending_prompt,
        "不是助理的问题，你帮我把运维助手的日志也看一眼"
    );
}

/// CE-V61-2 (Red-First):
/// Open-bot voice intent parsing vs bot selection disambiguation & anti-misfire guards
/// (including dynamic custom bots discovered via `orca bot list`).
#[test]
fn ce_v61_2_open_bot_window_intent_and_disambiguation() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);

    // Positive open-window commands in CommandPalette
    let positive_cases = [
        ("打开开发助手", "打开:开发助手"),
        ("打开开发助手的主聊天窗口", "打开:开发助手"),
        ("打开第一个", "打开:1"),
        ("打开一号", "打开:1"),
        ("打开第二个", "打开:2"),
        ("打开六号", "打开:6"),
        ("打开助理", "打开:助理"),
        ("打开助理聊天窗", "打开:助理"),
        ("打开主助理", "打开:主助理"),
        ("打开AssistantBot", "打开:主助理"),
        ("看看研究助手", "打开:研究助手"),
        ("切到运维助手", "打开:运维助手"),
        ("打开OpsBot", "打开:OpsBot"),
    ];
    for (spoken, expected) in &positive_cases {
        assert_eq!(
            parse_spoken_card_command_with_bots(spoken, "command_palette", &bots).as_deref(),
            Some(*expected),
            "Failed positive open-bot case: '{}'",
            spoken
        );
        assert!(
            is_command_allowed_in_state(expected, "command_palette"),
            "Expected '{}' allowed in command_palette",
            expected
        );
    }

    // Dynamic custom user bot discovered from `orca bot list` works out of the box!
    let custom_bots = vec![crate::orca_cli::BotEntry {
        index: 1,
        id: "bot-custom-1".to_string(),
        name: "星尘助手".to_string(),
        specialty: "自定义任务".to_string(),
        server_on: None,
        location_label: "本机".to_string(),
        high_risk: false,
    }];
    assert_eq!(
        parse_spoken_card_command_with_bots("打开星尘助手的主聊天窗", "command_palette", &custom_bots)
            .as_deref(),
        Some("打开:星尘助手")
    );
    assert_eq!(
        parse_spoken_card_command_with_bots("星尘助手", "command_palette", &custom_bots).as_deref(),
        Some("星尘助手")
    );

    // Bare selection MUST NOT trigger open-window
    assert_eq!(
        parse_spoken_card_command_with_bots("第一个", "command_palette", &bots).as_deref(),
        Some("第一个")
    );
    assert_eq!(
        parse_spoken_card_command_with_bots("开发助手", "command_palette", &bots).as_deref(),
        Some("开发助手")
    );
    assert_eq!(
        parse_spoken_card_command_with_bots("助理", "command_palette", &bots).as_deref(),
        Some("助理")
    );

    // Negative / ambiguous / bare "打开" MUST return None (zero false open!)
    for neg in &[
        "打开",
        "看看",
        "切到",
        "打开窗口",
        "打开第零个",
        "不要打开开发助手",
        "别打开第一个",
        "打开第一个还是第二个",
        "打开主助理还是开发助手",
    ] {
        assert_eq!(
            parse_spoken_card_command_with_bots(neg, "command_palette", &bots),
            None,
            "Negative case '{}' must NOT fire in command_palette!",
            neg
        );
    }

    // PreviewConfirm & Toast support "打开窗口"
    for st in &["preview_confirm", "toast"] {
        assert_eq!(
            parse_spoken_card_command("打开窗口", st).as_deref(),
            Some("打开窗口")
        );
        assert_eq!(
            parse_spoken_card_command("打开聊天窗", st).as_deref(),
            Some("打开窗口")
        );
        assert!(is_command_allowed_in_state("打开窗口", st));
    }

    // Deferred KWS bot-name arbitration: "打开开发助手" + deferred KWS ["开发助手"] -> MUST open, NOT select!
    let kws_dev = vec!["开发助手".to_string()];
    assert_eq!(
        crate::audio_pipeline::arbitrate_card_final_command_full(
            "打开开发助手的主聊天窗口",
            &[],
            &kws_dev,
            None,
            "command_palette"
        ),
        CardArbitrationOutcome::Command("打开:开发助手".to_string(), "streaming_asr")
    );
    // If ASR only heard "打开" + KWS caught "开发助手", rescue as "打开:开发助手"!
    assert_eq!(
        crate::audio_pipeline::arbitrate_card_final_command_full(
            "打开",
            &[],
            &kws_dev,
            None,
            "command_palette"
        ),
        CardArbitrationOutcome::Command("打开:开发助手".to_string(), "asr_prefix_plus_kws_bot")
    );
    // Pure "开发助手" without open prefix still selects bot!
    assert_eq!(
        crate::audio_pipeline::arbitrate_card_final_command_full(
            "开发助手",
            &[],
            &kws_dev,
            None,
            "command_palette"
        ),
        CardArbitrationOutcome::Command("开发助手".to_string(), "streaming_asr")
    );
    // "查看待处理" must NEVER be swallowed by open-bot verb "查看"!
    assert_eq!(
        parse_spoken_card_command("查看待处理", "command_palette").as_deref(),
        Some("查看待处理")
    );
    assert_eq!(
        parse_spoken_card_command("看看有什么需要我的", "command_palette").as_deref(),
        Some("查看待处理")
    );
}

#[test]
fn ce_v61_3_open_bot_json_parsers_and_toast_open_window() {
    use crate::orca_open::{
        find_live_bot_window_in_json, parse_environment_map_json, parse_open_bot_json,
        parse_window_focus_json,
    };

    let open_ok = r#"{"ok":true,"result":{"ok":true,"windowKey":"wk-123","kind":"bot","label":"开发助手"}}"#;
    assert_eq!(parse_open_bot_json(open_ok).unwrap(), Some("wk-123".to_string()));
    assert!(parse_open_bot_json(r#"{"ok":false,"error":{"message":"Bot not found"}}"#).is_err());
    assert!(parse_open_bot_json(r#"{"ok":true,"result":{"ok":false}}"#).is_err());

    let focus_ok = r#"{"ok":true,"result":{"focused":true,"windowKey":"wk-123"}}"#;
    assert!(parse_window_focus_json(focus_ok).is_ok());
    assert!(parse_window_focus_json(r#"{"ok":true,"result":{"focused":false}}"#).is_err());

    let env_json = r#"{"ok":true,"result":{"environments":[{"id":"env-workstation-b","name":"Workstation-B"}]}}"#;
    let map = parse_environment_map_json(env_json).unwrap();
    assert_eq!(
        map.get("Workstation-B").map(|s| s.as_str()),
        Some("runtime:env-workstation-b")
    );

    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let win_list_json = r#"{"ok":true,"result":{"windows":[{"windowKey":"wk-99","kind":"bot","title":"开发助手 (env-workstation-b)","live":true,"claims":[{"kind":"bot","hostId":"runtime:env-workstation-b","botId":"bot-dev-id"}]}]}}"#;
    assert_eq!(
        find_live_bot_window_in_json(
            win_list_json,
            &bots[4],
            "runtime:env-workstation-b"
        ),
        Some("wk-99".to_string())
    );

    // Post-send Toast exposes `toast_can_open_bot` and responds to voice "打开窗口"
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.pending_prompt = "测试消息".to_string();
    sm.enter_preview_confirm(bots[4].clone());
    assert!(sm.prepare_confirmed_send("测试消息", sm.epoch).is_some());
    assert!(sm.on_send_finished(
        sm.epoch,
        DispatchResult {
            ok: true,
            dry_run: true,
            command_preview: String::new(),
            message: "已发送给 开发助手".to_string(),
        },
    ));
    assert_eq!(sm.state, VoiceState::Toast);
    assert!(sm.snapshot().toast_can_open_bot);
    let (chg, act) = sm.on_kws_command("打开窗口", sm.epoch + 1);
    assert!(chg);
    assert_eq!(sm.state, VoiceState::OpeningBot);
    match act {
        KwsDispatchAction::OpenBotWindow(_, b) => assert_eq!(b.name, "开发助手"),
        other => panic!("expected OpenBotWindow, got {:?}", other),
    }

    // P2-1: Entry missing `windowKey` must be skipped via `continue`, NOT abort loop!
    let win_list_missing_key = r#"{"ok":true,"result":{"windows":[{"kind":"bot","live":true,"title":"坏条目"},{"windowKey":"wk-good","kind":"bot","title":"开发助手 (env-workstation-b)","live":true,"claims":[{"kind":"bot","hostId":"runtime:env-workstation-b","botId":"bot-dev-id"}]}]}}"#;
    assert_eq!(
        find_live_bot_window_in_json(
            win_list_missing_key,
            &bots[4],
            "runtime:env-workstation-b"
        ),
        Some("wk-good".to_string())
    );
}

/// Gate A R1 P0-1 regression test:
/// Locked Listening(epoch=N) -> spoken "重说" (epoch=N+1) -> sync_session_epoch -> body -> PreviewConfirm -> Send
/// AND "重说" -> "取消" (epoch=N+2) -> next wake MUST allocate N+3 (never < UI's N+2)!
#[test]
fn gate_a_p0_1_session_epoch_never_desyncs_after_locked_retry_or_cancel() {
    use crate::daemon_bg::sync_session_epoch;
    use std::sync::atomic::{AtomicU64, Ordering};

    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    let session_epoch = AtomicU64::new(10);

    // 1) Locked Listening at epoch=10 -> say "重说" -> sm.epoch becomes 11 -> sync_session_epoch!
    sm.wake_with_preselected_bot(10, bots[0].clone(), "palette_select:第一个");
    assert_eq!(sm.on_wetype_final("重说", 10), WetypeFinalOutcome::None);
    sync_session_epoch(&session_epoch, &sm);
    assert_eq!(sm.state, VoiceState::Listening);
    assert_eq!(sm.epoch, 11);
    assert_eq!(session_epoch.load(Ordering::SeqCst), 11);

    // 2) Speak real body at epoch=11 -> PreviewConfirm(11) -> confirm send: session_epoch == ep (NEVER silently aborted!)
    assert_eq!(
        sm.on_wetype_final("查一下今天日志", 11),
        WetypeFinalOutcome::None
    );
    sync_session_epoch(&session_epoch, &sm);
    assert_eq!(sm.state, VoiceState::PreviewConfirm);
    let (send_ep, send_bot, send_body) = sm
        .prepare_confirmed_send("查一下今天日志", sm.epoch)
        .expect("send must prepare cleanly");
    assert_eq!(send_ep, session_epoch.load(Ordering::SeqCst));
    assert_eq!(send_bot.name, "主助理");
    assert_eq!(send_body, "查一下今天日志");

    // 3) Locked Listening(11) -> "重说"(12) -> "取消"(13) -> next wake allocates 14 > 13!
    sm.wake_with_preselected_bot(11, bots[0].clone(), "retry_chain");
    assert_eq!(sm.on_wetype_final("重说", 11), WetypeFinalOutcome::None);
    sync_session_epoch(&session_epoch, &sm);
    assert_eq!(sm.epoch, 12);
    assert_eq!(session_epoch.load(Ordering::SeqCst), 12);

    assert_eq!(sm.on_wetype_final("取消", 12), WetypeFinalOutcome::None);
    sync_session_epoch(&session_epoch, &sm);
    assert_eq!(sm.state, VoiceState::Standby);
    assert_eq!(sm.epoch, 13);
    assert_eq!(session_epoch.load(Ordering::SeqCst), 13);

    let next_wake_ep = session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
    assert_eq!(next_wake_ep, 14);
    assert!(next_wake_ep > sm.epoch);
}

/// Gate A R1 P1-1 & P1-2 regression tests:
/// - P1-1: `pending_ordinal_kws` respects `has_open_window_prefix` ("打开医号"/"打开一" -> "打开:1", "打开零号" -> None)
/// - P1-2: Step 6 bot-name selection blocks all negation verbs & dual-bot conflicts!
#[test]
fn gate_a_p1_1_and_p1_2_open_ordinal_homophones_and_step6_negation_conflicts() {
    use crate::audio_pipeline::arbitrate_card_final_command_full;

    // P1-1: Homophone/truncated ASR + KWS ordinal with open-window prefix MUST open, NEVER select for WeType!
    let k1 = vec!["第一个".to_string()];
    let k0 = vec!["第零个".to_string()];
    assert_eq!(
        arbitrate_card_final_command_full("打开医号", &k1, &[], None, "command_palette"),
        CardArbitrationOutcome::Command("打开:1".to_string(), "asr_prefix_plus_kws_ordinal")
    );
    assert_eq!(
        arbitrate_card_final_command_full("打开一", &k1, &[], None, "command_palette"),
        CardArbitrationOutcome::Command("打开:1".to_string(), "asr_prefix_plus_kws_ordinal")
    );
    assert_eq!(
        arbitrate_card_final_command_full("打开零号", &k0, &[], None, "command_palette"),
        CardArbitrationOutcome::None
    );

    // P1-2: Negation & conflict phrases MUST return None in CommandPalette and ChoosingBot!
    let neg_cases = [
        "不要查看开发助手",
        "不要切换到研究助手",
        "别进入运维助手",
        "不要选开发助手",
        "不是助理",
        "不打开第一个",
        "不打开开发助手",
        "不用打开研究助手",
        "研究助手还是开发助手",
        "主助理和开发助手",
    ];
    for neg in &neg_cases {
        assert_eq!(
            parse_spoken_card_command(neg, "command_palette"),
            None,
            "P1-2 FAIL command_palette: '{}' must return None",
            neg
        );
        assert_eq!(
            parse_spoken_card_command(neg, "choosing_bot"),
            None,
            "P1-2 FAIL choosing_bot: '{}' must return None",
            neg
        );
    }

    // ChoosingBot "重说" must still work cleanly despite "重说" being in BLOCKERS!
    assert_eq!(
        parse_spoken_card_command("重说", "choosing_bot").as_deref(),
        Some("重说")
    );
    // Clean single bot selection still works cleanly
    assert_eq!(
        parse_spoken_card_command("主助理", "command_palette").as_deref(),
        Some("主助理")
    );
    assert_eq!(
        parse_spoken_card_command("助理", "command_palette").as_deref(),
        Some("助理")
    );
}

/// CE-V611-1 (Red-First):
/// In-place scroll & ReadingOrcaChat spoken command parsing + strict negation rejection.
#[test]
fn ce_v611_1_scroll_and_reading_commands_with_negation_guard() {
    for st in &["command_palette", "reading_orca_chat"] {
        for down in &["往下滚", "向下滚", "往下翻", "向下翻", "下一页", "下翻", "翻页"] {
            assert_eq!(
                parse_spoken_card_command(down, st).as_deref(),
                Some("往下滚"),
                "state={} down='{}' failed",
                st,
                down
            );
            assert!(is_command_allowed_in_state("往下滚", st));
        }
        for up in &["往上滚", "向上滚", "往上翻", "向上翻", "上一页", "上翻"] {
            assert_eq!(
                parse_spoken_card_command(up, st).as_deref(),
                Some("往上滚"),
                "state={} up='{}' failed",
                st,
                up
            );
            assert!(is_command_allowed_in_state("往上滚", st));
        }
        for neg in &[
            "别往下滚",
            "不要往上滚",
            "先别翻页",
            "别翻页",
            "不要向下滚",
            "不要向上翻",
        ] {
            assert_eq!(
                parse_spoken_card_command(neg, st),
                None,
                "state={} neg='{}' MUST return None!",
                st,
                neg
            );
        }
    }

    // ReadingOrcaChat specific commands: reply/speak, switch another bot in-place, close
    for rep in &["回复", "说话", "发消息", "开始说话"] {
        assert_eq!(
            parse_spoken_card_command(rep, "reading_orca_chat").as_deref(),
            Some("回复"),
            "reading reply '{}' failed",
            rep
        );
    }
    assert!(is_command_allowed_in_state("回复", "reading_orca_chat"));
    assert!(!is_command_allowed_in_state("回复", "command_palette"));
    assert_eq!(
        parse_spoken_card_command("切到开发助手", "reading_orca_chat").as_deref(),
        Some("打开:开发助手")
    );
    assert_eq!(
        parse_spoken_card_command("打开第一个", "reading_orca_chat").as_deref(),
        Some("打开:1")
    );
    assert_eq!(
        parse_spoken_card_command("关闭", "reading_orca_chat").as_deref(),
        Some("关闭")
    );

    // State machine lifecycle for ReadingOrcaChat (in-place switch -> 35s idle -> scroll resets timer -> reply -> Listening)
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());

    // Direct scroll from CommandPalette enters ReadingOrcaChat with ScrollOrcaChat("down")
    sm.wake_command_palette(40, false, "v611_test");
    let (chg, act) = sm.on_kws_command("往下滚", 41);
    assert!(chg);
    assert_eq!(sm.state, VoiceState::ReadingOrcaChat);
    assert!(sm.reading_bot.is_none());
    assert!(matches!(act, KwsDispatchAction::ScrollOrcaChat(41, "down")));

    // Switch bot from ReadingOrcaChat -> OpeningBot -> OrcaActionResult(ok) -> ReadingOrcaChat(开发助手)
    let (chg2, act2) = sm.on_kws_command("打开:开发助手", 42);
    assert!(chg2);
    assert_eq!(sm.state, VoiceState::OpeningBot);
    assert!(matches!(act2, KwsDispatchAction::OpenBotWindow(42, ref b) if b.name == "开发助手"));

    let (res_chg, receipt, is_warn) =
        sm.on_orca_action_result(42, "switch_bot", true, "switched", "开发助手", "winCount=1");
    assert!(res_chg);
    assert!(!is_warn);
    assert_eq!(receipt, "已切到 开发助手 主聊天页");
    assert_eq!(sm.state, VoiceState::ReadingOrcaChat);
    assert_eq!(
        sm.reading_bot.as_ref().map(|b| b.name.as_str()),
        Some("开发助手")
    );

    // Voice "回复" in ReadingOrcaChat locks reading_bot into Listening!
    let (rep_chg, _) = sm.on_kws_command("回复", 43);
    assert!(rep_chg);
    assert_eq!(sm.state, VoiceState::Listening);
    assert_eq!(
        sm.selected_bot.as_ref().map(|b| b.name.as_str()),
        Some("开发助手")
    );

    // 35s idle watchdog returns ReadingOrcaChat cleanly to Standby
    sm.enter_reading_orca_chat(44, Some(bots[0].clone()), "wd_test");
    let t0 = sm.last_activity_at;
    let (wd_early, _) = sm.tick_at(t0 + Duration::from_secs(20), false);
    assert!(!wd_early);
    assert_eq!(sm.state, VoiceState::ReadingOrcaChat);
    let (wd_36, _) = sm.tick_at(t0 + Duration::from_secs(36), false);
    assert!(wd_36);
    assert_eq!(sm.state, VoiceState::Standby);
}

/// Gate A R1 P1-1 & P1-2 regression unit tests:
/// - P1-1: Deferred `@回复` in `reading_orca_chat` MUST reject negation/context sentences
///   (`不要回复`, `别回复`, `先别回复`, `看看他的回复`) and allow clean `回复` / empty-ASR KWS hit.
/// - P1-2: `reading_orca_chat` hybrid open-bot arbitration (`打开医号`+@第一个 -> `打开:1`,
///   `切到`+@开发助手 -> `打开:开发助手`) MUST work while strictly rejecting bare ordinals/bot-names!
#[test]
fn ce_v611_gate_a_r1_p1_reply_and_reading_hybrid_open_guards() {
    use crate::audio_pipeline::arbitrate_card_final_command_v611;

    // P1-1: Negated or descriptive sentences mentioning "回复" with pending_reply_kws=Some("回复") MUST return None!
    for blocked in &["不要回复", "别回复", "先别回复", "看看他的回复", "不用回复", "不回复"] {
        assert_eq!(
            arbitrate_card_final_command_v611(
                blocked,
                &[],
                &[],
                None,
                None,
                Some("回复"),
                "reading_orca_chat"
            ),
            CardArbitrationOutcome::None,
            "P1-1 FAIL: '{}' with pending_reply_kws MUST be rejected!",
            blocked
        );
    }

    // P1-1: Higher-priority ASR command (close/scroll/open) MUST win over pending_reply_kws
    assert_eq!(
        arbitrate_card_final_command_v611(
            "关闭",
            &[],
            &[],
            None,
            None,
            Some("回复"),
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::Command("关闭".to_string(), "streaming_asr")
    );
    assert_eq!(
        arbitrate_card_final_command_v611(
            "往下滚",
            &[],
            &[],
            None,
            None,
            Some("回复"),
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::Command("往下滚".to_string(), "streaming_asr")
    );

    // P1-1: Pure "回复" and empty-ASR + pending_reply_kws MUST succeed in reading_orca_chat
    assert_eq!(
        arbitrate_card_final_command_v611(
            "回复",
            &[],
            &[],
            None,
            None,
            Some("回复"),
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::Command("回复".to_string(), "streaming_asr")
    );
    assert_eq!(
        arbitrate_card_final_command_v611(
            "",
            &[],
            &[],
            None,
            None,
            Some("回复"),
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::Command("回复".to_string(), "kws_reply_tail_verified")
    );

    // P1-2: reading_orca_chat hybrid open-bot arbitration with ASR prefix + KWS ordinal/bot-name
    let k1 = vec!["第一个".to_string()];
    let kbot = vec!["开发助手".to_string()];
    assert_eq!(
        arbitrate_card_final_command_v611(
            "打开医号",
            &k1,
            &[],
            None,
            None,
            None,
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::Command("打开:1".to_string(), "asr_prefix_plus_kws_ordinal")
    );
    assert_eq!(
        arbitrate_card_final_command_v611(
            "切到",
            &[],
            &kbot,
            None,
            None,
            None,
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::Command("打开:开发助手".to_string(), "asr_prefix_plus_kws_bot")
    );

    // P1-2: Bare ordinal or bare bot-name WITHOUT open prefix in reading_orca_chat MUST return None!
    assert_eq!(
        arbitrate_card_final_command_v611(
            "第一个",
            &k1,
            &[],
            None,
            None,
            None,
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::None
    );
    assert_eq!(
        arbitrate_card_final_command_v611(
            "开发助手",
            &[],
            &kbot,
            None,
            None,
            None,
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::None
    );
    assert_eq!(
        arbitrate_card_final_command_v611(
            "",
            &k1,
            &[],
            None,
            None,
            None,
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::None
    );
    assert_eq!(
        arbitrate_card_final_command_v611(
            "",
            &[],
            &kbot,
            None,
            None,
            None,
            "reading_orca_chat"
        ),
        CardArbitrationOutcome::None
    );
}
