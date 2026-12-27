//! `--e2e-v631`: tab, WeChat and app bar phrases through the production pipeline (CE-V631-9).
use crate::app_control::AppReadingMode;
use crate::app_retry::{resolve_retry, FinishedRetry, RETRY_SOURCE};
use crate::audio::{load_wav_16k, FRAME_SAMPLES};
use crate::audio_pipeline::{AudioAction, AudioPipeline, AudioPipelineContext};
use crate::config::AppConfig;
use crate::e2e_harness::default_eval_bots;
use crate::ordinal_eval::room_noise;
use crate::sensevoice::LazySenseVoiceManager;
use crate::state_machine::VoiceState;
use std::time::{Duration, Instant};

const PALETTE: VoiceState = VoiceState::CommandPalette;
const PICKER: VoiceState = VoiceState::ChoosingBotToOpen;
const PREVIEW: VoiceState = VoiceState::PreviewConfirm;
const WECHAT: VoiceState = VoiceState::ReadingApp(AppReadingMode::WeChat);
const BROWSER: VoiceState = VoiceState::ReadingApp(AppReadingMode::Browser);
const MIN_RECALL_PERCENT: usize = 90;

/// (wav stem, card states, the only command that may come out). `None`: nothing at all may come out.
const CASES: &[(&str, &[VoiceState], Option<&str>)] = &[
    ("tab_next", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_next2", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_right", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_switch_next", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_prev", &[PALETTE, BROWSER], Some("标签:prev")),
    ("tab_prev2", &[PALETTE, BROWSER], Some("标签:prev")),
    ("tab_left", &[PALETTE, BROWSER], Some("标签:prev")),
    ("tab_1", &[PALETTE, BROWSER], Some("标签:1")),
    ("tab_2", &[PALETTE, BROWSER], Some("标签:2")),
    ("tab_3", &[PALETTE, BROWSER], Some("标签:3")),
    ("tab_4", &[PALETTE, BROWSER], Some("标签:4")),
    ("tab_5", &[PALETTE, BROWSER], Some("标签:5")),
    ("tab_6", &[PALETTE, BROWSER], Some("标签:6")),
    ("tab_7", &[PALETTE, BROWSER], Some("标签:7")),
    ("tab_8", &[PALETTE, BROWSER], Some("标签:8")),
    ("tab_no3", &[PALETTE, BROWSER], Some("标签:3")),
    ("tab_last", &[PALETTE, BROWSER], Some("标签:last")),
    ("wx_focus", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("wx_input", &[PALETTE, WECHAT, BROWSER], Some("微信操作:focus")),
    ("wx_focus_full", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("wx_click", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("wx_down", &[PALETTE, WECHAT], Some("微信操作:down")),
    ("wx_up", &[PALETTE, WECHAT], Some("微信操作:up")),
    ("wx_bottom", &[PALETTE, WECHAT], Some("微信操作:bottom")),
    ("wx_top", &[PALETTE, WECHAT], Some("微信操作:top")),
    ("bar_type", &[WECHAT], Some("微信操作:focus")),
    ("bar_down", &[WECHAT, BROWSER], Some("往下滚")),
    ("bar_up", &[WECHAT, BROWSER], Some("往上滚")),
    ("bar_bottom", &[WECHAT, BROWSER], Some("滚到底部")),
    ("bar_top", &[WECHAT, BROWSER], Some("滚到顶部")),
    ("bar_close", &[WECHAT, BROWSER], Some("关闭")),
    ("ord_1", &[PALETTE, PICKER], Some("第一个")),
    ("ord_3", &[PALETTE, PICKER], Some("第三个")),
    // Written after the grammar was fixed, to check it on phrases it was not tuned with.
    ("h_next", &[PALETTE, WECHAT], Some("标签:next")),
    ("h_next_p", &[PALETTE, BROWSER], Some("标签:next")),
    ("h_prev_p", &[PALETTE, BROWSER], Some("标签:prev")),
    ("h_2", &[PALETTE, BROWSER], Some("标签:2")),
    ("h_5", &[PALETTE, BROWSER], Some("标签:5")),
    ("h_last", &[PALETTE, BROWSER], Some("标签:last")),
    ("h_focus", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("h_down", &[PALETTE, WECHAT], Some("微信操作:down")),
    ("h_up", &[PALETTE, WECHAT], Some("微信操作:up")),
    ("h_bottom", &[PALETTE, BROWSER], Some("微信操作:bottom")),
    ("hn_1", &[PALETTE, PICKER, BROWSER], None),
    ("hn_2", &[PALETTE, WECHAT], None),
    ("hn_3", &[PALETTE, PICKER, BROWSER], None),
    ("hn_4", &[PALETTE, BROWSER], None),
    ("hn_5", &[PALETTE, WECHAT], None),
    ("hn_6", &[PALETTE, BROWSER], None),
    ("hn_7", &[PALETTE, PICKER, BROWSER], None),
    ("hn_8", &[PALETTE, WECHAT], None),
    ("hn_9", &[PALETTE, PICKER, BROWSER], None),
    // Forbidden or ambiguous places.
    ("wx_focus", &[BROWSER, PICKER, PREVIEW], None),
    ("tab_next", &[PICKER, PREVIEW], None),
    ("tab_1", &[PICKER, PREVIEW], None),
    ("tab_3", &[PICKER, PREVIEW], None),
    ("tab_last", &[PICKER, PREVIEW], None),
    ("wx_down", &[PICKER, PREVIEW], None),
    ("bar_type", &[BROWSER], None),
    ("ord_1", &[WECHAT, BROWSER], None),
    ("ord_3", &[WECHAT, BROWSER], None),
    ("neg_tab", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_tab_next", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_tab_3", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_focus", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_click", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_scroll", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_wx_down", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_chat_tab", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_chat_input", &[PALETTE, WECHAT, BROWSER], None),
];

/// Reads `test_audio\\v631\\<stem>_{normal,fast}.wav`. Fails on any wrong or forbidden command, on
/// recall below 90%, and on a phrase that is never recognised.
pub fn run_control_audio(
    cfg: &AppConfig,
    pipe: &mut AudioPipeline,
    second: &mut LazySenseVoiceManager,
) -> Result<(), String> {
    let dir = AppConfig::test_audio_dir().join("v631");
    let bots = default_eval_bots(cfg);
    let mut now = Instant::now();
    let (mut total, mut hits, mut negatives, mut wrong) = (0usize, 0usize, 0usize, 0usize);
    let mut never = Vec::new();
    for (i, (stem, states, want)) in CASES.iter().enumerate() {
        let mut phrase_hits = 0;
        for state in *states {
            let ctx = AudioPipelineContext {
                state: *state,
                settings_visible: false,
                fallback_asr_recording: false,
                enroll_profile: None,
                cmd_enroll_profile: None,
                high_risk_confirm: false,
                bots: &bots,
            };
            for speed in ["normal", "fast"] {
                let wav = dir.join(format!("{stem}_{speed}.wav"));
                pipe.reset_for_state_change(true);
                let mut samples = room_noise(6400, 0.0002, 300 + i as u64);
                samples.extend(load_wav_16k(&wav.to_string_lossy())?);
                samples.extend(room_noise(16000, 0.00015, 350 + i as u64));
                let mut heard = Vec::new();
                let mut got: Vec<(String, &'static str)> = Vec::new();
                for chunk in samples.chunks(FRAME_SAMPLES) {
                    let mut frame = chunk.to_vec();
                    frame.resize(FRAME_SAMPLES, 0.0);
                    now += Duration::from_millis(32);
                    let out = pipe.process_audio_frame(&frame, now, &ctx);
                    if let Some(cap) = out.caption.filter(|c| c.is_final && !c.text.is_empty()) {
                        heard.push(cap.text);
                    }
                    if let AudioAction::CardCommand { keyword, source, .. } = out.action {
                        got.push((keyword, source));
                    }
                    if let Some(done) = pipe.take_ready_app_retry() {
                        heard.push(format!("2:{}", done.text));
                        let cat = &pipe.switch_catalog;
                        if let Some(cmd) = resolve_retry(&done.text, &done.retry, cat, &bots) {
                            got.push((cmd, RETRY_SOURCE));
                        }
                    }
                    if let Some(retry) = pipe.take_app_retry() {
                        let started = Instant::now();
                        let text = second.transcribe(&retry.samples)?;
                        pipe.park_app_retry(FinishedRetry { epoch: 0, retry, text, started });
                    }
                }
                let ok = got.len() == usize::from(want.is_some())
                    && got.first().map(|(k, _)| k.as_str()) == *want;
                let verdict = match (ok, got.is_empty()) {
                    (true, _) => "OK",
                    (false, true) => "MISS",
                    _ => "WRONG",
                };
                wrong += usize::from(verdict == "WRONG");
                if want.is_some() {
                    total += 1;
                    hits += usize::from(ok);
                    phrase_hits += usize::from(ok);
                } else {
                    negatives += 1;
                }
                println!(
                    "  [V631] {:20} {stem}_{speed} heard={heard:?} got={got:?} [{verdict}]",
                    state.as_str()
                );
            }
        }
        if want.is_some() && phrase_hits == 0 {
            never.push(*stem);
        }
    }
    println!(
        "  [V631 Summary] recall={hits}/{total}, negatives={negatives}, wrong={wrong}, never={never:?}"
    );
    if wrong > 0 || hits * 100 < total * MIN_RECALL_PERCENT || !never.is_empty() {
        return Err(format!("V631 FAIL: wrong={wrong}, recall={hits}/{total}, never recognised={never:?}"));
    }
    Ok(())
}
