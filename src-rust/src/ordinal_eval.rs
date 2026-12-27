use crate::audio::{load_wav_16k, FRAME_SAMPLES};
use crate::audio_pipeline::{AudioAction, AudioPipeline, AudioPipelineContext};
use crate::command_parser::ordinal_keyword_index;
use crate::config::AppConfig;
use crate::state_machine::VoiceState;
use std::time::{Duration, Instant};

pub fn room_noise(len: usize, rms: f32, seed: u64) -> Vec<f32> {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let u = ((x >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
        out.push(((u * 2.0 - 1.0) as f32) * rms * 1.732);
    }
    out
}

pub fn run_ordinal_confusion_matrix(
    pipe: &mut AudioPipeline,
    sim_now: &mut Instant,
) -> Result<(), String> {
    let dir = AppConfig::test_audio_dir().join("ordinals");
    // (filename, expected_index: Some(1..=6) or None for non-ordinal confusers)
    let cases: [(&str, Option<usize>); 20] = [
        ("ord1_normal.wav", Some(1)),
        ("ord1_fast.wav", Some(1)),
        ("ord1_veryfast.wav", Some(1)),
        ("ord1_quiet.wav", Some(1)),
        ("ord1_fast_quiet.wav", Some(1)),
        ("ord1_yihao.wav", Some(1)),
        ("ord1_xuanyi.wav", Some(1)),
        ("ord2_normal.wav", Some(2)),
        ("ord2_fast.wav", Some(2)),
        ("ord2_erhao.wav", Some(2)),
        ("ord3_normal.wav", Some(3)),
        ("ord3_fast.wav", Some(3)),
        ("ord4_normal.wav", Some(4)),
        ("ord4_fast.wav", Some(4)),
        ("ord5_normal.wav", Some(5)),
        ("ord5_fast.wav", Some(5)),
        ("ord6_normal.wav", Some(6)),
        ("ord6_fast.wav", Some(6)),
        ("neg_zhege.wav", None),
        ("neg_nage.wav", None),
    ];

    println!("  === Ordinal Confusion Matrix (20 WAVs, 100% production process_audio_frame) ===");
    let mut ord1_total = 0usize;
    let mut ord1_hits = 0usize;
    let mut ord1_to_ord2_errors = 0usize;
    let mut other_total = 0usize;
    let mut other_hits = 0usize;
    let mut cross_talk_errors = 0usize;
    let mut neg_false_hits = 0usize;

    let ctx = AudioPipelineContext {
        state: VoiceState::CommandPalette,
        settings_visible: false,
        fallback_asr_recording: false,
        enroll_profile: None,
        cmd_enroll_profile: None,
        high_risk_confirm: false,
        bots: &[],
    };

    for (idx_i, (fname, expected)) in cases.iter().enumerate() {
        let p = dir.join(fname);
        if !p.exists() {
            return Err(format!("Missing ordinal test WAV: {:?}", p));
        }
        pipe.reset_for_state_change(true);
        let mut samples = room_noise(6400, 0.0002, 300 + idx_i as u64);
        samples.extend(load_wav_16k(&p.to_string_lossy())?);
        samples.extend(room_noise(12800, 0.00015, 700 + idx_i as u64));

        let mut captions: Vec<String> = Vec::new();
        let mut got_kw: Option<(String, &'static str)> = None;
        for chunk in samples.chunks(FRAME_SAMPLES) {
            let mut f = chunk.to_vec();
            if f.len() < FRAME_SAMPLES {
                f.resize(FRAME_SAMPLES, 0.0);
            }
            *sim_now += Duration::from_millis(32);
            let out = pipe.process_audio_frame(&f, *sim_now, &ctx);
            if let Some(cap) = out.caption {
                if !cap.text.is_empty() {
                    captions.push(cap.text);
                }
            }
            if let AudioAction::CardCommand {
                keyword, source, ..
            } = out.action
            {
                got_kw = Some((keyword, source));
                break;
            }
        }

        let got_idx = got_kw.as_ref().and_then(|(k, _)| ordinal_keyword_index(k));
        let status = match (*expected, got_idx) {
            (Some(1), Some(1)) => {
                ord1_total += 1;
                ord1_hits += 1;
                "OK"
            }
            (Some(1), Some(2)) => {
                ord1_total += 1;
                ord1_to_ord2_errors += 1;
                cross_talk_errors += 1;
                "MISFIRE_1_TO_2"
            }
            (Some(1), Some(_)) => {
                ord1_total += 1;
                cross_talk_errors += 1;
                "CROSS_TALK"
            }
            (Some(1), None) => {
                ord1_total += 1;
                "MISS"
            }
            (Some(e), Some(g)) if e == g => {
                other_total += 1;
                other_hits += 1;
                "OK"
            }
            (Some(_), Some(_)) => {
                other_total += 1;
                cross_talk_errors += 1;
                "CROSS_TALK"
            }
            (Some(_), None) => {
                other_total += 1;
                "MISS"
            }
            (None, None) => "OK_REJECTED",
            (None, Some(_)) => {
                neg_false_hits += 1;
                "NEG_FALSE_HIT"
            }
        };

        println!(
            "    [Ord] {:20} expect={:?} => got={:?} ({:?}) [{}] caps={:?}",
            fname, expected, got_idx, got_kw, status, captions
        );
    }

    println!(
        "  [Ordinal Summary] ord1={}/{} (1->2_err={}), ord2..6={}/{}, cross_talk={}, neg_false={}",
        ord1_hits, ord1_total, ord1_to_ord2_errors, other_hits, other_total, cross_talk_errors, neg_false_hits
    );

    if ord1_to_ord2_errors > 0 {
        return Err(format!(
            "ORDINAL FAIL: ord1->ord2 errors={} (must be 0!)",
            ord1_to_ord2_errors
        ));
    }
    if cross_talk_errors > 0 {
        return Err(format!(
            "ORDINAL FAIL: cross_talk_errors={} (must be 0!)",
            cross_talk_errors
        ));
    }
    if neg_false_hits > 0 {
        return Err(format!(
            "ORDINAL FAIL: neg_false_hits={} (must be 0!)",
            neg_false_hits
        ));
    }
    if ord1_hits < 6 {
        return Err(format!(
            "ORDINAL FAIL: ord1 recall {}/{} < 6/{}",
            ord1_hits, ord1_total, ord1_total
        ));
    }
    if other_hits < other_total {
        return Err(format!(
            "ORDINAL FAIL: ord2..6 recall {}/{} < {}/{}",
            other_hits, other_total, other_total, other_total
        ));
    }
    Ok(())
}
