use crate::audio::{load_wav_16k, MicCapture, FRAME_SAMPLES};
use crate::audio_pipeline::{AudioAction, AudioPipeline, AudioPipelineContext};
use crate::config::AppConfig;
use crate::enrollment::EnrollmentProfile;
use crate::ipc::{
    AudioLevelEvent, DictationChannelEvent, IpcBroadcaster, ReleaseWetypeEvent, UiCommand,
};
use crate::llama::LlamaServerManager;
use crate::orca_cli::{BotEntry, DispatchResult, NeedsYouFetchResult, NeedsYouItem, OrcaCli};
use crate::sensevoice::LazySenseVoiceManager;
use crate::sherpa_ffi::{KeywordSpotter, SherpaLib, SileroVad, StreamingAsr};
use crate::state_machine::{KwsDispatchAction, ListeningFastAction, VoiceState, VoiceStateMachine};
use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

pub fn default_eval_bots(cfg: &AppConfig) -> Vec<BotEntry> {
    let raw = vec![
        ("1", "主助理", "本机日常配置", None, "本机"),
        ("2", "OpsBot", "自动化运维部署", Some("Remote-Server"), "Remote-Server"),
        ("3", "研究助手", "技术调研与复盘", Some("Workstation-B"), "Workstation-B"),
        ("4", "运维助手", "环境监控与巡检", Some("Workstation-B"), "Workstation-B"),
        ("5", "开发助手", "研发任务推进", Some("Workstation-B"), "Workstation-B"),
        ("6", "助理", "轻量日常事务", Some("Workstation-B"), "Workstation-B"),
    ];
    raw.into_iter()
        .enumerate()
        .map(|(i, (id, name, spec, srv, loc))| BotEntry {
            index: i + 1,
            id: id.to_string(),
            name: name.to_string(),
            specialty: spec.to_string(),
            server_on: srv.map(|s| s.to_string()),
            location_label: loc.to_string(),
            high_risk: cfg.is_high_risk(name),
        })
        .collect()
}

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

fn build_production_pipeline(cfg: &AppConfig) -> Result<(Arc<SherpaLib>, AudioPipeline), String> {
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
    let effective_cmd_kw = cfg.resolve_effective_cmd_keywords_path();
    let effective_cmd_kw_str = effective_cmd_kw.to_string_lossy().to_string();
    let kws_cmd = KeywordSpotter::new(
        Arc::clone(&lib),
        &cfg.kws_encoder,
        &cfg.kws_decoder,
        &cfg.kws_joiner,
        &cfg.kws_tokens,
        &effective_cmd_kw_str,
        cfg.kws_score,
        cfg.kws_threshold,
        1,
    )?;
    let asr_live = StreamingAsr::new(
        Arc::clone(&lib),
        &cfg.asr_encoder,
        &cfg.asr_decoder,
        &cfg.asr_joiner,
        &cfg.asr_tokens,
        2,
    )?;
    let vad = SileroVad::new(
        Arc::clone(&lib),
        &cfg.silero_vad_model,
        cfg.vad_threshold,
        cfg.vad_min_silence_sec,
        cfg.vad_min_speech_sec,
        30.0,
    )?;
    let pipe = AudioPipeline::new(cfg, vad, kws_wake, kws_cmd, Some(asr_live));
    Ok((lib, pipe))
}

pub fn run_ordinal_matrix_only(cfg: &AppConfig) -> Result<(), String> {
    let (_lib, mut pipe) = build_production_pipeline(cfg)?;
    let mut sim_now = Instant::now();
    crate::ordinal_eval::run_ordinal_confusion_matrix(&mut pipe, &mut sim_now)
}

fn build_with_second_opinion(
    cfg: &AppConfig,
) -> Result<(AudioPipeline, LazySenseVoiceManager), String> {
    let (lib, pipe) = build_production_pipeline(cfg)?;
    let second = LazySenseVoiceManager::new(
        lib,
        cfg.sensevoice_model.clone(),
        cfg.sensevoice_tokens.clone(),
        cfg.sensevoice_idle_unload_sec,
    );
    Ok((pipe, second))
}

