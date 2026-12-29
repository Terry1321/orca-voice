use crate::wake_audio::capture::compute_rms;
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const SAMPLE_RATE: f32 = 16000.0;
const FRAME_LEN: usize = 400; // 25ms @ 16kHz
const HOP_LEN: usize = 160;   // 10ms @ 16kHz
const FFT_SIZE: usize = 512;
const NUM_MELS: usize = 32;
const F_MIN: f32 = 80.0;
const F_MAX: f32 = 7200.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrolledTemplate {
    pub index: usize,
    pub wav_file: String,
    pub duration_sec: f32,
    pub raw_rms: f32,
    pub frames: Vec<[f32; NUM_MELS]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrollmentProfile {
    pub wake_word: String,
    pub created_at: String,
    pub templates: Vec<EnrolledTemplate>,
    pub self_similarities: Vec<f32>,
    pub dtw_threshold: f32,
    pub min_dur_sec: f32,
    pub max_dur_sec: f32,
    pub median_raw_rms: f32,
    pub calibrated_speech_floor: f32,
    pub kws_self_check_hits: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnrollmentMatchResult {
    pub matched: bool,
    pub hits: usize,
    pub threshold: f32,
    pub scores: Vec<f32>,
    pub avg_score: f32,
    pub max_score: f32,
    pub reject_reason: String,
    pub trimmed_dur_sec: f32,
}

fn hz_to_mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10.0f32.powf(mel / 2595.0) - 1.0)
}

fn hamming_window() -> &'static [f32; FRAME_LEN] {
    static WIN: OnceLock<[f32; FRAME_LEN]> = OnceLock::new();
    WIN.get_or_init(|| {
        let mut w = [0.0f32; FRAME_LEN];
        for (i, slot) in w.iter_mut().enumerate() {
            *slot = 0.54 - 0.46 * (2.0 * PI * i as f32 / (FRAME_LEN - 1) as f32).cos();
        }
        w
    })
}

fn mel_filterbank() -> &'static Vec<Vec<(usize, f32)>> {
    static FB: OnceLock<Vec<Vec<(usize, f32)>>> = OnceLock::new();
    FB.get_or_init(|| {
        let n_bins = FFT_SIZE / 2 + 1;
        let mel_min = hz_to_mel(F_MIN);
        let mel_max = hz_to_mel(F_MAX);
        let mut points = Vec::with_capacity(NUM_MELS + 2);
        for i in 0..(NUM_MELS + 2) {
            let mel = mel_min + (mel_max - mel_min) * (i as f32 / (NUM_MELS + 1) as f32);
            let hz = mel_to_hz(mel);
            let bin = ((FFT_SIZE as f32 + 1.0) * hz / SAMPLE_RATE).floor() as usize;
            points.push(bin.min(n_bins - 1));
        }
        let mut bank = Vec::with_capacity(NUM_MELS);
        for m in 0..NUM_MELS {
            let left = points[m];
            let center = points[m + 1].max(left + 1).min(n_bins - 1);
            let right = points[m + 2].max(center + 1).min(n_bins - 1);
            let mut weights = Vec::new();
            for k in left..center {
                let w = (k - left) as f32 / (center - left) as f32;
                if w > 0.0 {
                    weights.push((k, w));
                }
            }
            for k in center..=right {
                let w = if right > center {
                    (right - k) as f32 / (right - center) as f32
                } else {
                    1.0
                };
                if w > 0.0 {
                    weights.push((k, w));
                }
            }
            bank.push(weights);
        }
        bank
    })
}

