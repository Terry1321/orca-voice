use crate::cmd_enrollment::CommandEnrollmentProfile;
use crate::command_parser::{is_command_allowed_in_state, parse_spoken_card_command};
use crate::config::AppConfig;
use crate::e2e_harness::default_eval_bots;
use crate::llama::LlamaServerManager;
use crate::state_machine::{KwsDispatchAction, VoiceState, VoiceStateMachine};
use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Duration;

fn synth_tone_pattern(freqs: &[(f32, f32)], amp: f32) -> Vec<f32> {
    let sr = 16000.0f32;
    let mut out = vec![0.0f32; 1600]; // 100ms leading silence
    for &(hz, dur_s) in freqs {
        let n = (sr * dur_s) as usize;
        for i in 0..n {
            let t = i as f32 / sr;
            let env = (PI * (i as f32) / (n.max(1) as f32)).sin();
            let s = amp * env * (2.0 * PI * hz * t).sin()
                + 0.35 * amp * env * (2.0 * PI * (hz * 2.15) * t).sin();
            out.push(s);
        }
    }
    out.resize(out.len() + 1600, 0.0f32); // 100ms trailing silence
    out
}

/// CE-V612-1 (Red-First):
/// Single-char 上/下, 2-char 上页/下页/往上/往下/上滚/下滚, homophone 网上滚,
/// and 到底部/滚到底部/到顶部 across ReadingOrcaChat & ReviewingNeedsYou,
/// with strict ReviewingNeedsYou 上一个/下一个 preservation and negation rejection!
#[test]
fn ce_v612_1_minimal_scroll_and_top_bottom_with_needs_you_disambiguation() {
    for st in &["reading_orca_chat", "reviewing_needs_you"] {
        for up in &[
            "上",
            "上页",
            "向上",
            "往上",
            "上翻",
            "上滚",
            "往上滚",
            "网上滚",
            "上一页",
        ] {
            assert_eq!(
                parse_spoken_card_command(up, st).as_deref(),
                Some("往上滚"),
                "state={} up='{}' failed",
                st,
                up
            );
            assert!(is_command_allowed_in_state("往上滚", st));
        }
        for down in &[
            "下",
            "下页",
            "向下",
            "往下",
            "下翻",
            "下滚",
            "往下滚",
            "下一页",
        ] {
            assert_eq!(
                parse_spoken_card_command(down, st).as_deref(),
                Some("往下滚"),
                "state={} down='{}' failed",
                st,
                down
            );
            assert!(is_command_allowed_in_state("往下滚", st));
        }
        for bot in &["到底部", "滚到底部", "回底部", "最底部", "最下面", "到底"] {
            assert_eq!(
                parse_spoken_card_command(bot, st).as_deref(),
                Some("滚到底部"),
                "state={} bottom='{}' failed",
                st,
                bot
            );
            assert!(is_command_allowed_in_state("滚到底部", st));
        }
        for top in &["到顶部", "滚到顶部", "回顶部", "最顶部", "最上面", "到顶"] {
            assert_eq!(
                parse_spoken_card_command(top, st).as_deref(),
                Some("滚到顶部"),
                "state={} top='{}' failed",
                st,
                top
            );
            assert!(is_command_allowed_in_state("滚到顶部", st));
        }
        for neg in &[
            "不上",
            "不下",
            "别上",
            "别下",
            "不要上",
            "不要下",
            "别翻",
            "不要到底",
            "别滚到底",
            "不要到顶",
            "看看他的回复",
            "上面那条",
            "下面再说",
        ] {
            assert_eq!(
                parse_spoken_card_command(neg, st),
                None,
                "state={} neg='{}' MUST be None",
                st,
                neg
            );
        }
    }

    // ReviewingNeedsYou MUST preserve 上一个/下一个/上一条/下一条 as item navigation (NEVER scroll!)
    assert_eq!(
        parse_spoken_card_command("上一个", "reviewing_needs_you").as_deref(),
        Some("上一个")
    );
    assert_eq!(
        parse_spoken_card_command("下一个", "reviewing_needs_you").as_deref(),
        Some("下一个")
    );
    assert_eq!(
        parse_spoken_card_command("上一条", "reviewing_needs_you").as_deref(),
        Some("上一个")
    );
    assert_eq!(
        parse_spoken_card_command("下一条", "reviewing_needs_you").as_deref(),
        Some("下一个")
    );

    // v6.1.3: CommandPalette allows direct 上/下/底部/顶部 (protected by peak_rms >= 0.0012 in pipeline),
    // while choosing_bot / choosing_bot_to_open / preview_confirm STRICTLY reject bare 上 / 下!
    assert_eq!(
        parse_spoken_card_command("上", "command_palette").as_deref(),
        Some("往上滚")
    );
    assert_eq!(
        parse_spoken_card_command("下", "command_palette").as_deref(),
        Some("往下滚")
    );
    assert_eq!(
        parse_spoken_card_command("底部", "command_palette").as_deref(),
        Some("滚到底部")
    );
    assert_eq!(
        parse_spoken_card_command("顶部", "command_palette").as_deref(),
        Some("滚到顶部")
    );
    for blocked_st in &["choosing_bot", "choosing_bot_to_open", "preview_confirm"] {
        assert_eq!(parse_spoken_card_command("上", blocked_st), None);
        assert_eq!(parse_spoken_card_command("下", blocked_st), None);
    }

    // Natural switch/open phrasing with leading filler ("换到开发助手" / "我打开主助理的窗口")
    assert_eq!(
        parse_spoken_card_command("换到开发助手", "reading_orca_chat").as_deref(),
        Some("打开:开发助手")
    );
    assert_eq!(
        parse_spoken_card_command("换到研发助手", "reading_orca_chat").as_deref(),
        Some("打开:开发助手")
    );
    assert_eq!(
        parse_spoken_card_command("我打开主助理的窗口", "command_palette").as_deref(),
        Some("打开:主助理")
    );
}

