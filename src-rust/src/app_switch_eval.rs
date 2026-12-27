use crate::app_retry::{resolve_retry, RETRY_SOURCE};
use crate::app_switch::{SwitchCatalog, CONTACT_REJECTED_CMD};
use crate::audio::{load_wav_16k, FRAME_SAMPLES};
use crate::audio_pipeline::{AudioAction, AudioPipeline, AudioPipelineContext};
use crate::config::AppConfig;
use crate::e2e_harness::default_eval_bots;
use crate::ordinal_eval::room_noise;
use crate::sensevoice::LazySenseVoiceManager;
use crate::state_machine::VoiceState;
use crate::wechat_contacts::ContactBook;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CONTACTS: &str =
    r#"{"contacts":[{"wechat_name":"张三","aliases":["三哥"]}],"groups":["示例研发群"]}"#;

/// Of 32 positive clips.
const MIN_HITS: usize = 30;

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
/// Unmatched short utterances go through the second transcription exactly as in the daemon.
/// Fails on any wrong command, any command at all in a forbidden state, total recall below
/// `MIN_HITS`, or a phrase that is never recognised.
pub fn run_app_switch_audio(
    cfg: &AppConfig,
    pipe: &mut AudioPipeline,
    second: &mut LazySenseVoiceManager,
) -> Result<(), String> {
    let dir = AppConfig::test_audio_dir().join("app_switch");
    pipe.switch_catalog = Arc::new(SwitchCatalog {
        contacts: ContactBook::parse(CONTACTS)?,
        ..SwitchCatalog::default()
    });
    let bots = default_eval_bots(cfg);
    let mut now = Instant::now();
    let (mut total, mut hits, mut wrong) = (0usize, 0usize, 0usize);
    let mut missed: Vec<&str> = Vec::new();
    let mut slowest_retry = Duration::ZERO;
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
                    if let Some(retry) = pipe.take_app_retry() {
                        let started = Instant::now();
                        let text = second.transcribe(&retry.samples)?;
                        slowest_retry = slowest_retry.max(started.elapsed());
                        if let Some(cmd) = resolve_retry(&text, &retry, &pipe.switch_catalog, &bots) {
                            got.push((cmd, RETRY_SOURCE));
                        }
                    }
                }
                let ours = got
                    .iter()
                    .find(|(k, _)| k.starts_with("软件:") || k.starts_with("微信找:"))
                    .map(|(k, _)| k.as_str())
                    .filter(|k| *k != CONTACT_REJECTED_CMD);
                let want = expected.filter(|_| allowed);
                let verdict = if ours == want && got.len() == usize::from(want.is_some()) {
                    "OK"
                } else if want.is_some() && got.iter().all(|(k, _)| k == CONTACT_REJECTED_CMD) {
                    "MISS"
                } else {
                    "WRONG"
                };
                if want.is_some() {
                    total += 1;
                    if verdict == "OK" {
                        hits += 1;
                    } else {
                        missed.push(stem);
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
    println!(
        "  [AppSwitch Summary] recall={hits}/{total}, wrong={wrong}, slowest_retry={}ms",
        slowest_retry.as_millis()
    );
    let never: Vec<&str> = CASES
        .iter()
        .map(|(stem, _)| *stem)
        .filter(|s| missed.iter().filter(|m| *m == s).count() >= 2)
        .collect();
    if wrong > 0 || hits < MIN_HITS || !never.is_empty() {
        return Err(format!(
            "APP SWITCH FAIL: wrong={wrong}, recall={hits}/{total} (min {MIN_HITS}), never recognised={never:?}"
        ));
    }
    Ok(())
}
