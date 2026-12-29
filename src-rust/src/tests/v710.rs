//! v7.1.0: other people talking, a crying child, the owner's voice, and models that are missing or damaged.
//! Case numbers are those of the contract (CE-1 to CE-12).
use super::support::Desk;
use crate::asr::alone::{is_quiet_around, slower, unexplained, Extra};
use crate::asr::{Again, Meaning, Token};
use crate::audio_front::denoise_ffi::{DenoisedAudio, DenoiserConfig};
use crate::audio_front::models::{files_of, present, sha256_of, verified, Kind, Problem};
use crate::audio_front::speaker_ffi::{likeness, mean, unit, SpeakerConfig, Voice};
use crate::audio_front::{is_intact, peak_rms, OwnerCheck, CLEAN_BUDGET};
use crate::config::AppConfig;
use crate::host::hearing::OnCard;
use crate::host::planner::HostCore;
use crate::ipc::UiCommand;
use crate::owner_voice::{self, consistency, Level, Owner, OwnerGate, SENTENCES, TOGETHER};
use crate::plugins::registry;
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::session::switch::WECHAT_CONTACT_TIMEOUT_SECS;
use std::mem::{offset_of, size_of};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SEND_CARDS: [&str; 3] = ["preview_wechat_draft", "preview_confirm", "confirming_needs_you_reply"];
const BROWSING: [&str; 5] = ["reading_orca_chat", "reading_wechat", "reading_browser", "reading_screen", "command_palette"];

// --- P1: somebody else talks over 「不」 ---

/// A tone of `level` from `from` to `to` milliseconds.
fn sound(len_ms: usize, parts: &[(usize, usize, f32)]) -> Vec<f32> {
    let mut out = vec![0.0f32; len_ms * 16];
    for &(from, to, level) in parts {
        for (i, s) in out.iter_mut().enumerate().take(to * 16).skip(from * 16) {
            *s += level * (i as f32 * 0.3).sin();
        }
    }
    out
}

fn tokens(words: &str, at: &[i32]) -> Vec<Token> {
    words.chars().zip(at).map(|(c, at_ms)| Token { text: c.to_string(), at_ms: *at_ms }).collect()
}

/// Everything that sounds is a voice.
fn any_voice(pcm: &[f32]) -> usize {
    if peak_rms(pcm) > 0.001 { pcm.len() / 16 } else { 0 }
}

#[test]
fn ce3_a_voice_no_character_accounts_for_stops_the_message() {
    let words = tokens("确认发送", &[500, 700, 950, 1130]);
    let speech = (480, 1400, 0.1);
    let check = |parts: &[(usize, usize, f32)], voiced: fn(&[f32]) -> usize| {
        unexplained(&sound(2200, parts), &words, "确认发送", voiced)
    };
    // The user alone, and with a quiet room or something loud that is no voice around it.
    assert_eq!(check(&[speech], any_voice), None);
    assert_eq!(check(&[(0, 2200, 0.02), speech], any_voice), None);
    assert_eq!(check(&[(0, 2200, 0.09), speech], |_| 0), None, "crying is no voice");
    // Only a quiet room spares it the slower reading.
    assert!(is_quiet_around(&sound(2200, &[(0, 2200, 0.002), speech]), &words));
    assert!(!is_quiet_around(&sound(2200, &[(0, 2200, 0.02), speech]), &words) && !is_quiet_around(&[0.1; 16000], &[]));
    // 「不」 right in front, 「吗」 or 「不要」 right behind, as loud as the rest.
    assert_eq!(check(&[(280, 440, 0.1), speech], any_voice), Some(Extra::Before));
    assert_eq!(check(&[(100, 260, 0.1), speech], any_voice), Some(Extra::Before));
    assert_eq!(check(&[speech, (1500, 1800, 0.1)], any_voice), Some(Extra::After));
    // Somebody else all the way through.
    assert!(check(&[(0, 2200, 0.1), (480, 1400, 0.05)], any_voice).is_some());
}

#[test]
fn ce3_a_syllable_left_out_in_the_middle_is_noticed() {
    // 「确认不发送」, written down without 「不」.
    let left_out = tokens("确认发送", &[500, 680, 1080, 1260]);
    let whole = sound(2000, &[(480, 1500, 0.1)]);
    assert_eq!(unexplained(&whole, &left_out, "确认发送", |_| 0), Some(Extra::Between));
    // A pause at the same place is quiet, and slow speakers take long steps everywhere.
    let pause = sound(2000, &[(480, 900, 0.1), (1070, 1500, 0.1)]);
    assert_eq!(unexplained(&pause, &left_out, "确认发送", |_| 0), None);
    let slow = tokens("确认发送", &[500, 800, 1280, 1520]);
    assert_eq!(unexplained(&sound(2400, &[(480, 1900, 0.1)]), &slow, "确认发送", |_| 0), None);
}

