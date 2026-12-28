//! `--e2e-gate1-audio` and `--e2e-gate1-mic-silence`: wake word, silence, short commands, entry guard
//! and the dictation fallback, all through the production frame processor.
use super::listener::{room_noise, Listener};
use super::{default_eval_bots, ordinal};
use crate::config::AppConfig;
use crate::enrollment::EnrollmentProfile;
use crate::llama::LlamaServerManager;
use crate::session::{VoiceState, VoiceStateMachine};
use crate::wake_audio::capture::{load_wav_16k, MicCapture, FRAME_SAMPLES};
use crate::wake_audio::{AudioAction, ListenMode};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const STANDBY: ListenMode = ListenMode::Standby { sentences: false };

fn load(path: &Path) -> Result<Vec<f32>, String> {
    if !path.exists() {
        return Err(format!("missing test audio: {path:?}"));
    }
    load_wav_16k(&path.to_string_lossy())
}

/// Feeds sound in standby until something wakes, and returns what did.
fn wake_in(who: &mut Listener, samples: &[f32], profile: Option<&EnrollmentProfile>, gains: &mut (f32, f32)) -> Option<String> {
    for chunk in samples.chunks(FRAME_SAMPLES) {
        let mut frame = chunk.to_vec();
        frame.resize(FRAME_SAMPLES, 0.0);
        who.now += Duration::from_millis(32);
        let out = who.pipe.process_audio_frame(&frame, who.now, STANDBY, profile);
        gains.0 = gains.0.max(out.stats.agc_gain);
        gains.1 = gains.1.max(out.stats.vad_gain);
        if let AudioAction::Wake { how } = out.action {
            return Some(how);
        }
    }
    None
}

fn wake_word(cfg: &AppConfig, who: &mut Listener) -> Result<(), String> {
    let dir = AppConfig::enrollment_dir();
    let profile = EnrollmentProfile::load_for_wake_word(&dir, &cfg.wake_word);
    println!("Enrollment profile loaded: {}", profile.is_some());
    let (mut hits, mut loud_hits, mut gains) = (0, 0, (1.0, 1.0));
    for scale in [0.25f32, 0.5, 1.0, 2.0] {
        for idx in 1..=3u64 {
            let raw = load(&dir.join(format!("wake_{idx}.wav")))?;
            who.pipe.reset(true);
            let mut stream = room_noise(24000, 0.0005, idx * 97 + (scale * 100.0) as u64);
            stream.extend(raw.iter().map(|s| (s * scale).clamp(-0.99, 0.99)));
            stream.extend(room_noise(12800, 0.0004, idx * 31));
            let how = wake_in(who, &stream, profile.as_ref(), &mut gains);
            hits += usize::from(how.is_some());
            loud_hits += usize::from(how.is_some() && scale > 1.5);
            println!("  [Wake] wake_{idx}.wav @ {scale:.2}x + 1.5s noise => {how:?}");
        }
    }
    println!("  [Wake Summary] recall={hits}/12, 2.0x={loud_hits}/3, max_agc={:.2}, max_vad_gain={:.2}", gains.0, gains.1);
    if gains.0 > cfg.agc_max_gain + 0.05 || gains.1 > 6.05 {
        return Err(format!("GAIN FAIL: agc {:.2} (cap {}), vad {:.2} (cap 6)", gains.0, cfg.agc_max_gain, gains.1));
    }
    if hits < 12 {
        return Err(format!("WAKE FAIL: {hits}/12"));
    }

    let mut false_wakes = 0;
    for name in ["1_weather", "2_xiaoai", "3_friend", "4_orca", "5_daily", "6_xiaodu"] {
        who.pipe.reset(true);
        let mut samples = load(&AppConfig::test_audio_dir().join(format!("neg_{name}.wav")))?;
        samples.resize(samples.len() + 16000, 0.0);
        if let Some(how) = wake_in(who, &samples, profile.as_ref(), &mut gains) {
            false_wakes += 1;
            println!("  [FALSE WAKE] neg_{name}.wav {how}");
        }
    }
    who.pipe.reset(true);
    let noise = wake_in(who, &room_noise(16000 * 30, 0.00045, 777), profile.as_ref(), &mut gains);
    false_wakes += usize::from(noise.is_some());
    who.pipe.reset(true);
    let on_card = who.hear(&room_noise(16000 * 15, 0.00045, 888), VoiceState::CommandPalette)?;
    println!("  [Interference] false_wakes={false_wakes}, noise on a card={on_card:?}");
    if false_wakes > 0 || !on_card.got.is_empty() {
        return Err(format!("INTERFERENCE FAIL: false_wakes={false_wakes}, commands={:?}", on_card.got));
    }
    Ok(())
}

