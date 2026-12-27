use crate::app_retry::{resolve_retry, FinishedRetry, RETRY_SOURCE};
use crate::app_switch::{SwitchCatalog, CONTACT_REJECTED_CMD};
use crate::audio::{load_wav_16k, FRAME_SAMPLES};
use crate::audio_pipeline::{AudioAction, AudioPipeline, AudioPipelineContext};
use crate::config::AppConfig;
use crate::e2e_harness::default_eval_bots;
use crate::orca_cli::BotEntry;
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
                    if let Some(done) = pipe.take_ready_app_retry() {
                        let cat = &pipe.switch_catalog;
                        if let Some(cmd) = resolve_retry(&done.text, &done.retry, cat, &bots) {
                            got.push((cmd, RETRY_SOURCE));
                        }
                    }
                    if let Some(retry) = pipe.take_app_retry() {
                        let started = Instant::now();
                        let text = second.transcribe(&retry.samples)?;
                        slowest_retry = slowest_retry.max(started.elapsed());
                        pipe.park_app_retry(FinishedRetry {
                            epoch: 0,
                            retry,
                            text,
                            started,
                        });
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
    run_corrections(pipe, second, &bots)
}

/// CE-V63-8: the user says a phrase that needs the second transcription, then takes it back. A result
/// that arrives while the correction is being spoken, or later, must never switch. One that arrives
/// before the correction starts is allowed to: nothing had been taken back yet.
fn run_corrections(
    pipe: &mut AudioPipeline,
    second: &mut LazySenseVoiceManager,
    bots: &[BotEntry],
) -> Result<(), String> {
    const LEAD: usize = 6400;
    let dir = AppConfig::test_audio_dir().join("app_switch");
    let ctx = AudioPipelineContext {
        state: VoiceState::CommandPalette,
        settings_visible: false,
        fallback_asr_recording: false,
        enroll_profile: None,
        cmd_enroll_profile: None,
        high_risk_confirm: false,
        bots,
    };
    let mut now = Instant::now() + Duration::from_secs(600);
    let (mut runs, mut asked, mut void, mut early, mut failed) = (0, 0, 0, 0, 0);
    for first in ["switch_orca_normal", "show_desktop_normal", "switch_doc_normal"] {
        for second_wav in ["neg_dont_switch_browser_normal", "neg_dont_open_wechat_normal"] {
            for delay_frames in (0..=130).step_by(6) {
                pipe.reset_for_state_change(true);
                let load = |name: &str| load_wav_16k(&dir.join(format!("{name}.wav")).to_string_lossy());
                let mut samples = room_noise(LEAD, 0.0002, 31);
                samples.extend(load(first)?);
                samples.extend(room_noise(19200, 0.00015, 32));
                let correction = load(second_wav)?;
                // The file starts with a little silence; the voice itself starts here.
                let voice = correction.iter().position(|s| s.abs() > 0.01).unwrap_or(0);
                let spoken_from = (samples.len() + voice) / FRAME_SAMPLES;
                samples.extend(correction);
                samples.extend(room_noise(32000, 0.00015, 33));
                let (mut requested, mut switched) = (false, false);
                let mut waiting: Option<(usize, FinishedRetry)> = None;
                for (i, chunk) in samples.chunks(FRAME_SAMPLES).enumerate() {
                    let mut frame = chunk.to_vec();
                    frame.resize(FRAME_SAMPLES, 0.0);
                    now += Duration::from_millis(32);
                    if waiting.as_ref().is_some_and(|(due, _)| i >= *due) {
                        if let Some((_, done)) = waiting.take() {
                            pipe.park_app_retry(done);
                        }
                    }
                    let out = pipe.process_audio_frame(&frame, now, &ctx);
                    let mut fired = matches!(&out.action, AudioAction::CardCommand { keyword, .. }
                        if keyword.starts_with("软件:"));
                    if let Some(done) = pipe.take_ready_app_retry() {
                        fired |= resolve_retry(&done.text, &done.retry, &pipe.switch_catalog, bots)
                            .is_some();
                    }
                    switched |= fired;
                    if fired && i >= spoken_from {
                        failed += 1;
                        println!("  [Correction] {first} -> {second_wav} delay={delay_frames} SWITCHED {} frames into the correction", i - spoken_from);
                    }
                    if let Some(retry) = pipe.take_app_retry() {
                        requested |= i < spoken_from;
                        let started = Instant::now();
                        let text = second.transcribe(&retry.samples)?;
                        let done = FinishedRetry { epoch: 0, retry, text, started };
                        waiting = Some((i + 1 + delay_frames, done));
                    }
                }
                runs += 1;
                // Phrases the main path understood never ask for a second opinion.
                asked += usize::from(requested);
                early += usize::from(requested && switched);
                void += usize::from(requested && !switched);
            }
        }
    }
    println!("  [Correction Summary] runs={runs}, second_opinions={asked}, voided={void}, before_correction={early}, wrong={failed}");
    if failed > 0 || (asked > 0 && (void == 0 || early == 0)) {
        return Err(format!("CORRECTION FAIL: wrong={failed}, voided={void}, early={early}"));
    }
    Ok(())
}
