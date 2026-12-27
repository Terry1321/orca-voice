use crate::audio_pipeline::{
    arbitrate_card_final_command_v613, card_entry_guard_ms_for_state, CardArbitrationOutcome,
    CARD_ENTRY_GUARD_MS, CONFIRM_ENTRY_GUARD_MS,
};
use crate::cmd_enrollment::{
    effective_threshold_for_slug, evaluate_dtw_decision, CmdTakeTemplate,
    CommandEnrollmentProfile, EnrolledCommandEntry, CMD_ENROLL_SPECS,
};
use crate::command_parser::{is_command_allowed_in_state, parse_spoken_card_command};
use crate::config::{build_merged_cmd_keywords_file, AppConfig};
use crate::e2e_harness::default_eval_bots;
use crate::enrollment::{extract_log_mel_cmvn, EnrolledTemplate, EnrollmentProfile};
use crate::llama::LlamaServerManager;
use crate::orca_cli::{DispatchResult, NeedsYouItem};
use crate::state_machine::{
    KwsDispatchAction, ListeningFastAction, VoiceState, VoiceStateMachine,
};
use std::f32::consts::PI;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn synth_tone_pattern(freqs: &[(f32, f32)], amp: f32) -> Vec<f32> {
    let sr = 16000.0f32;
    let mut out = vec![0.0f32; 1600];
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
    out.resize(out.len() + 1600, 0.0f32);
    out
}

/// CE-V62-1 (P0 Bug 1):
/// `Listening` & `ListeningNeedsYouCustom` MUST NEVER fire `kws_fast_finish` or `kws_fast_needs_you`
/// or mid-speech switch/select. ONLY explicit 4-char escape phrases (`取消操作 / 关闭窗口 / 退出小冰 / 退出小卡`)
/// can exit `Listening`.
#[test]
fn ce_v62_1_listening_blocks_all_mid_speech_interrupts_allows_4char_escapes() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());

    let blocked_in_listening = [
        "说完了",
        "发出去",
        "确认发送",
        "发送",
        "查看待处理",
        "切换机器人",
        "换机器人",
        "第一个",
        "选一",
        "取消",
        "关闭",
        "退出",
        "算了",
        "取消发送",
    ];

    for st in &["listening", "listening_needs_you_custom"] {
        for kw in &blocked_in_listening {
            assert!(
                !is_command_allowed_in_state(kw, st),
                "CE-V62-1 FAIL: '{}' must be blocked in {}",
                kw,
                st
            );
        }
    }

    sm.wake_with_preselected_bot(10, bots[0].clone(), "ce_v62_1");
    sm.live_text = "就是我每天早上".to_string();
    sm.speech_started_in_listening = true;
    for kw in &blocked_in_listening {
        assert_eq!(
            sm.on_kws_listening_command(kw, 11),
            ListeningFastAction::None,
            "CE-V62-1 FAIL: mid-speech '{}' interrupted Listening!",
            kw
        );
        assert_eq!(sm.state, VoiceState::Listening);
        assert!(!sm.wetype_release_requested);
    }

    // Explicit 4-char escape phrases cleanly exit to Standby
    for (idx, esc) in ["取消操作", "关闭窗口", "退出小冰", "退出小卡"]
        .iter()
        .enumerate()
    {
        assert!(is_command_allowed_in_state(esc, "listening"));
        assert!(is_command_allowed_in_state(esc, "listening_needs_you_custom"));
        sm.wake_with_preselected_bot(20 + idx as u64, bots[0].clone(), "ce_v62_1_esc");
        assert_eq!(
            sm.on_kws_listening_command(esc, 30 + idx as u64),
            ListeningFastAction::CancelStandby,
            "CE-V62-1 FAIL: escape '{}' did not exit Listening",
            esc
        );
        assert_eq!(sm.state, VoiceState::Standby);
    }
}