/// Pure Rust in-place radix-2 Cooley-Tukey FFT (N=512, zero external crates).
pub(crate) fn fft_512(re: &mut [f32; FFT_SIZE], im: &mut [f32; FFT_SIZE]) {
    let n = FFT_SIZE;
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = -2.0 * PI / len as f32;
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        let half = len >> 1;
        let mut i = 0usize;
        while i < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * w_re - im[i + k + half] * w_im;
                let v_im = re[i + k + half] * w_im + im[i + k + half] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// Trim leading/trailing silence/noise using adaptive noise-floor + peak-RMS gating
/// so DTW compares pure vocal contours cleanly across both loud and very quiet voices.
pub fn trim_speech_edges(samples: &[f32]) -> &[f32] {
    if samples.len() < FRAME_LEN * 2 {
        return samples;
    }
    let step = 160usize;
    let n_chunks = samples.len() / step;
    if n_chunks < 6 {
        return samples;
    }
    let mut chunk_rms = Vec::with_capacity(n_chunks);
    for c in 0..n_chunks {
        chunk_rms.push(compute_rms(&samples[c * step..(c + 1) * step]));
    }
    let mut sorted = chunk_rms.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let noise_floor = sorted[(n_chunks as f32 * 0.15) as usize];
    let peak_rms = sorted[((n_chunks as f32 * 0.95) as usize).min(n_chunks - 1)];
    if peak_rms < 1e-6 {
        return samples;
    }
    let thresh = (noise_floor * 2.0).max(peak_rms * 0.15).max(1e-5);
    let mut start_chunk = 0usize;
    let mut end_chunk = n_chunks;
    for (c, &rms) in chunk_rms.iter().enumerate() {
        if rms >= thresh {
            start_chunk = c.saturating_sub(2);
            break;
        }
    }
    for (c, &rms) in chunk_rms.iter().enumerate().rev() {
        if rms >= thresh {
            end_chunk = (c + 3).min(n_chunks);
            break;
        }
    }
    if end_chunk <= start_chunk + 4 {
        return samples;
    }
    &samples[start_chunk * step..end_chunk * step]
}

/// Extract 32-dim Log-Mel features with RMS normalization, pre-emphasis (0.97), 25ms Hamming window,
/// 10ms hop, utterance-level CMVN (zero mean, unit variance per bin), and L2 frame normalization.
#[allow(dead_code)]
pub fn extract_log_mel_cmvn(raw_samples: &[f32]) -> Vec<[f32; NUM_MELS]> {
    extract_log_mel_cmvn_trimmed(trim_speech_edges(raw_samples))
}

fn extract_log_mel_cmvn_trimmed(trimmed: &[f32]) -> Vec<[f32; NUM_MELS]> {
    if trimmed.len() < FRAME_LEN {
        return Vec::new();
    }

    // RMS-normalize to 0.1 so Log-Mel epsilon (1e-10) is strictly scale-invariant across 0.1x..10x volume
    let rms = compute_rms(trimmed).max(1e-6);
    let norm_gain = 0.1 / rms;

    // Pre-emphasis (0.97)
    let mut emph = Vec::with_capacity(trimmed.len());
    emph.push(trimmed[0] * norm_gain);
    for i in 1..trimmed.len() {
        emph.push((trimmed[i] - 0.97 * trimmed[i - 1]) * norm_gain);
    }

    let win = hamming_window();
    let fb = mel_filterbank();
    let n_frames = (emph.len() - FRAME_LEN) / HOP_LEN + 1;
    // Cap at 300 frames (3.0s) for <5ms DTW
    let n_frames = n_frames.min(300);
    let mut feats: Vec<[f32; NUM_MELS]> = Vec::with_capacity(n_frames);

    let mut re = [0.0f32; FFT_SIZE];
    let mut im = [0.0f32; FFT_SIZE];
    let mut power = [0.0f32; FFT_SIZE / 2 + 1];

    for f in 0..n_frames {
        let off = f * HOP_LEN;
        re.fill(0.0);
        im.fill(0.0);
        for i in 0..FRAME_LEN {
            re[i] = emph[off + i] * win[i];
        }
        fft_512(&mut re, &mut im);
        for k in 0..=(FFT_SIZE / 2) {
            power[k] = re[k] * re[k] + im[k] * im[k];
        }
        let mut mel = [0.0f32; NUM_MELS];
        for (m, weights) in fb.iter().enumerate() {
            let mut e = 0.0f32;
            for &(k, w) in weights {
                e += power[k] * w;
            }
            mel[m] = (e + 1e-10).ln();
        }
        feats.push(mel);
    }

    if feats.is_empty() {
        return feats;
    }

    // Utterance-level CMVN (invariant to microphone gain / distance)
    let nf = feats.len() as f32;
    for m in 0..NUM_MELS {
        let mut mean = 0.0f32;
        for f in &feats {
            mean += f[m];
        }
        mean /= nf;
        let mut var = 0.0f32;
        for f in &feats {
            let d = f[m] - mean;
            var += d * d;
        }
        let std = (var / nf).sqrt().max(1e-5);
        for f in &mut feats {
            f[m] = (f[m] - mean) / std;
        }
    }

    // L2-normalize each frame vector for ultra-fast cosine distance in DTW
    for f in &mut feats {
        let mut norm_sq = 0.0f32;
        for &v in f.iter() {
            norm_sq += v * v;
        }
        let inv = 1.0 / norm_sq.sqrt().max(1e-6);
        for v in f.iter_mut() {
            *v *= inv;
        }
    }

    // 2x frame subsampling (20ms effective frame rate) -> 4x faster DTW (<2ms) with cleaner contour!
    if feats.len() >= 12 {
        let mut sub = Vec::with_capacity(feats.len() / 2);
        let mut i = 0;
        while i + 1 < feats.len() {
            let mut avg = [0.0f32; NUM_MELS];
            let mut norm_sq = 0.0f32;
            for m in 0..NUM_MELS {
                avg[m] = 0.5 * (feats[i][m] + feats[i + 1][m]);
                norm_sq += avg[m] * avg[m];
            }
            let inv = 1.0 / norm_sq.sqrt().max(1e-6);
            for v in &mut avg {
                *v *= inv;
            }
            sub.push(avg);
            i += 2;
        }
        return sub;
    }

    feats
}

/// Normalized DTW cosine similarity with Sakoe-Chiba ±20% band constraint.
/// Returns similarity in [-1.0, 1.0] (higher = closer acoustic match).
pub fn dtw_cosine_similarity(a: &[[f32; NUM_MELS]], b: &[[f32; NUM_MELS]]) -> f32 {
    let n = a.len();
    let m = b.len();
    if n < 4 || m < 4 {
        return 0.0;
    }
    // Reject extreme length ratio (> 1.8x) immediately
    let ratio = (n.max(m) as f32) / (n.min(m) as f32);
    if ratio > 1.85 {
        return 0.0;
    }

    let band = ((n.max(m) as f32 * 0.20).ceil() as isize).max(4);
    let inf = 1e9f32;
    let mut prev = vec![inf; m + 1];
    let mut curr = vec![inf; m + 1];
    prev[0] = 0.0;

    for i in 1..=n {
        curr.fill(inf);
        let center_j = ((i as f32) * (m as f32) / (n as f32)).round() as isize;
        let j_start = (center_j - band).max(1) as usize;
        let j_end = (center_j + band).min(m as isize) as usize;
        let va = &a[i - 1];
        for j in j_start..=j_end {
            let vb = &b[j - 1];
            let mut dot = 0.0f32;
            for k in 0..NUM_MELS {
                dot += va[k] * vb[k];
            }
            let cost = (1.0 - dot).clamp(0.0, 2.0);
            let best_prev = prev[j - 1].min(prev[j]).min(curr[j - 1]);
            curr[j] = cost + best_prev;
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    let total_cost = prev[m];
    if !total_cost.is_finite() || total_cost >= inf * 0.5 {
        return 0.0;
    }
    // Normalize by average path length ~ (n + m) / 2 (or exact diagonal-equivalent steps)
    let norm_len = 0.5 * (n + m) as f32;
    let avg_cost = total_cost / norm_len;
    (1.0 - avg_cost).clamp(-1.0, 1.0)
}

pub fn save_wav_16k(path: &Path, samples: &[f32]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer =
        hound::WavWriter::create(path, spec).map_err(|e| format!("create wav: {}", e))?;
    for &s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        writer
            .write_sample(v)
            .map_err(|e| format!("write wav sample: {}", e))?;
    }
    writer.finalize().map_err(|e| format!("finalize wav: {}", e))
}

impl EnrollmentProfile {
    pub fn build_from_recordings(
        enroll_dir: &Path,
        wake_word: &str,
        recordings: &[(Vec<f32>, f32)], // (16kHz samples, raw_rms)
        kws_self_check_hits: usize,
    ) -> Result<Self, String> {
        if recordings.len() < 3 {
            return Err("需要至少 3 遍唤醒词录音才能建立声学模板".to_string());
        }
        let _ = fs::create_dir_all(enroll_dir);

        let mut templates = Vec::with_capacity(recordings.len());
        let mut durs = Vec::with_capacity(recordings.len());
        let mut rms_list = Vec::with_capacity(recordings.len());

        for (i, (samples, raw_rms)) in recordings.iter().enumerate() {
            let trimmed = trim_speech_edges(samples);
            let dur = trimmed.len() as f32 / SAMPLE_RATE;
            let frames = extract_log_mel_cmvn_trimmed(trimmed);
            if frames.len() < 8 {
                return Err(format!("第 {} 遍录音过短，无法提取有效声学特征", i + 1));
            }
            let wav_name = format!("wake_{}.wav", i + 1);
            save_wav_16k(&enroll_dir.join(&wav_name), samples)?;
            templates.push(EnrolledTemplate {
                index: i + 1,
                wav_file: wav_name,
                duration_sec: dur,
                raw_rms: *raw_rms,
                frames,
            });
            durs.push(dur);
            rms_list.push(*raw_rms);
        }

        // Pairwise self-similarity across the 3 enrolled passes
        let mut self_sims = Vec::new();
        for i in 0..templates.len() {
            for j in (i + 1)..templates.len() {
                self_sims.push(dtw_cosine_similarity(
                    &templates[i].frames,
                    &templates[j].frames,
                ));
            }
        }
        let min_self = self_sims
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        // Conservative threshold derived from speaker's own cross-similarity:
        // stays strictly above competitor phrases while accepting natural volume/speed variance
        let dtw_threshold = (min_self - 0.11).clamp(0.52, 0.82);

        durs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        rms_list.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let min_dur_sec = durs[0];
        let max_dur_sec = *durs.last().unwrap_or(&durs[0]);
        let median_raw_rms = rms_list[rms_list.len() / 2];
        let calibrated_speech_floor = (median_raw_rms * 0.06).clamp(0.00025, 0.0010);

        let profile = Self {
            wake_word: wake_word.to_string(),
            created_at: chrono::Local::now().to_rfc3339(),
            templates,
            self_similarities: self_sims,
            dtw_threshold,
            min_dur_sec,
            max_dur_sec,
            median_raw_rms,
            calibrated_speech_floor,
            kws_self_check_hits,
        };
        profile.save(enroll_dir)?;
        Ok(profile)
    }

    pub fn save(&self, enroll_dir: &Path) -> Result<(), String> {
        let _ = fs::create_dir_all(enroll_dir);
        let path = enroll_dir.join("profile.json");
        let pretty = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, pretty).map_err(|e| format!("save profile.json: {}", e))
    }

    pub fn load(enroll_dir: &Path) -> Option<Self> {
        Self::load_for_wake_word(enroll_dir, crate::config::DEFAULT_WAKE_WORD)
    }

    /// v6.2.0 Smooth wake-word migration:
    /// If an existing `profile.json` belongs to an older wake word (e.g. `"小卡同学"` != `"小冰小冰"`),
    /// gracefully degrade to `None` (`wake_enrolled = false`) so KWS `"小冰小冰"` works out of the box
    /// without deleting old files or touching `enrollment/commands/`.
    pub fn load_for_wake_word(enroll_dir: &Path, expected_wake_word: &str) -> Option<Self> {
        let path = enroll_dir.join("profile.json");
        let text = fs::read_to_string(path).ok()?;
        let prof: Self = serde_json::from_str(&text).ok()?;
        if prof.templates.len() < 3 {
            return None;
        }
        let exp = expected_wake_word.trim();
        if !exp.is_empty() && prof.wake_word.trim() != exp {
            crate::logger::log_event(
                "enrollment_legacy_wake_word_skipped",
                serde_json::json!({
                    "profile_wake_word": prof.wake_word,
                    "expected_wake_word": exp,
                    "action": "graceful_fallback_kws_only",
                }),
            );
            return None;
        }
        Some(prof)
    }

    pub fn clear(enroll_dir: &Path) {
        for name in ["profile.json", "wake_1.wav", "wake_2.wav", "wake_3.wav"] {
            let p = enroll_dir.join(name);
            if p.exists() {
                let _ = fs::remove_file(p);
            }
        }
    }

    /// Match a candidate speech segment against the 3 personal templates (v6.0 calibrated gates).
    /// Uses `dur_max = (max_dur_sec * 1.85).clamp(1.6, 2.6)` and
    /// `effective_floor = (median_raw_rms * 0.06).clamp(0.00025, 0.0010)` so existing user
    /// profiles benefit immediately without re-enrolling, and always populates `reject_reason`.
    pub fn match_audio(&self, samples: &[f32], raw_rms_peak: f32) -> EnrollmentMatchResult {
        let trimmed = trim_speech_edges(samples);
        let dur = trimmed.len() as f32 / SAMPLE_RATE;
        let dur_min = (self.min_dur_sec * 0.60).clamp(0.28, 0.55);
        let dur_max = (self.max_dur_sec * 1.85).clamp(1.6, 2.6);
        let effective_floor = (self.median_raw_rms * 0.06).clamp(0.00025, 0.0010);

        if dur < dur_min {
            return EnrollmentMatchResult {
                matched: false,
                hits: 0,
                threshold: self.dtw_threshold,
                scores: vec![0.0; self.templates.len()],
                avg_score: 0.0,
                max_score: 0.0,
                reject_reason: format!("dur_too_short({:.2}s<{:.2}s)", dur, dur_min),
                trimmed_dur_sec: dur,
            };
        }
        if dur > dur_max {
            return EnrollmentMatchResult {
                matched: false,
                hits: 0,
                threshold: self.dtw_threshold,
                scores: vec![0.0; self.templates.len()],
                avg_score: 0.0,
                max_score: 0.0,
                reject_reason: format!("dur_too_long({:.2}s>{:.2}s)", dur, dur_max),
                trimmed_dur_sec: dur,
            };
        }
        if raw_rms_peak < effective_floor {
            return EnrollmentMatchResult {
                matched: false,
                hits: 0,
                threshold: self.dtw_threshold,
                scores: vec![0.0; self.templates.len()],
                avg_score: 0.0,
                max_score: 0.0,
                reject_reason: format!("rms_below_floor({:.5}<{:.5})", raw_rms_peak, effective_floor),
                trimmed_dur_sec: dur,
            };
        }
        let cand = extract_log_mel_cmvn_trimmed(trimmed);
        if cand.len() < 8 {
            return EnrollmentMatchResult {
                matched: false,
                hits: 0,
                threshold: self.dtw_threshold,
                scores: vec![0.0; self.templates.len()],
                avg_score: 0.0,
                max_score: 0.0,
                reject_reason: "too_few_mel_frames".to_string(),
                trimmed_dur_sec: dur,
            };
        }

        let mut scores = Vec::with_capacity(self.templates.len());
        let mut hits = 0usize;
        let mut sum = 0.0f32;
        let mut max_s = -1.0f32;
        for t in &self.templates {
            let s = dtw_cosine_similarity(&cand, &t.frames);
            scores.push(s);
            sum += s;
            if s > max_s {
                max_s = s;
            }
            if s >= self.dtw_threshold {
                hits += 1;
            }
        }
        let avg_score = if !scores.is_empty() {
            sum / scores.len() as f32
        } else {
            0.0
        };
        let matched = hits >= 2;
        let reject_reason = if matched {
            String::new()
        } else {
            format!(
                "dtw_below_threshold(hits={}/3,max={:.3}<{:.3})",
                hits, max_s, self.dtw_threshold
            )
        };
        EnrollmentMatchResult {
            matched,
            hits,
            threshold: self.dtw_threshold,
            scores,
            avg_score,
            max_score: max_s,
            reject_reason,
            trimmed_dur_sec: dur,
        }
    }
}