fn short_commands(who: &mut Listener) -> Result<(), String> {
    const PREVIEW: VoiceState = VoiceState::PreviewConfirm;
    let cases = [
        ("cmd_choice_diliu", VoiceState::CommandPalette, "第六个"),
        ("cmd_exit_guanbi", VoiceState::CommandPalette, "关闭"),
        ("cmd_exit_quxiao", VoiceState::CommandPalette, "关闭"),
        ("cmd_exit_tuichu", VoiceState::CommandPalette, "关闭"),
        ("cmd_send_querenfasong", PREVIEW, "确认发送"),
        ("ctrl_4_cancel", PREVIEW, "关闭"),
        ("ctrl_5_suanle", PREVIEW, "关闭"),
        ("ctrl_6_chongshuo", PREVIEW, "重说"),
    ];
    let dir = AppConfig::test_audio_dir();
    let mut hits = 0;
    for (stem, state, want) in cases {
        let out = who.hear_wav(&dir.join(format!("{stem}.wav")), state, 123)?;
        let ok = out.got == [want];
        hits += usize::from(ok);
        println!("  [Short] {stem} want={want} heard={:?} got={:?} ok={ok}", out.heard, out.got);
        if !ok && !out.got.is_empty() {
            return Err(format!("SHORT COMMAND FAIL: {stem} became {:?}", out.got));
        }
    }
    println!("  [Short Summary] {hits}/8");
    if hits < 7 {
        return Err(format!("SHORT COMMAND FAIL: {hits}/8"));
    }
    for stem in ["anti_premature_queren_yixia", "anti_premature_fasong_zhiqian", "cmd_send_fasong"] {
        for state in [PREVIEW, VoiceState::ConfirmingNeedsYouReply, VoiceState::PreviewWeChatDraft] {
            let out = who.hear_wav(&dir.join(format!("{stem}.wav")), state, 555)?;
            println!("  [Never sends] {stem} on {} heard={:?} got={:?}", state.as_str(), out.heard, out.got);
            if out.got.iter().any(|g| g == "确认发送") {
                return Err(format!("PREMATURE SEND: {stem} on {}", state.as_str()));
            }
        }
    }
    // The end of the sentence that opened the card must not confirm it.
    let mut samples = load(&dir.join("cmd_send_querenfasong.wav"))?;
    samples.truncate(16000 * 7 / 10);
    samples.extend(room_noise(12800, 0.00015, 707));
    who.pipe.reset(true);
    who.pipe.arm_guard(who.now, crate::daemon::entry_guard_ms(PREVIEW), crate::daemon::entry_guard(PREVIEW));
    let leaked = who.hear(&samples, PREVIEW)?;
    println!("  [800ms guard] {leaked:?}");
    if !leaked.got.is_empty() {
        return Err("GUARD FAIL: sound inside the first 800ms acted".to_string());
    }
    Ok(())
}