/// CE-V62-2 (P0 Bug 2):
/// 1) `CONFIRM_ENTRY_GUARD_MS == 800` protects `PreviewConfirm` & `ConfirmingNeedsYouReply` from tail bleed.
/// 2) ALL bots (normal & high-risk) require full 4-char `确认发送` via non-empty ASR + `!has_negation_or_edit_intent`.
/// 3) Empty ASR, bare 2-char `发送`/`发出去`, negated `不要确认发送`, and ANY DTW send are strictly blocked.
#[test]
fn ce_v62_2_preview_confirm_800ms_guard_unified_querenfasong_no_empty_asr_no_dtw() {
    assert_eq!(CONFIRM_ENTRY_GUARD_MS, 800);
    assert_eq!(CARD_ENTRY_GUARD_MS, 250);
    assert_eq!(card_entry_guard_ms_for_state(VoiceState::PreviewConfirm), 800);
    assert_eq!(
        card_entry_guard_ms_for_state(VoiceState::ConfirmingNeedsYouReply),
        800
    );
    assert_eq!(card_entry_guard_ms_for_state(VoiceState::CommandPalette), 250);

    for st in &["preview_confirm", "confirming_needs_you_reply"] {
        // Bare 2-char send & negation strictly rejected by parser and state whitelist
        for rejected in &[
            "发送",
            "发出去",
            "发吧",
            "发送吧",
            "直接发",
            "确认",
            "确认一下",
            "不要确认发送",
            "先别确认发送",
            "确认发送之前先改一下",
            "别发",
        ] {
            assert_eq!(
                parse_spoken_card_command(rejected, st),
                None,
                "CE-V62-2 FAIL: parser accepted '{}' in {}",
                rejected,
                st
            );
        }
        assert!(!is_command_allowed_in_state("发送", st));
        assert!(!is_command_allowed_in_state("发出去", st));
        assert!(is_command_allowed_in_state("确认发送", st));

        // Empty ASR + deferred KWS `@确认发送` or `@发送` MUST NEVER trigger send!
        assert_eq!(
            arbitrate_card_final_command_v613("", &[], &[], Some("确认发送"), None, None, None, None, st),
            CardArbitrationOutcome::None,
            "CE-V62-2 FAIL: empty ASR triggered send in {}!",
            st
        );
        assert_eq!(
            arbitrate_card_final_command_v613("", &[], &[], Some("发送"), None, None, None, None, st),
            CardArbitrationOutcome::None
        );
        // Bare 2-char ASR "发送" even with KWS `@发送` or `@确认发送` MUST NEVER trigger send!
        assert_eq!(
            arbitrate_card_final_command_v613("发送", &[], &[], Some("确认发送"), None, None, None, None, st),
            CardArbitrationOutcome::None
        );
        assert_eq!(
            arbitrate_card_final_command_v613("不要确认发送", &[], &[], Some("确认发送"), None, None, None, None, st),
            CardArbitrationOutcome::None
        );

        // Full 4-char "确认发送" succeeds via streaming_asr
        assert_eq!(
            arbitrate_card_final_command_v613("确认发送", &[], &[], Some("确认发送"), None, None, None, None, st),
            CardArbitrationOutcome::Command("确认发送".to_string(), "streaming_asr")
        );
    }

    // State machine rejects bare "发送" even on NON-high-risk bot (bots[0] = 主助理)!
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    assert!(!cfg.is_high_risk(&bots[0].name));
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots.clone());
    sm.pending_prompt = "测试正文".to_string();
    sm.enter_preview_confirm(bots[0].clone());

    let (_, bare_act) = sm.on_kws_command("发送", sm.epoch + 1);
    assert!(matches!(bare_act, KwsDispatchAction::None));
    assert_eq!(sm.state, VoiceState::PreviewConfirm);

    let (_, ok_act) = sm.on_kws_command("确认发送", sm.epoch + 1);
    assert!(matches!(ok_act, KwsDispatchAction::SendBot(_, ref b, ref m) if b.name == "主助理" && m == "测试正文"));
    assert_eq!(sm.state, VoiceState::Sending);
}

