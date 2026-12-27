use crate::app_switch::SwitchCatalog;
use crate::audio::{load_wav_16k, FRAME_SAMPLES};
use crate::audio_pipeline::{AudioAction, AudioPipeline, AudioPipelineContext};
use crate::config::AppConfig;
use crate::e2e_harness::default_eval_bots;
use crate::ordinal_eval::room_noise;
use crate::state_machine::VoiceState;
use crate::wechat_contacts::ContactBook;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CONTACTS: &str =
    r#"{"contacts":[{"wechat_name":"张三","aliases":["三哥"]}],"groups":["示例研发群"]}"#;

/// (wav stem, expected command). `None` means no app or contact command may come out.
const CASES: [(&str, Option<&str>); 22] = [
    ("open_wechat", Some("软件:wechat")),
    ("switch_wechat", Some("软件:wechat")),
    ("goto_wechat", Some("软件:wechat")),
    ("open_browser", Some("软件:browser")),
    ("switch_browser", Some("软件:browser")),
    ("open_orca", Some("软件:orca")),
    ("switch_orca", Some("软件:orca")),
    ("back_orca", Some("软件:orca")),
    ("open_doc", Some("软件:wps")),
    ("switch_doc", Some("软件:wps")),
    ("open_wps", Some("软件:wps")),
    ("back_desktop", Some("软件:desktop")),
    ("show_desktop", Some("软件:desktop")),
    ("find_zhangsan", Some("微信找:0")),
    ("open_find_zhangsan", Some("微信找:0")),
    ("chat_zhangsan", Some("微信找:0")),
    ("neg_dont_open_wechat", None),
    ("neg_dont_switch_browser", None),
    ("neg_wechat_file", None),
    ("neg_browser_broken", None),
    ("neg_dont_find", None),
    ("neg_open_wechat_file", None),
];

/// Runs `test_audio\app_switch\<stem>_{normal,fast}.wav` through the production pipeline.
/// Fails on any wrong command, or when a target cannot be reached by any of its phrases.
/// Recall is printed, not gated: the small streaming model clips several short phrases.
pub fn run_app_switch_audio(cfg: &AppConfig, pipe: &mut AudioPipeline) -> Result<(), String> {
    let dir = AppConfig::test_audio_dir().join("app_switch");
    pipe.switch_catalog = Arc::new(SwitchCatalog {
        contacts: ContactBook::parse(CONTACTS)?,
        ..SwitchCatalog::default()
    });
    let bots = default_eval_bots(cfg);
    let mut now = Instant::now();
    let (mut total, mut hits, mut wrong) = (0usize, 0usize, 0usize);
    let mut reached: Vec<&str> = Vec::new();
    for state in [VoiceState::CommandPalette, VoiceState::PreviewConfirm] {
        let allowed = state == VoiceState::CommandPalette;
        let ctx = AudioPipelineContext {
            state,
            settings_visible: false,
            fallback_asr_recording: false,
            enroll_profile: None,
            cmd_enroll_profile: None,
            high_risk_confirm: false,
            bots: &bots,
        };
        for (i, (stem, expected)) in CASES.iter().enumerate() {
            for speed in ["normal", "fast"] {
                let wav = dir.join(format!("{stem}_{speed}.wav"));
                pipe.reset_for_state_change(true);
                let mut samples = room_noise(6400, 0.0002, 900 + i as u64);
                samples.extend(load_wav_16k(&wav.to_string_lossy())?);
                samples.extend(room_noise(16000, 0.00015, 950 + i as u64));
                let mut heard = String::new();
                let mut got: Vec<(String, &'static str)> = Vec::new();
                for chunk in samples.chunks(FRAME_SAMPLES) {
                    let mut frame = chunk.to_vec();
                    frame.resize(FRAME_SAMPLES, 0.0);
                    now += Duration::from_millis(32);
                    let out = pipe.process_audio_frame(&frame, now, &ctx);
                    if let Some(cap) = out.caption.filter(|c| !c.text.is_empty()) {
                        heard = cap.text;
                    }
                    if let AudioAction::CardCommand {
                        keyword, source, ..
                    } = out.action
                    {
                        got.push((keyword, source));
                    }
                }
                let ours = got
                    .iter()
                    .find(|(k, _)| k.starts_with("软件:") || k.starts_with("微信找:"))
                    .map(|(k, _)| k.as_str())
                    .filter(|k| *k != "微信找:?");
                let want = expected.filter(|_| allowed);
                let verdict = if ours == want && (want.is_some() || got.is_empty() || !allowed) {
                    "OK"
                } else if ours.is_none() && want.is_some() {
                    "MISS"
                } else {
                    "WRONG"
                };
                if let Some(w) = want {
                    total += 1;
                    if verdict == "OK" {
                        hits += 1;
                        reached.push(w);
                    }
                }
                wrong += usize::from(verdict == "WRONG");
                println!(
                    "  [AppSwitch] {:15} {}_{} heard={:?} got={:?} [{}]",
                    state.as_str(),
                    stem,
                    speed,
                    heard,
                    got,
                    verdict
                );
            }
        }
    }
    println!("  [AppSwitch Summary] recall={hits}/{total}, wrong={wrong}");
    let unreachable: Vec<&str> = CASES
        .iter()
        .filter_map(|(_, e)| *e)
        .filter(|e| !reached.contains(e))
        .collect();
    if wrong > 0 || !unreachable.is_empty() {
        return Err(format!(
            "APP SWITCH FAIL: wrong={wrong}, unreachable={unreachable:?}"
        ));
    }
    Ok(())
}
