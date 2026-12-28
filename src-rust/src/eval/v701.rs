//! `--e2e-v701`: real sound begun right after a card has appeared, and the same sound at low volume.
//! Uses `v700\<stem>_{normal,fast}.wav` below the test audio directory.
use super::listener::{room_noise, Listener, Outcome};
use crate::config::AppConfig;
use crate::daemon::{entry_guard, entry_guard_ms};
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::session::control::AppReadingMode;
use crate::session::VoiceState;
use crate::wake_audio::capture::{compute_rms, load_wav_16k, FRAME_SAMPLES};
use std::path::Path;

const WECHAT: VoiceState = VoiceState::ReadingApp(AppReadingMode::WeChat);
const DELAYS_MS: [usize; 4] = [0, 100, 200, 400];

/// The words alone, without the quiet the synthesizer puts around them, loudest frame at `level`.
fn words(path: &Path, level: f32) -> Result<Vec<f32>, String> {
    let raw = load_wav_16k(&path.to_string_lossy())?;
    let peak = raw.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let first = raw.iter().position(|s| s.abs() > peak * 0.02).ok_or("silent clip")?;
    let last = raw.iter().rposition(|s| s.abs() > peak * 0.02).unwrap_or(raw.len() - 1);
    let clip = &raw[first..=last];
    let loudest = clip.chunks(FRAME_SAMPLES).map(compute_rms).fold(0.0f32, f32::max);
    Ok(clip.iter().map(|s| s * level / loudest).collect())
}

/// A new card, `delay` ms of quiet room, then the words.
fn on_new_card(who: &mut Listener, clip: &[f32], state: VoiceState, delay: usize) -> Result<Outcome, String> {
    who.pipe.reset(true);
    who.host.new_card();
    // A room before the card, as the detector has it in real life.
    who.hear(&room_noise(16000, 0.0002, 5), state)?;
    who.pipe.arm_guard(who.now, entry_guard_ms(state), entry_guard(state));
    let mut samples = room_noise(delay * 16, 0.0002, 7);
    samples.extend(clip);
    samples.extend(room_noise(20000, 0.00015, 11));
    who.hear(&samples, state)
}

pub fn run(cfg: &AppConfig) -> Result<(), String> {
    println!("=== v7.0.1: too early, too quiet ===");
    let mut who = Listener::new(cfg)?;
    who.catalog = SwitchCatalog::default();
    let dir = AppConfig::test_audio_dir().join("v700");
    let clip = |stem: &str, pace: &str, level: f32| words(&dir.join(format!("{stem}_{pace}.wav")), level);
    let cards = [
        ("scroll_down", WECHAT, "往下滚"),
        ("ord_6", WECHAT, "wechat_open_visible_row:6"),
        ("scroll_down", VoiceState::ReviewingNeedsYou, "往下滚"),
        ("switch_bot", VoiceState::ReadingOrcaChat, "切换机器人"),
        ("ord_6", VoiceState::CommandPalette, "第六个"),
    ];
    let (mut hits, mut all) = (0, 0);
    for pace in ["normal", "fast"] {
        for (stem, state, want) in cards {
            for (level, delays) in [(0.1, &DELAYS_MS[..]), (0.05, &DELAYS_MS[3..]), (0.03, &DELAYS_MS[3..])] {
                for delay in delays {
                    let out = on_new_card(&mut who, &clip(stem, pace, level)?, state, *delay)?;
                    let ok = out.got == [want];
                    all += 1;
                    hits += usize::from(ok);
                    println!("  [Early] {stem}_{pace} {} +{delay}ms rms={level} heard={:?} got={:?} ok={ok}", state.as_str(), out.heard, out.got);
                    if !ok && !out.got.is_empty() {
                        return Err(format!("WRONG COMMAND: {stem} became {:?}", out.got));
                    }
                }
            }
        }
        for state in [VoiceState::PreviewConfirm, VoiceState::ConfirmingNeedsYouReply, VoiceState::PreviewWeChatDraft] {
            for delay in [0, 100, 200, 400, 700, 780] {
                let out = on_new_card(&mut who, &clip("send", pace, 0.1)?, state, delay)?;
                if !out.got.is_empty() {
                    return Err(format!("SENT TOO EARLY: {} +{delay}ms {out:?}", state.as_str()));
                }
            }
            let out = on_new_card(&mut who, &clip("send", pace, 0.1)?, state, 1000)?;
            println!("  [Send card] {} {pace} +1000ms heard={:?} got={:?}", state.as_str(), out.heard, out.got);
            if out.got != ["确认发送"] {
                return Err(format!("NOT SENT AFTER THE GUARD: {out:?}"));
            }
        }
    }
    println!("  [v701 Summary] {hits}/{all} early or quiet commands, 0 early sends");
    if hits < all {
        return Err(format!("EARLY FAIL: {hits}/{all}"));
    }
    println!("=== v7.0.1 PASS ===");
    Ok(())
}