#[test]
fn ce3_without_times_the_length_of_the_voice_has_to_fit() {
    assert_eq!(unexplained(&sound(1600, &[]), &[], "确认发送", |_| 1100), None);
    assert_eq!(unexplained(&sound(2400, &[]), &[], "确认发送", |_| 1700), Some(Extra::TooLong));
    let slow = slower(&sound(920, &[(0, 920, 0.1)]));
    assert!((slow.len() as i32 - 16000).abs() < 40 && slower(&[]).is_empty() && slower(&[0.1]).is_empty());
}

/// Every spoken send passes both last gates, wherever the decision came from.
#[test]
fn ce3_ce4_no_spoken_send_gets_past_the_last_gates() {
    let voice = include_str!("../daemon/voice.rs").replace('\r', "");
    let body = voice.split("fn on_card_sentence").nth(1).expect("the handler").split("\n    }\n").next().expect("its end");
    let at = |part: &str| body.find(part).unwrap_or_else(|| panic!("{part} is gone"));
    assert!(at("alone != Some(true)") < at("self.owner_agrees(") && at("self.owner_agrees(") < at("self.carry_out("));
    assert_eq!(body.matches("self.carry_out(").count(), 1);
}

// --- rescue ---

#[test]
fn ce2_a_cleaned_reading_only_ever_leads_to_harmless_commands() {
    let desk = Desk::new(SwitchCatalog::default());
    let host = HostCore::new(registry());
    for state in SEND_CARDS {
        for text in ["确认发送", "确定发送", "好的，确认发送", "继续说", "重说", "往下滚", "打开浏览器", "填入"] {
            assert!(!host.accepts_rescue(text, &desk.ctx(state)), "{text} @ {state}");
        }
    }
    for state in BROWSING {
        for text in ["确认发送", "不要往下滚", "唔好开微信", "不要", "百度一下天气预报", "今天天气不错", ""] {
            assert!(!host.accepts_rescue(text, &desk.ctx(state)), "{text} @ {state}");
        }
    }
    for (text, state) in [("往下滚", "reading_orca_chat"), ("打开微信", "reading_browser"), ("返回主页", "reading_wechat")] {
        assert!(host.accepts_rescue(text, &desk.ctx(state)), "{text} @ {state}");
    }
}

#[test]
fn ce2_cleaning_is_tried_only_for_sentences_nobody_understood() {
    let desk = Desk::new(SwitchCatalog::default());
    let host = HostCore::new(registry());
    let card = |state, rescue| OnCard { host: &host, ctx: desk.ctx(state), both: true, rescue };
    let orca = card("reading_orca_chat", true);
    assert!(orca.needs_rescue("相下路", Some("香港")) && orca.needs_rescue("", None));
    assert!(!orca.needs_rescue("往下滚", None) && !orca.needs_rescue("相下路", Some("向下碌")));
    assert!(!orca.needs_rescue("相下路", Some("唔好")), "a refusal is never guessed over");
    assert!(!card("reading_orca_chat", false).needs_rescue("相下路", Some("香港")), "off by default");
    for state in SEND_CARDS {
        assert!(!card(state, true).needs_rescue("相下路", Some("香港")), "{state}");
        assert_eq!(card(state, false).again("确认发送"), Again::Sends);
    }
}

#[test]
fn ce1_noise_removal_that_swallows_speech_is_thrown_away() {
    let speech = sound(1000, &[(200, 800, 0.05)]);
    let quieter: Vec<f32> = speech.iter().map(|s| s * 0.7).collect();
    let nearly: Vec<f32> = speech.iter().map(|s| s * 0.9).collect();
    assert!(is_intact(&speech, &nearly) && !is_intact(&speech, &quieter) && !is_intact(&speech, &[]));
    assert!(CLEAN_BUDGET < Duration::from_millis(1500));
}

// --- the owner's voice ---

/// A voice at `score` from the owner, who is the first axis; `side` tells strangers apart.
fn voice_at(score: f32, side: usize) -> Voice {
    let mut v = vec![0.0; 8];
    v[0] = score;
    v[side] = (1.0 - score * score).sqrt();
    v
}

fn heard(score: f32, side: usize) -> OwnerCheck {
    OwnerCheck::Heard { voice: voice_at(score, side), owner: Arc::new(voice_at(1.0, 1)) }
}