/// The input method never appears: the sound recorded from the first moment must become the message.
fn dictation_fallback(cfg: &AppConfig, who: &mut Listener) -> Result<(), String> {
    let bots = default_eval_bots(cfg);
    let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::new(LlamaServerManager::new(cfg.clone())), bots.clone());
    sm.wake_with_preselected_bot(77, bots[0].clone(), "gate1");
    sm.listening_started_at = Some(who.now);
    sm.last_tick_at = Some(who.now);
    who.pipe.reset(true);
    who.pipe.clear_dictation();
    let speech = load(&AppConfig::test_audio_dir().join("ctrl_1_send.wav"))?;
    let mut stream = room_noise(4000, 0.0002, 901);
    stream.extend(&speech);
    stream.extend(room_noise(38400, 0.00015, 902));
    let (start, mut probed, mut released) = (who.now, false, None);
    for chunk in stream.chunks(FRAME_SAMPLES) {
        let mut frame = chunk.to_vec();
        frame.resize(FRAME_SAMPLES, 0.0);
        who.now += Duration::from_millis(32);
        if !probed && who.now - start >= Duration::from_millis(1150) {
            probed = sm.on_wetype_probe_result(77, "fallback_local_asr", "sim_unavail");
        }
        let mode = crate::daemon::listen_mode(&sm, false);
        let out = who.pipe.process_audio_frame(&frame, who.now, mode, None);
        if sm.tick_at(who.now, out.vad_speech).1.as_deref() == Some("post_speech_silence") {
            released = Some(who.now);
            break;
        }
    }
    let released = released.ok_or("FALLBACK FAIL: the end of the speech was not noticed")?;
    let recorded = who.pipe.take_dictation();
    if recorded.len() < speech.len() {
        return Err(format!("FALLBACK FAIL: only {} of {} samples kept", recorded.len(), speech.len()));
    }
    sm.begin_fallback_transcribe(released);
    if sm.tick_at(released + Duration::from_secs(4), false).0 || sm.state != VoiceState::Listening {
        return Err("FALLBACK FAIL: gave up while the model was still loading".to_string());
    }
    let text = who.recognise(&recorded)?;
    let _ = sm.on_wetype_final(&text, 77);
    println!("  [Fallback] recorded={} text={text:?} state={:?}", recorded.len(), sm.state);
    if sm.state != VoiceState::PreviewConfirm || sm.pending_prompt.trim().is_empty() {
        return Err(format!("FALLBACK FAIL: {:?} {:?}", sm.state, sm.pending_prompt));
    }
    Ok(())
}

pub fn run_audio(cfg: &AppConfig) -> Result<(), String> {
    println!("=== GATE 1: production audio pipeline ===");
    let mut who = Listener::new(cfg)?;
    wake_word(cfg, &mut who)?;
    short_commands(&mut who)?;
    ordinal::run(&mut who)?;
    dictation_fallback(cfg, &mut who)?;
    println!("=== GATE 1 PASS ===");
    Ok(())
}

/// The real microphone in a quiet room: first half in standby, second half on the palette.
pub fn run_mic_silence(cfg: &AppConfig, seconds: u64) -> Result<(), String> {
    println!("=== GATE 1 MIC SILENCE ({seconds}s) ===");
    let mut who = Listener::new(cfg)?;
    let profile = EnrollmentProfile::load(&AppConfig::enrollment_dir());
    let (mic, rx) = MicCapture::start()?;
    println!("  Mic: {}Hz {}ch", mic.sample_rate, mic.channels);
    let (start, total) = (Instant::now(), Duration::from_secs(seconds));
    let (mut pending, mut wakes, mut commands) = (Vec::new(), 0, 0);
    while start.elapsed() < total {
        let standby = start.elapsed() < total / 2;
        let Ok((samples, _, _)) = rx.recv_timeout(Duration::from_millis(80)) else {
            continue;
        };
        pending.extend_from_slice(&samples);
        while pending.len() >= FRAME_SAMPLES {
            let frame: Vec<f32> = pending.drain(0..FRAME_SAMPLES).collect();
            let mode = if standby { STANDBY } else { ListenMode::Sentences };
            match who.pipe.process_audio_frame(&frame, Instant::now(), mode, profile.as_ref()).action {
                AudioAction::Wake { how } => {
                    wakes += 1;
                    println!("  [MIC WAKE] {how}");
                }
                AudioAction::Sentence(s) => {
                    let text = who.recognise(&s.pcm)?;
                    let got = who.understand(&text, VoiceState::CommandPalette, s.started, s.ended);
                    commands += usize::from(got.is_some());
                    println!("  [MIC SENTENCE] {} characters, command={}", text.chars().count(), got.is_some());
                }
                AudioAction::None => {}
            }
        }
    }
    println!("  Result: false_wakes={wakes}, false_commands={commands}");
    if wakes + commands > 0 {
        return Err(format!("MIC SILENCE FAIL: wakes={wakes}, commands={commands}"));
    }
    println!("=== GATE 1 MIC SILENCE PASS ===");
    Ok(())
}