/// CE-V612-2 (Red-First):
/// Two-step "切换机器人" -> ChoosingBotToOpen -> numbered selection triggers in-place OpeningBot
/// and NEVER enters Listening or launches WeType!
#[test]
fn ce_v612_2_choosing_bot_to_open_two_step_never_launches_listening() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());

    // 1) From CommandPalette: voice "切换机器人" enters ChoosingBotToOpen
    assert_eq!(
        parse_spoken_card_command("切换机器人", "command_palette").as_deref(),
        Some("切换机器人")
    );
    assert_eq!(
        parse_spoken_card_command("切机器人", "command_palette").as_deref(),
        Some("切换机器人")
    );
    assert_eq!(
        parse_spoken_card_command("切换页面", "command_palette").as_deref(),
        Some("切换机器人")
    );
    sm.wake_command_palette(10, false, "test_v612");
    let (chg, act) = sm.on_kws_command("切换机器人", 11);
    assert!(chg);
    assert!(matches!(act, KwsDispatchAction::None));
    assert_eq!(sm.state, VoiceState::ChoosingBotToOpen);

    // 2) Inside ChoosingBotToOpen: "第五个" / "五号" -> directly enters OpeningBot (NEVER Listening!)
    assert_eq!(
        parse_spoken_card_command("五号", "choosing_bot_to_open").as_deref(),
        Some("第五个")
    );
    assert_eq!(
        parse_spoken_card_command("不要切", "choosing_bot_to_open"),
        None
    );
    let (chg2, act2) = sm.on_kws_command("第五个", 12);
    assert!(chg2);
    assert_eq!(sm.state, VoiceState::OpeningBot);
    assert!(!sm.wetype_active);
    assert!(matches!(act2, KwsDispatchAction::OpenBotWindow(12, ref b) if b.index == 5));

    // 3) Complete switch -> ReadingOrcaChat -> say "换一个" / "换机器人" -> back to ChoosingBotToOpen
    let (res_chg, _, _) =
        sm.on_orca_action_result(12, "switch_bot", true, "switched", &bots[4].name, "ok");
    assert!(res_chg);
    assert_eq!(sm.state, VoiceState::ReadingOrcaChat);

    assert_eq!(
        parse_spoken_card_command("换一个", "reading_orca_chat").as_deref(),
        Some("切换机器人")
    );
    let (chg3, _) = sm.on_kws_command("换机器人", 13);
    assert!(chg3);
    assert_eq!(sm.state, VoiceState::ChoosingBotToOpen);

    // 4) "取消" exits cleanly to Standby; 60s idle watchdog also exits to Standby
    let (chg4, _) = sm.on_kws_command("取消", 14);
    assert!(chg4);
    assert_eq!(sm.state, VoiceState::Standby);

    sm.enter_choosing_bot_to_open(15, "wd_test");
    let t0 = sm.last_activity_at;
    let (wd, _) = sm.tick_at(t0 + Duration::from_secs(61), false);
    assert!(wd);
    assert_eq!(sm.state, VoiceState::Standby);

    // 5) ReadingOrcaChat & ReviewingNeedsYou scroll bottom/top dispatch
    sm.enter_reading_orca_chat(16, Some(bots[0].clone()), "scroll_test");
    let (_, act_bot) = sm.on_kws_command("滚到底部", 17);
    assert!(matches!(
        act_bot,
        KwsDispatchAction::ScrollOrcaChat(16, "bottom")
    ));
    let (_, act_top) = sm.on_kws_command("滚到顶部", 17);
    assert!(matches!(
        act_top,
        KwsDispatchAction::ScrollOrcaChat(16, "top")
    ));
}