#[test]
fn ce4_a_stranger_never_confirms() {
    let now = Instant::now();
    for level in [Level::Loose, Level::Standard, Level::Strict] {
        let mut gate = OwnerGate::default();
        for (i, score) in [0.24, 0.0, -0.5, f32::NAN].into_iter().enumerate() {
            assert_eq!(gate.judge(&heard(score, 1), 1200, level, now), Owner::No, "{i} {level:?}");
        }
        assert_eq!(gate.judge(&heard(level.threshold() + 0.01, 1), 1200, level, now), Owner::Yes);
    }
}

#[test]
fn ce5_a_stranger_cannot_finish_what_the_owner_began() {
    let now = Instant::now();
    let mut gate = OwnerGate::default();
    assert_eq!(gate.judge(&heard(0.9, 1), 600, Level::Standard, now), Owner::SayAgain, "too short to be sure");
    assert_eq!(gate.judge(&heard(0.2, 2), 1200, Level::Standard, now), Owner::No);
    // The first one is gone with it.
    assert_eq!(gate.judge(&heard(0.35, 1), 1200, Level::Standard, now), Owner::SayAgain);
}

#[test]
fn ce6_a_doubtful_owner_is_asked_once_more_and_both_count_together() {
    let now = Instant::now();
    let later = now + Duration::from_secs(5);
    let mut gate = OwnerGate::default();
    assert_eq!(gate.judge(&heard(0.36, 1), 600, Level::Standard, now), Owner::SayAgain);
    assert_eq!(gate.judge(&heard(0.38, 2), 600, Level::Standard, later), Owner::Yes, "together they are sure");
    // Twice the same doubtful sound proves no more than once.
    assert_eq!(gate.judge(&heard(0.36, 1), 600, Level::Standard, now), Owner::SayAgain);
    assert_eq!(gate.judge(&heard(0.36, 1), 600, Level::Standard, later), Owner::No);
    // Too long ago, another card or an edited draft: it starts afresh.
    assert_eq!(gate.judge(&heard(0.36, 1), 600, Level::Standard, now), Owner::SayAgain);
    assert_eq!(gate.judge(&heard(0.38, 2), 600, Level::Standard, now + TOGETHER * 2), Owner::SayAgain);
    gate.forget();
    assert_eq!(gate.judge(&heard(0.36, 1), 600, Level::Standard, later), Owner::SayAgain);
    // One sentence that could not be judged is not let through, and does not lock anybody out.
    assert_eq!(gate.judge(&OwnerCheck::Failed, 1200, Level::Loose, now), Owner::SayAgain);
    assert_eq!(gate.judge(&OwnerCheck::Off, 300, Level::Strict, now), Owner::Yes, "switched off: as before");
}