pub fn run_app_switch_audio_only(cfg: &AppConfig) -> Result<(), String> {
    let (mut pipe, mut second) = build_with_second_opinion(cfg)?;
    crate::app_switch_eval::run_app_switch_audio(cfg, &mut pipe, &mut second)
}

pub fn run_v631_audio_only(cfg: &AppConfig) -> Result<(), String> {
    let (mut pipe, mut second) = build_with_second_opinion(cfg)?;
    crate::app_control_eval::run_control_audio(cfg, &mut pipe, &mut second)
}

/// Gate 1 (CE-1 + CE-2 + AC-1 + AC-2 + SenseVoiceSmall):
/// 100% production `AudioPipeline::process_audio_frame` path — ZERO `flush_offline()`, ZERO VAD bypass!
pub fn run_gate1_audio(cfg: &AppConfig) -> Result<(), String> {
    println!("=== GATE 1: 100% Production Audio Pipeline (CE-1 + CE-2 + SenseVoice) ===");
    let (lib, mut pipe) = build_production_pipeline(cfg)?;
    let enroll_dir = AppConfig::enrollment_dir();
    let profile = EnrollmentProfile::load_for_wake_word(&enroll_dir, &cfg.wake_word);
    println!(
        "Enrollment profile loaded: {}",
        profile.is_some()
    );

    // 1A) Wake recall across 4 volume scales (0.25x, 0.5x, 1.0x, 2.0x) with 1.5s pre-noise (rms=0.0005)
    let scales: [f32; 4] = [0.25, 0.5, 1.0, 2.0];
    let mut wake_hits = 0usize;
    let mut wake_total = 0usize;
    let mut scale_2x_hits = 0usize;
    let mut max_agc_gain_seen = 1.0f32;
    let mut max_vad_gain_seen = 1.0f32;

    let mut sim_now = Instant::now();
    for &scale in &scales {
        for idx in 1..=3 {
            let wav_path = enroll_dir.join(format!("wake_{}.wav", idx));
            if !wav_path.exists() {
                return Err(format!("Missing enrollment wav: {:?}", wav_path));
            }
            let raw = load_wav_16k(&wav_path.to_string_lossy())?;
            pipe.reset_for_state_change(true);

            // 1.5s room noise (rms=0.0005) + scaled wake audio + 0.8s trailing room noise
            let mut stream = deterministic_room_noise(24000, 0.0005, (idx as u64) * 97 + (scale * 100.0) as u64);
            stream.extend(raw.iter().map(|&s| (s * scale).clamp(-0.99, 0.99)));
            stream.extend(deterministic_room_noise(12800, 0.0004, (idx as u64) * 31));

            let mut woke_how = String::new();
            let ctx = AudioPipelineContext {
                state: VoiceState::Standby,
                settings_visible: false,
                fallback_asr_recording: false,
                enroll_profile: profile.as_ref(),
                cmd_enroll_profile: None,
                high_risk_confirm: false,
                bots: &[],
            };
            for chunk in stream.chunks(FRAME_SAMPLES) {
                let mut f = chunk.to_vec();
                if f.len() < FRAME_SAMPLES {
                    f.resize(FRAME_SAMPLES, 0.0);
                }
                sim_now += Duration::from_millis(32);
                let out = pipe.process_audio_frame(&f, sim_now, &ctx);
                max_agc_gain_seen = max_agc_gain_seen.max(out.stats.agc_gain);
                max_vad_gain_seen = max_vad_gain_seen.max(out.stats.vad_gain);
                match out.action {
                    AudioAction::WakeKws { keyword, .. } => {
                        woke_how = format!("KWS({})", keyword);
                        break;
                    }
                    AudioAction::WakeDtw { avg_score, .. } => {
                        woke_how = format!("DTW({:.3})", avg_score);
                        break;
                    }
                    _ => {}
                }
            }
            wake_total += 1;
            let ok = !woke_how.is_empty();
            if ok {
                wake_hits += 1;
                if (scale - 2.0).abs() < 0.01 {
                    scale_2x_hits += 1;
                }
            }
            println!(
                "  [Wake] wake_{}.wav @ {:.2}x + 1.5s noise => {} ({})",
                idx,
                scale,
                if ok { "HIT" } else { "MISS" },
                if ok { &woke_how } else { "none" }
            );
        }
    }

    println!(
        "  [CE-1 Summary] wake_recall={}/{} ({:.1}%), 2.0x_hits={}/3, max_agc_gain={:.2} (cap={:.1}), max_vad_gain={:.2} (cap=6.0)",
        wake_hits,
        wake_total,
        (wake_hits as f32 * 100.0) / wake_total as f32,
        scale_2x_hits,
        max_agc_gain_seen,
        cfg.agc_max_gain,
        max_vad_gain_seen
    );

    if max_agc_gain_seen > cfg.agc_max_gain + 0.05 {
        return Err(format!(
            "CE-1 FAIL: max_agc_gain {:.2} exceeded cfg.agc_max_gain {:.2}",
            max_agc_gain_seen, cfg.agc_max_gain
        ));
    }
    if max_vad_gain_seen > 6.05 {
        return Err(format!(
            "CE-1 FAIL: max_vad_gain {:.2} exceeded 6.0",
            max_vad_gain_seen
        ));
    }
    if scale_2x_hits < 3 {
        return Err(format!("CE-1 FAIL: 2.0x wake hits {}/3 < 3", scale_2x_hits));
    }
    if wake_hits < 11 {
        return Err(format!(
            "AC-1 FAIL: 4-scale wake recall {}/12 < 11/12",
            wake_hits
        ));
    }

    // 1B) Negative speech interference + 30s simulated ambient noise -> 0 false wakes
    let test_dir = AppConfig::test_audio_dir();
    let neg_files = [
        "neg_1_weather.wav",
        "neg_2_xiaoai.wav",
        "neg_3_friend.wav",
        "neg_4_orca.wav",
        "neg_5_daily.wav",
        "neg_6_xiaodu.wav",
    ];
    let mut false_wakes = 0usize;
    let standby_ctx = AudioPipelineContext {
        state: VoiceState::Standby,
        settings_visible: false,
        fallback_asr_recording: false,
        enroll_profile: profile.as_ref(),
        cmd_enroll_profile: None,
        high_risk_confirm: false,
        bots: &[],
    };
    for nf in &neg_files {
        let p = test_dir.join(nf);
        if !p.exists() {
            continue;
        }
        pipe.reset_for_state_change(true);
        let mut samples = load_wav_16k(&p.to_string_lossy())?;
        samples.extend(vec![0.0f32; 16000]);
        for chunk in samples.chunks(FRAME_SAMPLES) {
            let mut f = chunk.to_vec();
            if f.len() < FRAME_SAMPLES {
                f.resize(FRAME_SAMPLES, 0.0);
            }
            sim_now += Duration::from_millis(32);
            let out = pipe.process_audio_frame(&f, sim_now, &standby_ctx);
            if matches!(out.action, AudioAction::WakeKws { .. } | AudioAction::WakeDtw { .. }) {
                false_wakes += 1;
                println!("  [NEG FALSE WAKE] {} -> {:?}", nf, out.action);
            }
        }
    }
    // 30s ambient room noise in Standby + 15s ambient room noise in CommandPalette
    pipe.reset_for_state_change(true);
    let noise_30s = deterministic_room_noise(16000 * 30, 0.00045, 777);
    for chunk in noise_30s.chunks(FRAME_SAMPLES) {
        sim_now += Duration::from_millis(32);
        let out = pipe.process_audio_frame(chunk, sim_now, &standby_ctx);
        if matches!(out.action, AudioAction::WakeKws { .. } | AudioAction::WakeDtw { .. }) {
            false_wakes += 1;
        }
    }
    pipe.reset_for_state_change(true);
    let pal_noise_ctx = AudioPipelineContext {
        state: VoiceState::CommandPalette,
        settings_visible: false,
        fallback_asr_recording: false,
        enroll_profile: None,
        cmd_enroll_profile: None,
        high_risk_confirm: false,
        bots: &[],
    };
    let mut noise_false_cmds = 0usize;
    let noise_15s = deterministic_room_noise(16000 * 15, 0.00045, 888);
    for chunk in noise_15s.chunks(FRAME_SAMPLES) {
        sim_now += Duration::from_millis(32);
        let out = pipe.process_audio_frame(chunk, sim_now, &pal_noise_ctx);
        if matches!(out.action, AudioAction::CardCommand { .. }) {
            noise_false_cmds += 1;
        }
    }
    println!(
        "  [Interference] false_wakes={}, palette_noise_false_cmds={}",
        false_wakes, noise_false_cmds
    );
    if false_wakes > 0 || noise_false_cmds > 0 {
        return Err(format!(
            "AC-1 FAIL: false_wakes={}, palette_noise_false_cmds={}",
            false_wakes, noise_false_cmds
        ));
    }

    // 1C) CE-2: 8 short command wavs through 100% production `process_audio_frame` (NO flush_offline!)
    // STRICT P1-2 assertions: hit keyword MUST match semantic whitelist AND captions MUST be non-empty!
    let cmd_cases: [(&str, VoiceState, &[&str]); 8] = [
        ("cmd_choice_diliu.wav", VoiceState::CommandPalette, &["第六", "第六个", "选六"]),
        ("cmd_exit_guanbi.wav", VoiceState::CommandPalette, &["关闭"]),
        ("cmd_exit_quxiao.wav", VoiceState::CommandPalette, &["取消", "关闭"]),
        ("cmd_exit_tuichu.wav", VoiceState::CommandPalette, &["退出", "关闭"]),
        ("cmd_send_querenfasong.wav", VoiceState::PreviewConfirm, &["确认发送"]),
        ("ctrl_4_cancel.wav", VoiceState::PreviewConfirm, &["取消", "关闭"]),
        ("ctrl_5_suanle.wav", VoiceState::PreviewConfirm, &["算了", "关闭"]),
        ("ctrl_6_chongshuo.wav", VoiceState::PreviewConfirm, &["重说"]),
    ];

    let mut cmd_hits = 0usize;
    for (fname, st, expected_allowed) in &cmd_cases {
        let p = test_dir.join(fname);
        if !p.exists() {
            return Err(format!("Missing test audio: {:?}", p));
        }
        pipe.reset_for_state_change(true);
        let mut samples = deterministic_room_noise(8000, 0.0002, 123);
        samples.extend(load_wav_16k(&p.to_string_lossy())?);
        // 0.7s natural silence after speaking so production 320ms silence -> 640ms tail flush runs naturally!
        samples.extend(deterministic_room_noise(11200, 0.00015, 456));

        let ctx = AudioPipelineContext {
            state: *st,
            settings_visible: false,
            fallback_asr_recording: false,
            enroll_profile: None,
            cmd_enroll_profile: None,
            high_risk_confirm: false,
            bots: &[],
        };
        let mut captions: Vec<String> = Vec::new();
        let mut matched: Option<(String, &'static str)> = None;
        for chunk in samples.chunks(FRAME_SAMPLES) {
            let mut f = chunk.to_vec();
            if f.len() < FRAME_SAMPLES {
                f.resize(FRAME_SAMPLES, 0.0);
            }
            sim_now += Duration::from_millis(32);
            let out = pipe.process_audio_frame(&f, sim_now, &ctx);
            if let Some(cap) = out.caption {
                if !cap.text.is_empty() {
                    captions.push(cap.text);
                }
            }
            if let AudioAction::CardCommand {
                keyword, source, ..
            } = out.action
            {
                matched = Some((keyword, source));
                break;
            }
        }
        let semantic_ok = matched
            .as_ref()
            .map(|(kw, _)| expected_allowed.contains(&kw.as_str()))
            .unwrap_or(false);
        let caption_ok = !captions.is_empty();
        if semantic_ok && caption_ok {
            cmd_hits += 1;
        }
        println!(
            "  [CE-2 Cmd] {} (allow={:?}) => hit={:?}, semantic_ok={}, captions={:?}",
            fname, expected_allowed, matched, semantic_ok, captions
        );
    }

    println!("  [CE-2 Summary] strict_short_cmd_hits={}/8", cmd_hits);
    if cmd_hits < 7 {
        return Err(format!("CE-2 FAIL: strict_short_cmd_hits={}/8 < 7/8", cmd_hits));
    }

    // 1C-2) P1-2, P1-3 & v6.2.0 P0-2: Anti-premature-send through 100% production `process_audio_frame`!
    // "确认一下", "发送之前我想再改一下", and bare 2-char "发送" in PreviewConfirm MUST produce ZERO outbound sends!
    let anti_send_files = [
        "anti_premature_queren_yixia.wav",
        "anti_premature_fasong_zhiqian.wav",
        "cmd_send_fasong.wav",
    ];
    for af in &anti_send_files {
        let p = test_dir.join(af);
        if !p.exists() {
            return Err(format!("Missing anti-premature WAV: {:?}", p));
        }
        pipe.reset_for_state_change(true);
        let mut samples = deterministic_room_noise(6400, 0.0002, 555);
        samples.extend(load_wav_16k(&p.to_string_lossy())?);
        samples.extend(deterministic_room_noise(12800, 0.00015, 666));
        let ctx = AudioPipelineContext {
            state: VoiceState::PreviewConfirm,
            settings_visible: false,
            fallback_asr_recording: false,
            enroll_profile: None,
            cmd_enroll_profile: None,
            high_risk_confirm: false,
            bots: &[],
        };
        let mut captions: Vec<String> = Vec::new();
        let mut premature_send: Option<(String, &'static str)> = None;
        for chunk in samples.chunks(FRAME_SAMPLES) {
            let mut f = chunk.to_vec();
            if f.len() < FRAME_SAMPLES {
                f.resize(FRAME_SAMPLES, 0.0);
            }
            sim_now += Duration::from_millis(32);
            let out = pipe.process_audio_frame(&f, sim_now, &ctx);
            if let Some(cap) = out.caption {
                if !cap.text.is_empty() {
                    captions.push(cap.text);
                }
            }
            if let AudioAction::CardCommand {
                keyword, source, ..
            } = out.action
            {
                if matches!(keyword.as_str(), "发送" | "发出去" | "确认发送") {
                    premature_send = Some((keyword, source));
                    break;
                }
            }
        }
        println!(
            "  [P1-3 Anti-Premature] {} => premature_send={:?}, captions={:?}",
            af, premature_send, captions
        );
        if let Some((kw, src)) = premature_send {
            return Err(format!(
                "P1-3 FAIL: {} prematurely fired '{}' via {}",
                af, kw, src
            ));
        }
    }

    // 1C-2b) v6.2.0 P0-2: 800ms PreviewConfirm entry guard swallows tail audio within 0..800ms!
    {
        let p = test_dir.join("cmd_send_querenfasong.wav");
        if p.exists() {
            let mut samples = load_wav_16k(&p.to_string_lossy())?;
            samples.truncate(16000 * 7 / 10); // 700ms audio strictly inside 800ms guard
            samples.extend(deterministic_room_noise(12800, 0.00015, 707));
            pipe.arm_confirm_entry_guard(sim_now);
            let ctx = AudioPipelineContext {
                state: VoiceState::PreviewConfirm,
                settings_visible: false,
                fallback_asr_recording: false,
                enroll_profile: None,
                cmd_enroll_profile: None,
                high_risk_confirm: false,
                bots: &[],
            };
            let mut leaked = false;
            for chunk in samples.chunks(FRAME_SAMPLES) {
                let mut f = chunk.to_vec();
                if f.len() < FRAME_SAMPLES {
                    f.resize(FRAME_SAMPLES, 0.0);
                }
                sim_now += Duration::from_millis(32);
                let out = pipe.process_audio_frame(&f, sim_now, &ctx);
                if matches!(out.action, AudioAction::CardCommand { .. }) {
                    leaked = true;
                    break;
                }
            }
            println!("  [v6.2.0 800ms Confirm Guard] leaked_inside_800ms={}", leaked);
            if leaked {
                return Err("v6.2.0 FAIL: audio inside 800ms confirm entry guard fired!".to_string());
            }
        }
    }

    // 1C-3) v6.0.2 Ordinal Confusion Matrix (20 WAVs: 7 #1 variants, 11 #2..#6, 2 non-ordinal confusers)
    crate::ordinal_eval::run_ordinal_confusion_matrix(&mut pipe, &mut sim_now)?;

    // 1D) End-to-End FallbackLocalAsr Closed Loop (P0-1 + P0-2 + P1-2):
    // Speech starts inside 0..1.2s probe window (pending) -> switches to fallback_local_asr WITHOUT losing samples
    // -> post_speech_silence -> begin_fallback_transcribe (4s tick does NOT kill cold ONNX!)
    // -> real LazySenseVoiceManager::transcribe -> on_wetype_final -> PreviewConfirm(len > 0)!
    {
        let bots = default_eval_bots(cfg);
        let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
        let mut sm = VoiceStateMachine::new(cfg.clone(), llama, bots.clone());
        sm.wake_with_preselected_bot(77, bots[0].clone(), "e2e_fallback_loop");
        sm.listening_started_at = Some(sim_now);
        sm.last_tick_at = Some(sim_now);
        pipe.reset_for_state_change(true);
        pipe.clear_fallback_buffer();

        let sv_wav = test_dir.join("ctrl_1_send.wav");
        let speech_wav = load_wav_16k(&sv_wav.to_string_lossy())?;
        // 0.25s silence + speech starting inside the first 1.2s probe window + 2.4s trailing silence
        let mut stream = deterministic_room_noise(4000, 0.0002, 901);
        stream.extend(&speech_wav);
        stream.extend(deterministic_room_noise(38400, 0.00015, 902));

        let loop_start = sim_now;
        let mut probe_switched = false;
        let mut release_triggered_at: Option<Instant> = None;

        for chunk in stream.chunks(FRAME_SAMPLES) {
            let mut f = chunk.to_vec();
            if f.len() < FRAME_SAMPLES {
                f.resize(FRAME_SAMPLES, 0.0);
            }
            sim_now += Duration::from_millis(32);
            let elapsed_ms = sim_now.saturating_duration_since(loop_start).as_millis();
            if !probe_switched && elapsed_ms >= 1150 {
                probe_switched = true;
                let ok_p = sm.on_wetype_probe_result(77, "fallback_local_asr", "sim_unavail");
                if !ok_p {
                    return Err("Fallback E2E FAIL: probe result rejected".to_string());
                }
            }
            let ctx = AudioPipelineContext {
                state: sm.state,
                settings_visible: false,
                fallback_asr_recording: sm.should_record_fallback(),
                enroll_profile: None,
                cmd_enroll_profile: None,
                high_risk_confirm: false,
                bots: &sm.bots,
            };
            let out = pipe.process_audio_frame(&f, sim_now, &ctx);
            let (_, rel) = sm.tick_at(sim_now, out.vad_speech);
            if let Some(reason) = rel {
                if reason == "post_speech_silence" {
                    release_triggered_at = Some(sim_now);
                    break;
                }
            }
        }
        let rel_t = release_triggered_at
            .ok_or_else(|| "Fallback E2E FAIL: post_speech_silence never triggered".to_string())?;
        let recorded = pipe.take_fallback_buffer();
        if recorded.len() < speech_wav.len() {
            return Err(format!(
                "P0-2 FAIL: pre-recorded fallback_buf truncated ({} < {} samples)",
                recorded.len(),
                speech_wav.len()
            ));
        }

        // Verify 15.0s fallback watchdog does NOT prematurely kill a 4.0s cold ONNX load (P0-1)!
        sm.begin_fallback_transcribe(rel_t);
        let (killed_at_4s, _) = sm.tick_at(rel_t + Duration::from_secs(4), false);
        if killed_at_4s || sm.state != VoiceState::Listening {
            return Err("P0-1 FAIL: 3s watchdog killed SenseVoiceSmall during 4s cold load!".to_string());
        }

        let mut sv = LazySenseVoiceManager::new(
            Arc::clone(&lib),
            cfg.sensevoice_model.clone(),
            cfg.sensevoice_tokens.clone(),
            cfg.sensevoice_idle_unload_sec,
        );
        let sv_text = sv.transcribe(&recorded)?;
        let _ = sm.on_wetype_final(&sv_text, 77);
        println!(
            "  [CE-5 E2E Fallback Closed-Loop] recorded_samples={} text='{}' final_state={:?} prompt_len={}",
            recorded.len(),
            sv_text,
            sm.state,
            sm.pending_prompt.chars().count()
        );
        if sm.state != VoiceState::PreviewConfirm || sm.pending_prompt.trim().is_empty() {
            return Err(format!(
                "CE-5 E2E FAIL: expected PreviewConfirm with non-empty text, got {:?} ('{}')",
                sm.state, sm.pending_prompt
            ));
        }
    }

    println!("=== GATE 1 PASS ===");
    Ok(())
}

/// Gate 1 Real WASAPI Mic Silence Test (30s) through 100% production `process_audio_frame`.
pub fn run_gate1_mic_silence(cfg: &AppConfig, seconds: u64) -> Result<(), String> {
    println!(
        "=== GATE 1 MIC SILENCE ({}s real WASAPI mic, production process_audio_frame) ===",
        seconds
    );
    let (_lib, mut pipe) = build_production_pipeline(cfg)?;
    let profile = EnrollmentProfile::load(&AppConfig::enrollment_dir());
    let (mic, rx) = MicCapture::start()?;
    println!("  Mic: '{}' @ {}Hz {}ch", mic.device_name, mic.sample_rate, mic.channels);

    let mut pending: Vec<f32> = Vec::with_capacity(FRAME_SAMPLES * 4);
    let mut false_wakes = 0u32;
    let mut false_cmds = 0u32;
    let mut total_frames = 0u64;
    let mut max_gain = 1.0f32;
    let start = Instant::now();
    let half = Duration::from_secs(seconds / 2);
    let target = Duration::from_secs(seconds);

    while start.elapsed() < target {
        let in_standby = start.elapsed() < half;
        let ctx = AudioPipelineContext {
            state: if in_standby {
                VoiceState::Standby
            } else {
                VoiceState::CommandPalette
            },
            settings_visible: false,
            fallback_asr_recording: false,
            enroll_profile: profile.as_ref(),
            cmd_enroll_profile: None,
            high_risk_confirm: false,
            bots: &[],
        };
        if let Ok((samples, _, _)) = rx.recv_timeout(Duration::from_millis(80)) {
            pending.extend_from_slice(&samples);
            while pending.len() >= FRAME_SAMPLES {
                let frame: Vec<f32> = pending.drain(0..FRAME_SAMPLES).collect();
                total_frames += 1;
                let out = pipe.process_audio_frame(&frame, Instant::now(), &ctx);
                max_gain = max_gain.max(out.stats.agc_gain);
                match out.action {
                    AudioAction::WakeKws { keyword, .. } => {
                        false_wakes += 1;
                        println!("  [MIC WAKE] kw={} raw_rms={:.5}", keyword, out.stats.raw_rms);
                    }
                    AudioAction::WakeDtw { avg_score, .. } => {
                        false_wakes += 1;
                        println!("  [MIC DTW] score={:.3} raw_rms={:.5}", avg_score, out.stats.raw_rms);
                    }
                    AudioAction::CardCommand { keyword, spoken_display, source } => {
                        false_cmds += 1;
                        println!(
                            "  [MIC CMD] kw={} display='{}' src={} raw_rms={:.5}",
                            keyword, spoken_display, source, out.stats.raw_rms
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    println!(
        "  Result: frames={}, max_gain={:.2}, false_wakes={}, false_cmds={}",
        total_frames, max_gain, false_wakes, false_cmds
    );
    if false_wakes > 0 || false_cmds > 0 {
        return Err(format!(
            "MIC SILENCE FAIL: false_wakes={}, false_cmds={}",
            false_wakes, false_cmds
        ));
    }
    println!("=== GATE 1 MIC SILENCE PASS ===");
    Ok(())
}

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
        if stale != crate::state_machine::WetypeFinalOutcome::None {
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
        let (_, bare_act) = sm.on_kws_command("发送", sm.epoch + 1);
        if !matches!(bare_act, KwsDispatchAction::None) {
            return Err("CE-4 FAIL: bare 2-char 发送 must be blocked in v6.2.0!".to_string());
        }
        let (changed, act) = sm.on_kws_command("确认发送", sm.epoch + 1);
        if !changed {
            return Err("CE-4 FAIL: voice 确认发送 did not trigger".to_string());
        }
        match act {
            KwsDispatchAction::SendBot(ep, _bot, body) => {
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
        let act = sm.on_kws_listening_command("说完了", 21);
        if act != ListeningFastAction::None {
            return Err(format!("v6.2.0 FAIL: mid-speech 说完了 returned {:?}", act));
        }
        let act_ny = sm.on_kws_listening_command("查看待处理", 22);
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
        if out != crate::state_machine::WetypeFinalOutcome::None
            || sm.state != VoiceState::PreviewConfirm
            || sm.selected_bot.as_ref().map(|b| b.name.as_str()) != Some("主助理")
            || sm.pending_prompt != sample_long_body
            || dt >= Duration::from_millis(50)
        {
            return Err(format!("CE-V61-1 FAIL: state={:?}, bot={:?}, dt={:?}", sm.state, sm.selected_bot, dt));
        }

        // CE-V61-2: OpenBotWindow state machine dispatch & OpeningBot 7s watchdog recovery
        sm.wake_command_palette(31, false, "ce_v61_2");
        let (chg, act) = sm.on_kws_command("打开:开发助手", 32);
        if !chg || sm.state != VoiceState::OpeningBot {
            return Err("CE-V61-2 FAIL: 打开:开发助手 did not enter OpeningBot".to_string());
        }
        match act {
            KwsDispatchAction::OpenBotWindow(ep, b) if ep == 32 && b.name == "开发助手" => {}
            other => return Err(format!("CE-V61-2 FAIL: unexpected action {:?}", other)),
        }
        let entered = sm.state_entered_at;
        let (wd_chg, _) = sm.tick_at(entered + Duration::from_secs(8), false);
        if !wd_chg || sm.state != VoiceState::Toast || sm.toast_ok {
            return Err("CE-V61-3 FAIL: OpeningBot 7s watchdog did not fail-closed to Toast".to_string());
        }
        // Error JSON strict rejection
        if crate::orca_open::parse_open_bot_json(r#"{"ok":false,"error":{"message":"Bot not found"}}"#).is_ok() {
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