/// CE-V612-3:
/// Personal 12-command DTW offline verification:
/// - Zero-template zero-cost skip
/// - Exact command hit when distinct & above margin
/// - Ambiguous near-tie rejected by margin guard
/// - High-risk PreviewConfirm strictly rejects bare DTW "发送"
/// - Negation phrase ("不要第一个" / "别关闭") strictly rejected
#[test]
fn ce_v612_3_personal_command_dtw_dual_gate_and_guards() {
    let tmp_dir =
        std::env::temp_dir().join(format!("orcavoice_cmd_dtw_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let mut prof = CommandEnrollmentProfile::default();
    let sample_ord1 = synth_tone_pattern(&[(320.0, 0.14), (780.0, 0.14), (520.0, 0.14)], 0.12);
    let sample_ord2 = synth_tone_pattern(&[(950.0, 0.14), (260.0, 0.14), (1120.0, 0.14)], 0.12);
    let sample_send = synth_tone_pattern(&[(440.0, 0.16), (1320.0, 0.16)], 0.12);
    let sample_up = synth_tone_pattern(&[(620.0, 0.22)], 0.12);

    // 1) Empty profile: zero-cost immediate reject
    let ev_empty = prof.match_utterance(&sample_ord1, "command_palette", "", false);
    assert!(!ev_empty.accepted);
    assert_eq!(ev_empty.reject_reason, "no_enrolled_commands");

    // 2) Record distinct templates
    prof.record_take(&tmp_dir, "ord1", &sample_ord1).unwrap();
    prof.record_take(&tmp_dir, "ord2", &sample_ord2).unwrap();
    prof.record_take(&tmp_dir, "send", &sample_send).unwrap();
    prof.record_take(&tmp_dir, "scroll_up", &sample_up).unwrap();
    assert_eq!(prof.enrolled_count(), 4);

    // 3) Distinct match for ord1 in command_palette succeeds
    let ev_ok = prof.match_utterance(&sample_ord1, "command_palette", "这个", false);
    assert!(ev_ok.accepted, "expected ord1 accepted, got {:?}", ev_ok);
    assert_eq!(ev_ok.best_cmd.as_deref(), Some("第一个"));

    // 4) Negation phrase strictly rejected
    let ev_neg = prof.match_utterance(&sample_ord1, "command_palette", "不要第一个", false);
    assert!(!ev_neg.accepted);
    assert_eq!(ev_neg.reject_reason, "negation_or_edit_intent");

    // 5) High-risk PreviewConfirm MUST reject bare DTW "发送"
    let ev_hr = prof.match_utterance(&sample_send, "preview_confirm", "", true);
    assert!(!ev_hr.accepted, "high-risk confirm MUST reject bare DTW 发送!");
    // Non-high-risk PreviewConfirm allows "发送"
    let ev_safe = prof.match_utterance(&sample_send, "preview_confirm", "", false);
    assert!(ev_safe.accepted);
    assert_eq!(ev_safe.best_cmd.as_deref(), Some("发送"));

    // 6) State whitelist respected: "上" (往上滚) accepted in reading_orca_chat, NOT in preview_confirm
    let ev_up_read = prof.match_utterance(&sample_up, "reading_orca_chat", "", false);
    assert!(ev_up_read.accepted);
    assert_eq!(ev_up_read.best_cmd.as_deref(), Some("往上滚"));
    let ev_up_prev = prof.match_utterance(&sample_up, "preview_confirm", "", false);
    assert!(!ev_up_prev.accepted);

    // 7) Margin guard: enroll an almost identical sample as ord3 -> tie must be REJECTED!
    prof.record_take(&tmp_dir, "ord3", &sample_ord1).unwrap();
    let ev_tie = prof.match_utterance(&sample_ord1, "command_palette", "", false);
    assert!(!ev_tie.accepted, "tie between ord1 & ord3 MUST fail margin guard!");
    assert!(ev_tie.reject_reason.starts_with("margin_too_small"));

    // Cleanup
    prof.clear_command(&tmp_dir, "ord3");
    assert_eq!(prof.enrolled_count(), 4);
    prof.clear_all(&tmp_dir);
    assert!(prof.is_empty());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

/// Gate A R1 P1-1:
/// Enrolling watchdog MUST track `idle_age` (not wall-clock `state_age`) so 12-item batch recording
/// (> 60s total while user keeps speaking) is NEVER kicked mid-batch, while 60s true silence still exits!
#[test]
fn ce_v612_gate_a_r1_p1_enrolling_idle_watchdog_allows_12_item_batch() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots);

    sm.enter_enrolling(50);
    let t0 = sm.state_entered_at;
    // Simulate 12 consecutive items at 8s intervals (96s total > 60s wall-clock)
    for i in 1..=12u64 {
        let ti = t0 + Duration::from_secs(i * 8);
        let (chg, _) = sm.tick_at(ti, true);
        assert!(
            !chg,
            "P1-1 FAIL: enrolling kicked at {}s during active speech!",
            i * 8
        );
        assert_eq!(sm.state, VoiceState::Enrolling);
    }
    // 59s idle after last speech -> still Enrolling
    let t_last = t0 + Duration::from_secs(96);
    let (chg_59, _) = sm.tick_at(t_last + Duration::from_secs(59), false);
    assert!(!chg_59);
    assert_eq!(sm.state, VoiceState::Enrolling);
    // 61s true silence -> cleanly exits to Standby
    let (chg_61, _) = sm.tick_at(t_last + Duration::from_secs(61), false);
    assert!(chg_61);
    assert_eq!(sm.state, VoiceState::Standby);
}

/// Gate A R1 P1-2:
/// Deferred `@切换机器人` / `@换机器人` KWS MUST reject negation & casual sentences in both states,
/// strictly block `"换一个"` in `command_palette`, allow `"换一个"` in `reading_orca_chat`,
/// and allow clean `"切换机器人"` / `"换机器人"` / empty-ASR in both states!
#[test]
fn ce_v612_gate_a_r1_p1_deferred_switch_kws_and_huanyige_guard() {
    use crate::audio_pipeline::{arbitrate_card_final_command_v612, CardArbitrationOutcome};

    for st in &["command_palette", "reading_orca_chat"] {
        for neg in &[
            "不要切换机器人",
            "别换机器人",
            "先别切机器人",
            "打开一下",
            "看看这个",
            "今天天气不错",
        ] {
            for kw in &["切换机器人", "换机器人"] {
                assert_eq!(
                    arbitrate_card_final_command_v612(
                        neg,
                        &[],
                        &[],
                        None,
                        None,
                        None,
                        Some(kw),
                        st
                    ),
                    CardArbitrationOutcome::None,
                    "P1-2 FAIL state={} kw={} text='{}' MUST be rejected!",
                    st,
                    kw,
                    neg
                );
            }
        }
        for clean in &["切换机器人", "换机器人", ""] {
            let res = arbitrate_card_final_command_v612(
                clean,
                &[],
                &[],
                None,
                None,
                None,
                Some("换机器人"),
                st,
            );
            assert!(
                matches!(res, CardArbitrationOutcome::Command(ref c, _) if c == "切换机器人"),
                "P1-2 FAIL state={} clean='{}' expected 切换机器人, got {:?}",
                st,
                clean,
                res
            );
        }
    }

    // "换一个": STRICTLY blocked in command_palette even with KWS `@换机器人`, allowed in reading_orca_chat!
    assert_eq!(
        arbitrate_card_final_command_v612(
            "换一个",
            &[],
            &[],
            None,
            None,
            None,
            Some("换机器人"),
            "command_palette"
        ),
        CardArbitrationOutcome::None
    );
    let read_hyg = arbitrate_card_final_command_v612(
        "换一个",
        &[],
        &[],
        None,
        None,
        None,
        Some("换机器人"),
        "reading_orca_chat",
    );
    assert!(matches!(
        read_hyg,
        CardArbitrationOutcome::Command(ref c, _) if c == "切换机器人"
    ));
}

/// Gate A R1 P2-1 & P2-2:
/// - P2-1: DTW depth guards reject open-window prefix, multi-digit conflict, long sentences, and >2 char ASR on single-char 上/下.
/// - P2-2: Recording 3 consecutive takes rotates WAV slots 1<->2 with ZERO orphan WAVs and 100% cleanup on `clear_command`.
#[test]
fn ce_v612_gate_a_r1_p2_dtw_depth_guards_and_wav_slot_rotation() {
    let tmp_dir =
        std::env::temp_dir().join(format!("orcavoice_cmd_dtw_p2_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let mut prof = CommandEnrollmentProfile::default();
    let sample_ord1 = synth_tone_pattern(&[(320.0, 0.14), (780.0, 0.14), (520.0, 0.14)], 0.12);
    let sample_up = synth_tone_pattern(&[(620.0, 0.22)], 0.12);

    // P2-2: 3 consecutive takes for ord1 -> strictly 2 distinct WAV slots, 0 orphan WAVs on disk!
    prof.record_take(&tmp_dir, "ord1", &sample_ord1).unwrap();
    prof.record_take(&tmp_dir, "ord1", &sample_ord1).unwrap();
    prof.record_take(&tmp_dir, "ord1", &sample_ord1).unwrap();

    let ord1_entry = prof.commands.iter().find(|c| c.slug == "ord1").unwrap();
    assert_eq!(ord1_entry.takes.len(), 2);
    assert_ne!(
        ord1_entry.takes[0].wav_file, ord1_entry.takes[1].wav_file,
        "P2-2 FAIL: takes must point to distinct WAV slots!"
    );
    let wavs_after_3: Vec<_> = std::fs::read_dir(&tmp_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("wav"))
        .collect();
    assert_eq!(wavs_after_3.len(), 2, "P2-2 FAIL: orphan WAV leaked on 3rd take!");

    prof.record_take(&tmp_dir, "scroll_up", &sample_up).unwrap();

    // P2-1: Open-window prefix MUST NOT be rescued into bare ord1!
    let ev_open = prof.match_utterance(&sample_ord1, "command_palette", "打开开发助手", false);
    assert!(
        !ev_open.accepted,
        "P2-1 FAIL: open-window prefix must not rescue into ord1!"
    );

    // P2-1: Multi-digit conflict ("第一第二个") MUST NOT be rescued into ord1!
    let ev_multi = prof.match_utterance(&sample_ord1, "command_palette", "第一第二个", false);
    assert!(
        !ev_multi.accepted,
        "P2-1 FAIL: multi-digit conflict must not rescue into ord1!"
    );

    // P2-1: Long casual sentence (>6 chars) MUST be rejected!
    let ev_long = prof.match_utterance(&sample_ord1, "command_palette", "今天晚上看电影真不错", false);
    assert!(!ev_long.accepted);
    assert_eq!(ev_long.reject_reason, "asr_too_long");

    // P2-1: Single-char "上" with >2-char ASR ("上面那条") MUST NOT be rescued!
    let ev_single_long = prof.match_utterance(&sample_up, "reading_orca_chat", "上面那条", false);
    assert!(
        !ev_single_long.accepted,
        "P2-1 FAIL: '上面那条' must not rescue into single-char 上!"
    );
    // Clean short ASR "上" or "" still succeeds!
    let ev_single_ok = prof.match_utterance(&sample_up, "reading_orca_chat", "", false);
    assert!(ev_single_ok.accepted);
    assert_eq!(ev_single_ok.best_cmd.as_deref(), Some("往上滚"));

    // P2-2: clear_command("ord1") leaves ZERO ord1*.wav files on disk!
    prof.clear_command(&tmp_dir, "ord1");
    let ord1_wavs_left: Vec<_> = std::fs::read_dir(&tmp_dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("ord1_"))
        .collect();
    assert!(
        ord1_wavs_left.is_empty(),
        "P2-2 FAIL: orphan ord1 WAV left after clear_command: {:?}",
        ord1_wavs_left
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

/// v6.1.3 regression tests:
/// 1) Isolated 1-char "不"/"别" NEVER blocks personal DTW, while >=2-char negation still blocks.
/// 2) Personal DTW rescues ASR mishearings ("花楼底铺", "步", "不", "网上") with calibrated 12x12 thresholds.
/// 3) Reading-state 2-char KWS "算了" strictly requires ASR corroboration (prevents false exit!).
/// 4) Exact 2-char "底部" / "顶部" match across reading_orca_chat, reviewing_needs_you, and command_palette.
#[test]
fn ce_v613_isolated_bu_dtw_rescue_reading_suanle_guard_and_bottom_top() {
    use crate::audio_pipeline::{arbitrate_card_final_command_v613, CardArbitrationOutcome};
    use crate::cmd_enrollment::effective_threshold_for_slug;
    use crate::command_parser::has_negation_or_edit_intent;

    // 1) Isolated single char "不"/"别" is NOT a negation sentence; >=2-char negation remains blocked
    assert!(!has_negation_or_edit_intent("不"));
    assert!(!has_negation_or_edit_intent("别"));
    assert!(has_negation_or_edit_intent("不要"));
    assert!(has_negation_or_edit_intent("不上"));
    assert!(has_negation_or_edit_intent("别下"));
    assert!(has_negation_or_edit_intent("不要到底"));

    // 2) Calibrated thresholds from 12x12 matrix
    assert!((effective_threshold_for_slug("ord1", 0.36) - 0.36).abs() < 1e-5);
    assert!((effective_threshold_for_slug("scroll_up", 0.32) - 0.40).abs() < 1e-5);
    assert!((effective_threshold_for_slug("scroll_down", 0.32) - 0.40).abs() < 1e-5);
    assert!((effective_threshold_for_slug("scroll_bottom", 0.36) - 0.42).abs() < 1e-5);
    assert!((effective_threshold_for_slug("switch_bot", 0.36) - 0.42).abs() < 1e-5);

    // 3) Personal DTW rescues ASR mishearings ("不", "步", "花楼底铺", "网上")
    let tmp_dir =
        std::env::temp_dir().join(format!("orcavoice_v613_dtw_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut prof = CommandEnrollmentProfile::default();
    let sample_bottom = synth_tone_pattern(&[(310.0, 0.16), (620.0, 0.16), (930.0, 0.16)], 0.12);
    let sample_up = synth_tone_pattern(&[(680.0, 0.22)], 0.12);
    prof.record_take(&tmp_dir, "scroll_bottom", &sample_bottom)
        .unwrap();
    prof.record_take(&tmp_dir, "scroll_up", &sample_up).unwrap();

    for misheard in &["不", "步", "花楼底铺"] {
        let ev = prof.match_utterance(&sample_bottom, "reading_orca_chat", misheard, false);
        assert!(
            ev.accepted && ev.best_cmd.as_deref() == Some("滚到底部"),
            "v6.1.3 FAIL: DTW must rescue scroll_bottom for misheard ASR '{}', got {:?}",
            misheard,
            ev
        );
    }
    for misheard_up in &["不", "网上", ""] {
        let ev = prof.match_utterance(&sample_up, "reading_orca_chat", misheard_up, false);
        assert!(
            ev.accepted && ev.best_cmd.as_deref() == Some("往上滚"),
            "v6.1.3 FAIL: DTW must rescue scroll_up for misheard ASR '{}', got {:?}",
            misheard_up,
            ev
        );
    }
    let ev_neg = prof.match_utterance(&sample_bottom, "reading_orca_chat", "不要到底", false);
    assert!(!ev_neg.accepted);

    // 4) Reading-state "算了" KWS misfire guard
    for bad_asr in &["", "网上", "花楼底铺", "不"] {
        assert_eq!(
            arbitrate_card_final_command_v613(
                bad_asr,
                &[],
                &[],
                None,
                None,
                None,
                None,
                Some("算了"),
                "reading_orca_chat"
            ),
            CardArbitrationOutcome::None,
            "v6.1.3 FAIL: KWS '算了' with unrelated ASR '{}' must NOT exit reading_orca_chat!",
            bad_asr
        );
    }
    let real_suanle = arbitrate_card_final_command_v613(
        "算了",
        &[],
        &[],
        None,
        None,
        None,
        None,
        Some("算了"),
        "reading_orca_chat",
    );
    assert!(matches!(
        real_suanle,
        CardArbitrationOutcome::Command(ref c, _) if c == "关闭" || c == "算了"
    ));

    // 5) Exact 2-char "底部" / "顶部" across reading & palette states
    for st in &["reading_orca_chat", "reviewing_needs_you", "command_palette"] {
        assert_eq!(
            parse_spoken_card_command("底部", st).as_deref(),
            Some("滚到底部")
        );
        assert_eq!(
            parse_spoken_card_command("顶部", st).as_deref(),
            Some("滚到顶部")
        );
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