#[test]
fn recording_the_owner_notices_a_sentence_of_somebody_else() {
    let mine = |i| Some(unit(vec![1.0, 0.1 * i as f32, 0.0, 0.0]).expect("a voice"));
    let other = Some(vec![0.0, 0.0, 1.0, 0.0]);
    let long = [3000u64; 5];
    let (quality, odd) = consistency(&[mine(0), mine(1), mine(2), mine(1), mine(0)], &long);
    assert!(quality > 0.9 && odd.is_none());
    assert_eq!(consistency(&[mine(0), mine(1), other, mine(1), mine(0)], &long).1, Some(2));
    assert_eq!(consistency(&[mine(0), None, mine(2)], &long).1, Some(1));
    assert!(SENTENCES.contains(&"确认发送"));
    assert!(unit(vec![0.0; 4]).is_none() && mean(&[]).is_none() && likeness(&[1.0], &[1.0, 0.0]) < 0.0);
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("orcavoice_v710_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

#[test]
fn the_owners_voice_is_encrypted_on_disk_and_really_gone_after_clearing() {
    let dir = scratch("owner");
    let beside = dir.join("keep.txt");
    std::fs::write(&beside, "keep").expect("a file of somebody else");
    let takes = vec![sound(400, &[(0, 400, 0.2)]), sound(300, &[(50, 200, 0.4)])];
    assert!(owner_voice::load(&dir).is_empty());
    owner_voice::save(&dir, &takes).expect("saved");
    let back = owner_voice::load(&dir);
    assert_eq!(back.iter().map(Vec::len).collect::<Vec<_>>(), [6400, 4800]);
    assert!(back[0].iter().zip(&takes[0]).all(|(a, b)| (a - b).abs() < 0.001));
    let file = dir.join("voice.dpapi");
    let raw = std::fs::read(&file).expect("the file");
    assert!(!raw.windows(4).any(|w| w == b"OVO1"), "stored in the clear");
    // Cut short or changed: nobody is enrolled, and nothing crashes.
    for broken in [&raw[..raw.len() / 2], &b"rubbish"[..], &b""[..]] {
        std::fs::write(&file, broken).expect("write");
        assert!(owner_voice::load(&dir).is_empty());
    }
    owner_voice::save(&dir, &takes).expect("saved again");
    owner_voice::clear(&dir).expect("cleared");
    owner_voice::clear(&dir).expect("clearing nothing is fine");
    let left: Vec<_> = std::fs::read_dir(&dir).expect("dir").flatten().map(|e| e.path()).collect();
    assert_eq!(left, [beside]);
    std::fs::remove_dir_all(&dir).expect("clean up");
}

// --- models ---

#[test]
fn ce7_a_missing_short_or_changed_model_is_never_handed_to_the_library() {
    let dir = scratch("models");
    for kind in [Kind::Denoiser, Kind::Speaker, Kind::OwnerFocus] {
        assert_eq!(verified(&dir, kind).err(), Some(Problem::Missing), "{kind:?}");
        for file in files_of(kind) {
            let path = dir.join(&file.path);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
            std::fs::write(&path, b"cut short").expect("write");
        }
        assert_eq!(present(&dir, kind).err(), Some(Problem::Invalid), "{kind:?}");
    }
    // The right size with other bytes.
    let gtcrn = &files_of(Kind::Denoiser)[0];
    std::fs::write(dir.join(&gtcrn.path), vec![7u8; gtcrn.bytes as usize]).expect("write");
    assert!(present(&dir, Kind::Denoiser).is_ok());
    assert_eq!(verified(&dir, Kind::Denoiser).err(), Some(Problem::Invalid));
    let abc = dir.join("abc");
    std::fs::write(&abc, b"abc").expect("write");
    assert_eq!(sha256_of(&abc).as_deref(), Ok("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    std::fs::remove_dir_all(&dir).expect("clean up");
}

#[test]
fn the_model_list_is_complete_and_points_into_the_models_folder() {
    for (kind, count) in [(Kind::Denoiser, 1), (Kind::Speaker, 1), (Kind::OwnerFocus, 2)] {
        let files = files_of(kind);
        assert_eq!(files.len(), count, "{kind:?}");
        for f in files {
            assert!(f.bytes > 100_000 && f.sha256.len() == 64 && !f.path.contains("..") && !Path::new(&f.path).is_absolute());
        }
    }
}

/// Offsets of c-api.h of sherpa-onnx v2.0.4 on 64-bit Windows.
#[test]
fn the_structs_match_the_header_of_the_shipped_library() {
    assert_eq!(size_of::<DenoiserConfig>(), 64);
    let at = [offset_of!(DenoiserConfig, gtcrn), offset_of!(DenoiserConfig, num_threads), offset_of!(DenoiserConfig, debug)];
    assert_eq!(at, [0, 8, 12]);
    let at = [offset_of!(DenoiserConfig, provider), offset_of!(DenoiserConfig, dpdfnet), offset_of!(DenoiserConfig, voxlock)];
    assert_eq!(at, [16, 24, 40]);
    assert_eq!((size_of::<DenoisedAudio>(), offset_of!(DenoisedAudio, sample_rate)), (16, 12));
    assert_eq!((size_of::<SpeakerConfig>(), offset_of!(SpeakerConfig, provider)), (24, 16));
}

// --- settings ---

#[test]
fn ce8_a_wrong_value_costs_only_that_setting() {
    let file = r#"{"config_version":6,"cloud_model":"mine","ipc_port":18799,"denoise_mode":3,"owner_focus_enabled":"yes",
        "owner_voiceprint_enabled":null,"owner_voiceprint_level":["strict"]}"#;
    let (cfg, _) = AppConfig::migrate_from_json_str(file).expect("settings");
    assert_eq!((cfg.cloud_model.as_str(), cfg.ipc_port), ("mine", 18799));
    assert_eq!((cfg.denoise_mode.as_str(), cfg.owner_voiceprint_level.as_str()), ("off", "standard"));
    assert!(!cfg.owner_focus_enabled && !cfg.owner_voiceprint_enabled);
    let (cfg, _) = AppConfig::migrate_from_json_str(
        r#"{"config_version":6,"denoise_mode":"rescue","owner_voiceprint_enabled":true,"owner_voiceprint_level":"strict"}"#,
    )
    .expect("settings");
    assert!(cfg.denoise_mode == "rescue" && cfg.owner_voiceprint_enabled && cfg.owner_voiceprint_level == "strict");
    // Settings of v7.0.1 say nothing about any of it: all off.
    let (old, _) = AppConfig::migrate_from_json_str(r#"{"config_version":6,"cloud_model":"mine"}"#).expect("settings");
    assert!(old.denoise_mode == "off" && !old.owner_focus_enabled && !old.owner_voiceprint_enabled);
}

#[test]
fn an_older_window_changes_none_of_the_new_settings() {
    let old = r#"{"cmd":"update_settings","router_backend":"","cloud_wire_api":"","cloud_base_url":"","cloud_model":"","cloud_reasoning_effort":""}"#;
    let Ok(UiCommand::UpdateSettings { denoise_mode, owner_focus_enabled, owner_voiceprint_enabled, owner_voiceprint_level, .. }) =
        serde_json::from_str(old)
    else {
        panic!("an older window is no longer understood");
    };
    assert!(denoise_mode.is_none() && owner_focus_enabled.is_none());
    assert!(owner_voiceprint_enabled.is_none() && owner_voiceprint_level.is_none());
    for cmd in ["start_owner_enroll", "cancel_owner_enroll", "clear_owner_voice", "test_owner_voice", "run_voice_ab", "cancel_voice_ab"] {
        assert!(serde_json::from_str::<UiCommand>(&format!(r#"{{"cmd":"{cmd}"}}"#)).is_ok(), "{cmd}");
    }
}

// --- standby, privacy, layers, WeChat ---

fn code(text: &str) -> String {
    text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// CE-11: the helpers are loaded when a card opens and leave the memory in standby.
#[test]
fn ce11_standby_neither_loads_nor_keeps_the_helpers() {
    let daemon = code(include_str!("../daemon/mod.rs"));
    assert_eq!(daemon.matches("front.warm()").count(), 1);
    let wake = daemon.split("fn wake(").nth(1).expect("wake").split("\n    }\n").next().expect("its end");
    assert!(wake.contains("front.warm()"));
    let tick = daemon.split("fn tick(").nth(1).expect("tick").split("\n    }\n").next().expect("its end");
    assert!(tick.contains("VoiceState::Standby") && tick.contains("front.unload_if_idle()"));
    for file in [include_str!("../wake_audio/mod.rs"), include_str!("../wake_audio/segmenter.rs"), include_str!("../wake_audio/capture.rs")] {
        assert!(!code(file).contains("audio_front"), "the wake word hears the sound as it is");
    }
}

/// CE-12: neither scores nor voices nor words are logged.
#[test]
fn ce12_the_log_never_says_how_alike_a_voice_was() {
    for file in [
        include_str!("../daemon/owner.rs"), include_str!("../audio_front/mod.rs"), include_str!("../owner_voice.rs"),
        include_str!("../asr/mod.rs"), include_str!("../asr/alone.rs"),
    ] {
        let code = code(file);
        for call in code.split("log_event(").skip(1) {
            let call = call.split(");").next().expect("the call");
            for private in ["score", "quality", "\"text\"", "\"voice\"", "takes[", "\"hint\""] {
                assert!(!call.contains(private), "{private} in {call}");
            }
        }
    }
}

#[test]
fn the_helpers_know_nothing_of_cards_and_commands() {
    for file in [
        include_str!("../audio_front/mod.rs"), include_str!("../audio_front/models.rs"),
        include_str!("../audio_front/denoise_ffi.rs"), include_str!("../audio_front/speaker_ffi.rs"), include_str!("../owner_voice.rs"),
    ] {
        for upper in ["crate::host", "crate::plugins", "crate::session", "crate::daemon", "crate::ipc", "crate::asr"] {
            assert!(!code(file).contains(upper), "{upper}");
        }
    }
}

/// CE-9: the window gives up first and still has time to clear the search; only then does the core.
#[test]
fn ce9_the_core_waits_longer_for_wechat_than_the_window_does() {
    let bridge = include_str!("../../../src-ui/WeChatContactBridge.cs");
    let hard: u64 = bridge.split("HardTimeoutMs = ").nth(1).and_then(|t| t.split(';').next()).and_then(|n| n.trim().parse().ok()).expect("the limit");
    assert_eq!((hard, WECHAT_CONTACT_TIMEOUT_SECS), (9000, 10));
    let live = include_str!("../../../src-ui/WeChatLiveSurface.cs");
    assert!(live.contains("Qt") && live.contains("HidesContent"));
}