/// CE-V62-3 (Feature 1 migration & custom keywords):
/// 1) Legacy `profile.json` (`wake_word="小卡同学"`) gracefully degrades to `None` (`wake_enrolled=false`)
///    without deleting `profile.json` or touching `enrollment/commands/`.
/// 2) Legacy `cmd_profiles.json` containing historical `send` entry loads smoothly, ignores `send` at runtime,
///    and 100% preserves the remaining 11 navigation commands.
/// 3) Local `keywords_custom.txt` valid lines merge safely while skipping comments/blank/invalid tokens.
#[test]
fn ce_v62_3_legacy_wake_profile_migration_cmd_send_compat_and_custom_keywords() {
    let base_tmp = std::env::temp_dir().join(format!("orcavoice_v62_ce3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base_tmp);
    let enroll_dir = base_tmp.join("enrollment");
    let cmd_dir = enroll_dir.join("commands");
    std::fs::create_dir_all(&cmd_dir).unwrap();

    // 1) Write legacy "小卡同学" wake profile
    let dummy_frames = vec![[0.0f32; 32]; 10];
    let legacy_wake = EnrollmentProfile {
        wake_word: "小卡同学".to_string(),
        created_at: "2026-01-01T00:00:00+08:00".to_string(),
        templates: (1..=3)
            .map(|i| EnrolledTemplate {
                index: i,
                wav_file: format!("wake_{}.wav", i),
                duration_sec: 0.9,
                raw_rms: 0.02,
                frames: dummy_frames.clone(),
            })
            .collect(),
        self_similarities: vec![0.85, 0.86, 0.84],
        dtw_threshold: 0.72,
        min_dur_sec: 0.8,
        max_dur_sec: 1.0,
        median_raw_rms: 0.02,
        calibrated_speech_floor: 0.0005,
        kws_self_check_hits: 3,
    };
    legacy_wake.save(&enroll_dir).unwrap();

    // Loading for "小冰小冰" MUST return None (graceful downgrade) WITHOUT deleting legacy profile.json!
    assert!(EnrollmentProfile::load_for_wake_word(&enroll_dir, "小冰小冰").is_none());
    assert!(enroll_dir.join("profile.json").exists());
    // Loading for matching wake_word "小卡同学" still parses cleanly
    assert!(EnrollmentProfile::load_for_wake_word(&enroll_dir, "小卡同学").is_some());

    // 2) Legacy cmd_profiles.json containing historical `send` + `ord1` + `scroll_up`
    assert_eq!(CMD_ENROLL_SPECS.len(), 11);
    assert!(CMD_ENROLL_SPECS.iter().all(|s| s.slug != "send"));

    let sample_send = synth_tone_pattern(&[(440.0, 0.16), (1320.0, 0.16)], 0.12);
    let sample_ord1 = synth_tone_pattern(&[(320.0, 0.14), (780.0, 0.14), (520.0, 0.14)], 0.12);
    let sample_up = synth_tone_pattern(&[(680.0, 0.22)], 0.12);

    let legacy_cmd_prof = CommandEnrollmentProfile {
        version: 1,
        updated_at: "2026-01-01T00:00:00+08:00".to_string(),
        commands: vec![
            EnrolledCommandEntry {
                slug: "send".to_string(),
                label: "发送".to_string(),
                canonical_cmd: "发送".to_string(),
                takes: vec![CmdTakeTemplate {
                    wav_file: "send_1.wav".to_string(),
                    duration_sec: 0.32,
                    raw_rms: 0.06,
                    frames: extract_log_mel_cmvn(&sample_send),
                }],
                threshold: 0.42,
            },
            EnrolledCommandEntry {
                slug: "ord1".to_string(),
                label: "第一个".to_string(),
                canonical_cmd: "第一个".to_string(),
                takes: vec![CmdTakeTemplate {
                    wav_file: "ord1_1.wav".to_string(),
                    duration_sec: 0.42,
                    raw_rms: 0.06,
                    frames: extract_log_mel_cmvn(&sample_ord1),
                }],
                threshold: 0.36,
            },
            EnrolledCommandEntry {
                slug: "scroll_up".to_string(),
                label: "上".to_string(),
                canonical_cmd: "往上滚".to_string(),
                takes: vec![CmdTakeTemplate {
                    wav_file: "scroll_up_1.wav".to_string(),
                    duration_sec: 0.22,
                    raw_rms: 0.06,
                    frames: extract_log_mel_cmvn(&sample_up),
                }],
                threshold: 0.40,
            },
        ],
    };
    legacy_cmd_prof.save(&cmd_dir).unwrap();

    let loaded_cmd = CommandEnrollmentProfile::load(&cmd_dir);
    // Counts only valid 11-spec entries (ord1 + scroll_up = 2, ignores legacy send!)
    assert_eq!(loaded_cmd.enrolled_count(), 2);
    // Runtime match NEVER triggers "发送" in preview_confirm even with exact send PCM!
    let ev_send = loaded_cmd.match_utterance(&sample_send, "preview_confirm", "", false);
    assert!(!ev_send.accepted, "CE-V62-3 FAIL: legacy send DTW triggered!");
    // Remaining navigation commands work 100% intact!
    let ev_ord1 = loaded_cmd.match_utterance(&sample_ord1, "command_palette", "", false);
    assert!(ev_ord1.accepted && ev_ord1.best_cmd.as_deref() == Some("第一个"));
    let ev_up = loaded_cmd.match_utterance(&sample_up, "reading_orca_chat", "", false);
    assert!(ev_up.accepted && ev_up.best_cmd.as_deref() == Some("往上滚"));

    // 3) Personal keywords_custom.txt safe merge with token validation
    let base_kw = base_tmp.join("keywords_cmd.txt");
    let custom_kw = base_tmp.join("keywords_custom.txt");
    let tokens_f = base_tmp.join("tokens.txt");
    let merged_out = base_tmp.join("keywords_cmd.merged.txt");
    std::fs::write(&tokens_f, "x 1\niǎo 2\nb 3\nīng 4\ng 5\nuān 6\n").unwrap();
    std::fs::write(&base_kw, "g uān b ì :2.3 #0.20 @关闭\n").unwrap();
    std::fs::write(
        &custom_kw,
        "\u{feff}# comment line\n\n// another comment\nx iǎo b īng :2.2 #0.20 @自定义别名\nBADTOKEN x iǎo :2.0 @非法行\n",
    )
    .unwrap();

    let (eff_path, added) =
        build_merged_cmd_keywords_file(&base_kw, &[custom_kw], Some(&tokens_f), &merged_out)
            .unwrap();
    assert_eq!(eff_path, merged_out);
    assert_eq!(added, 1);
    let merged_txt = std::fs::read_to_string(&merged_out).unwrap();
    assert!(merged_txt.contains("@关闭"));
    assert!(merged_txt.contains("@自定义别名"));
    assert!(!merged_txt.contains("BADTOKEN"));

    let _ = std::fs::remove_dir_all(&base_tmp);
}

/// CE-V62-4 (Feature 1 high-advantage single-char scroll DTW):
/// Base threshold `0.40` preserved; `往上滚`/`往下滚` with `best_dist <= 0.58` AND
/// `(second_dist - best_dist) >= 0.12` passes (`0.57 vs 0.77`), while tight margin (`0.57 vs 0.62`),
/// over-limit (`0.59 vs 0.85`), non-scroll commands (`第一个`), or single-candidate (`None`) are rejected.
#[test]
fn ce_v62_4_single_char_scroll_high_advantage_dtw_boundaries() {
    assert!((effective_threshold_for_slug("scroll_up", 0.32) - 0.40).abs() < 1e-5);
    assert!((effective_threshold_for_slug("scroll_down", 0.32) - 0.40).abs() < 1e-5);

    // High-advantage pass: 0.57 vs 0.77 (gap 0.20 >= 0.12, dist <= 0.58)
    let (acc_up, ha_up, _) = evaluate_dtw_decision("往上滚", 0.57, 0.40, Some("往下滚"), 0.77);
    assert!(acc_up && ha_up, "0.57 vs 0.77 on 往上滚 must pass via high-advantage!");

    let (acc_down, ha_down, _) = evaluate_dtw_decision("往下滚", 0.572, 0.40, Some("往上滚"), 0.772);
    assert!(acc_down && ha_down, "0.572 vs 0.772 on 往下滚 must pass via high-advantage!");

    // Tight margin reject: 0.57 vs 0.62 (gap 0.05 < 0.12)
    let (acc_tight, _, _) = evaluate_dtw_decision("往上滚", 0.57, 0.40, Some("往下滚"), 0.62);
    assert!(!acc_tight, "0.57 vs 0.62 (gap 0.05) must be REJECTED!");

    // Above 0.58 cap reject: 0.59 vs 0.85
    let (acc_high, _, _) = evaluate_dtw_decision("往上滚", 0.59, 0.40, Some("往下滚"), 0.85);
    assert!(!acc_high, "0.59 > 0.58 must be REJECTED!");

    // Non-scroll command (e.g. 第一个) MUST NOT use single-char high-advantage rule!
    let (acc_ord, _, _) = evaluate_dtw_decision("第一个", 0.57, 0.36, Some("第二个"), 0.77);
    assert!(!acc_ord, "non-scroll command must NOT get 0.58 high-advantage!");

    // Single candidate with no competitor (second_cmd = None) must NOT pass above 0.40!
    let (acc_solo, _, _) = evaluate_dtw_decision("往上滚", 0.57, 0.40, None, 2.0);
    assert!(!acc_solo, "single candidate without competitor must not pass > 0.40!");
}

/// CE-V62-5 (Feature 2 continuous conversation state machine):
/// 1) `ReadingOrcaChat -> Listening -> Send -> Toast(2s) -> ReadingOrcaChat` (zero WeType).
/// 2) `CommandPalette -> Listening -> Send -> Toast(2s) -> CommandPalette(continuous, 30s)` -> idle -> Standby.
/// 3) `continuous_listen_sec = 0` -> `Toast(2s)` immediately returns to `Standby`.
/// 4) Legacy `settings.json` missing `continuous_listen_sec` defaults to `30` and migrates `小卡同学` -> `小冰小冰`.
#[test]
fn ce_v62_5_continuous_conversation_state_machine_and_config_migration() {
    // Legacy config migration check
    let legacy_json = r#"{"config_version":6,"wake_word":"小卡同学"}"#;
    let (migrated_cfg, migrated) = AppConfig::migrate_from_json_str(legacy_json).unwrap();
    assert!(migrated);
    assert_eq!(migrated_cfg.wake_word, "小冰小冰");
    assert_eq!(migrated_cfg.continuous_listen_sec, 30);

    let cfg = AppConfig::default();
    assert_eq!(cfg.wake_word, "小冰小冰");
    assert_eq!(cfg.continuous_listen_sec, 30);
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));

    // Path 1: ReadingOrcaChat -> 回复 -> Listening -> WetypeFinal -> PreviewConfirm -> 确认发送 -> Toast -> ReadingOrcaChat
    {
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.enter_reading_orca_chat(10, Some(bots[4].clone()), "test_read");
        assert!(sm.start_speak_from_reading(11, "test_reply"));
        assert_eq!(sm.state, VoiceState::Listening);
        sm.on_wetype_final("帮我看一下构建状态", 11);
        assert_eq!(sm.state, VoiceState::PreviewConfirm);
        let (ep, _, _) = sm.prepare_confirmed_send("帮我看一下构建状态", sm.epoch).unwrap();
        assert!(sm.on_send_finished(
            ep,
            DispatchResult {
                ok: true,
                dry_run: true,
                command_preview: String::new(),
                message: "已发送给 开发助手".to_string(),
            }
        ));
        assert_eq!(sm.state, VoiceState::Toast);

        let t_after_toast = Instant::now() + Duration::from_millis(2200);
        let (chg, _) = sm.tick_at(t_after_toast, false);
        assert!(chg);
        assert_eq!(sm.state, VoiceState::ReadingOrcaChat);
        assert!(!sm.wetype_active);
        assert_eq!(
            sm.reading_bot.as_ref().map(|b| b.name.as_str()),
            Some("开发助手")
        );
    }

    // Path 2: CommandPalette -> Listening -> Send -> Toast -> CommandPalette(continuous_mode=true, 30s) -> 31s -> Standby
    {
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.wake_command_palette(20, false, "test_pal");
        assert!(!sm.continuous_mode);
        sm.wake_with_preselected_bot(21, bots[0].clone(), "palette_select:第一个");
        sm.on_wetype_final("整理今天的测试报告", 21);
        assert_eq!(sm.state, VoiceState::PreviewConfirm);
        let (ep, _, _) = sm.prepare_confirmed_send("整理今天的测试报告", sm.epoch).unwrap();
        assert!(sm.on_send_finished(
            ep,
            DispatchResult {
                ok: true,
                dry_run: true,
                command_preview: String::new(),
                message: "已发送给 主助理".to_string(),
            }
        ));
        assert_eq!(sm.state, VoiceState::Toast);

        let t_toast_done = Instant::now() + Duration::from_millis(2200);
        let (chg, _) = sm.tick_at(t_toast_done, false);
        assert!(chg);
        assert_eq!(sm.state, VoiceState::CommandPalette);
        assert!(sm.continuous_mode);
        assert!(!sm.wetype_active);
        assert_eq!(sm.snapshot().continuous_timeout_sec, 30);

        let entered = sm.last_activity_at;
        let (chg_29, _) = sm.tick_at(entered + Duration::from_secs(29), false);
        assert!(!chg_29);
        assert_eq!(sm.state, VoiceState::CommandPalette);

        let (chg_31, _) = sm.tick_at(entered + Duration::from_secs(31), false);
        assert!(chg_31);
        assert_eq!(sm.state, VoiceState::Standby);
        assert!(!sm.continuous_mode);
    }

    // Path 3: Needs-You last item sent -> Toast -> CommandPalette(continuous) -> voice "关闭" immediately -> Standby
    {
        let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), bots.clone());
        sm.needs_you_items = vec![NeedsYouItem {
            environment: "local".to_string(),
            host_label: "本机".to_string(),
            bot_name: "主助理".to_string(),
            high_risk: false,
            number: 1,
            event_id: "ev1".to_string(),
            title: "测试批复".to_string(),
            context: String::new(),
            prompt: "是否继续？".to_string(),
            multi: false,
            options: vec![],
            decisions: vec![],
        }];
        sm.needs_you_index = 0;
        sm.needs_you_reply_text = "同意".to_string();
        sm.enter_confirming_needs_you_reply("test_ny");
        let (ep, _, _) = sm.prepare_needs_you_send("同意", sm.epoch).unwrap();
        assert!(sm.on_needs_you_send_finished(
            ep,
            DispatchResult {
                ok: true,
                dry_run: true,
                command_preview: String::new(),
                message: "已回复".to_string(),
            }
        ));
        assert_eq!(sm.state, VoiceState::Toast);
        let (chg, _) = sm.tick_at(Instant::now() + Duration::from_millis(2200), false);
        assert!(chg);
        assert_eq!(sm.state, VoiceState::CommandPalette);
        assert!(sm.continuous_mode);
        let (close_chg, _) = sm.on_kws_command("关闭", sm.epoch + 1);
        assert!(close_chg);
        assert_eq!(sm.state, VoiceState::Standby);
    }

    // Path 4: continuous_listen_sec == 0 -> Toast immediately returns to Standby!
    {
        let cfg_off = AppConfig {
            continuous_listen_sec: 0,
            ..cfg
        };
        let mut sm = VoiceStateMachine::new(cfg_off, Arc::clone(&llama), bots.clone());
        sm.wake_command_palette(40, false, "test_off");
        sm.wake_with_preselected_bot(41, bots[0].clone(), "palette_select:第一个");
        sm.on_wetype_final("测试关闭连续对话", 41);
        let (ep, _, _) = sm.prepare_confirmed_send("测试关闭连续对话", sm.epoch).unwrap();
        assert!(sm.on_send_finished(
            ep,
            DispatchResult {
                ok: true,
                dry_run: true,
                command_preview: String::new(),
                message: "已发送".to_string(),
            }
        ));
        assert_eq!(sm.state, VoiceState::Toast);
        let (chg, _) = sm.tick_at(Instant::now() + Duration::from_millis(2200), false);
        assert!(chg);
        assert_eq!(sm.state, VoiceState::Standby);
    }
}
