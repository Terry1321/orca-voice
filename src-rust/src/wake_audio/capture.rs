use crate::config::AppConfig;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};

pub const TARGET_SAMPLE_RATE: u32 = 16000;
pub const FRAME_SAMPLES: usize = 512; // 32ms @ 16kHz
pub const VAD_MAX_GAIN: f32 = 6.0;

pub type MicSamplePacket = (Vec<f32>, usize, usize);

#[derive(Debug, Clone)]
pub struct AudioChunkStats {
    pub raw_rms: f32,
    pub agc_gain: f32,
    pub vad_gain: f32,
    #[allow(dead_code)]
    pub gate: f32,
    pub bars: [f32; 7],
    pub speech_energy: bool,
    #[allow(dead_code)]
    pub clipped_samples: usize,
}

pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for &s in samples {
        let v = s as f64;
        sum += v * v;
    }
    (sum / samples.len() as f64).sqrt() as f32
}

/// Exact 21-tap Hamming-windowed Sinc low-pass filter for 48kHz -> 16kHz decimation
/// (cutoff fc = 7200 Hz, normalized 0.15 of fs=48kHz).
fn fir21_48k_to_16k() -> &'static [f32; 21] {
    static KERNEL: OnceLock<[f32; 21]> = OnceLock::new();
    KERNEL.get_or_init(|| {
        const N: usize = 21;
        const M: f64 = (N - 1) as f64 / 2.0;
        const FC: f64 = 7200.0 / 48000.0; // 0.15
        let mut h = [0.0f64; N];
        let mut sum = 0.0f64;
        for (i, slot) in h.iter_mut().enumerate() {
            let x = i as f64 - M;
            let sinc = if x.abs() < 1e-12 {
                2.0 * FC
            } else {
                (2.0 * std::f64::consts::PI * FC * x).sin() / (std::f64::consts::PI * x)
            };
            let win =
                0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / (N - 1) as f64).cos();
            *slot = sinc * win;
            sum += *slot;
        }
        let mut out = [0.0f32; N];
        for i in 0..N {
            out[i] = (h[i] / sum) as f32;
        }
        out
    })
}

/// Anti-aliased downsampler to 16kHz mono f32.
pub struct ResamplerTo16k {
    src_rate: u32,
    channels: usize,
    frac_pos: f64,
    prev_mono: Vec<f32>,
}

impl ResamplerTo16k {
    pub fn new(src_rate: u32, channels: usize) -> Self {
        Self {
            src_rate,
            channels: channels.max(1),
            frac_pos: 0.0,
            prev_mono: Vec::new(),
        }
    }

    pub fn push_interleaved(&mut self, interleaved: &[f32], out_16k: &mut Vec<f32>) {
        if interleaved.is_empty() {
            return;
        }
        let ch = self.channels;
        let frames = interleaved.len() / ch;
        let mut mono = Vec::with_capacity(frames);
        if ch == 1 {
            mono.extend_from_slice(interleaved);
        } else {
            let inv = 1.0 / ch as f32;
            for f in 0..frames {
                let mut acc = 0.0f32;
                let base = f * ch;
                for c in 0..ch {
                    acc += interleaved[base + c];
                }
                mono.push(acc * inv);
            }
        }

        if self.src_rate == TARGET_SAMPLE_RATE {
            out_16k.extend_from_slice(&mono);
            return;
        }

        // Exact 48kHz -> 16kHz 3:1 decimation with 21-tap Hamming-windowed Sinc LPF
        if self.src_rate == 48000 {
            let fir = fir21_48k_to_16k();
            self.prev_mono.extend_from_slice(&mono);
            let mut idx = 0usize;
            while idx + 21 <= self.prev_mono.len() {
                let mut y = 0.0f32;
                for (k, &coef) in fir.iter().enumerate() {
                    y += self.prev_mono[idx + k] * coef;
                }
                out_16k.push(y);
                idx += 3;
            }
            if idx > 0 {
                self.prev_mono.drain(0..idx);
            }
            return;
        }

        // General anti-aliased ratio resampling (e.g., 22050 / 44100 Hz -> 16000 Hz)
        let ratio = self.src_rate as f64 / TARGET_SAMPLE_RATE as f64;
        self.prev_mono.extend_from_slice(&mono);
        let len = self.prev_mono.len();
        if len < 4 {
            return;
        }
        while self.frac_pos + 2.0 < len as f64 {
            let i = self.frac_pos.floor() as usize;
            let frac = (self.frac_pos - i as f64) as f32;
            let s0 = if i > 0 {
                0.25 * self.prev_mono[i - 1]
                    + 0.5 * self.prev_mono[i]
                    + 0.25 * self.prev_mono[i + 1]
            } else {
                self.prev_mono[i]
            };
            let s1 = 0.25 * self.prev_mono[i]
                + 0.5 * self.prev_mono[i + 1]
                + 0.25 * self.prev_mono[i + 2];
            out_16k.push(s0 + (s1 - s0) * frac);
            self.frac_pos += ratio;
        }
        let drop_n = (self.frac_pos.floor() as usize).saturating_sub(1);
        if drop_n > 0 && drop_n < self.prev_mono.len() {
            self.prev_mono.drain(0..drop_n);
            self.frac_pos -= drop_n as f64;
        }
    }
}

/// Smooth-Hold AGC (v6.0):
/// - Strictly obeys `settings.json` `agc_max_gain` (never hardcodes `.max(18.0)`).
/// - Uses peak-aware gain capping + soft limiter so sudden 2.0x speech after room-noise
///   pre-hold NEVER clips Zipformer KWS/ASR.
/// - Emits a separate low-gain (`<= 6.0x`) `vad_frame` so Silero VAD never glues room noise
///   into multi-second speech segments.
pub struct SmoothHoldAgc {
    noise_floor_gate: f32,
    target_rms: f32,
    max_gain: f32,
    hold_frames_max: u32,

    ambient_rms: f32,
    current_gain: f32,
    hold_frames: u32,
    frame_idx: u64,
    bar_smooth: [f32; 7],

    pub total_frames: u64,
    pub raw_rms_min: f32,
    pub raw_rms_max: f32,
    pub raw_rms_sum: f64,
    pub active_frames: u64,
}

impl SmoothHoldAgc {
    pub fn new(cfg: &AppConfig) -> Self {
        let hold_frames_max =
            ((cfg.agc_hold_sec * TARGET_SAMPLE_RATE as f32) / FRAME_SAMPLES as f32)
                .round()
                .max(1.0) as u32;
        Self {
            noise_floor_gate: cfg.noise_floor_gate,
            target_rms: cfg.agc_target_rms,
            max_gain: cfg.agc_max_gain.max(1.0),
            hold_frames_max,
            ambient_rms: 0.00018,
            current_gain: 1.0,
            hold_frames: 0,
            frame_idx: 0,
            bar_smooth: [0.08; 7],
            total_frames: 0,
            raw_rms_min: f32::MAX,
            raw_rms_max: 0.0,
            raw_rms_sum: 0.0,
            active_frames: 0,
        }
    }

    /// Adaptive gate bounded to [0.00025, 0.0018] so steady room noise (e.g. rms=0.0005)
    /// stays below gate once ambient_rms adapts, while normal/soft speech lifts cleanly.
    pub fn effective_gate(&self) -> f32 {
        let adaptive = (self.ambient_rms * 2.1).clamp(0.00025, 0.0018);
        adaptive.max(self.noise_floor_gate.clamp(0.00025, 0.0012))
    }

    pub fn reset(&mut self) {
        self.current_gain = 1.0;
        self.hold_frames = 0;
    }

    pub fn apply_calibration(&mut self, cfg: &AppConfig) {
        self.noise_floor_gate = cfg.noise_floor_gate;
        self.target_rms = cfg.agc_target_rms;
        self.max_gain = cfg.agc_max_gain.max(1.0);
    }

    /// Process one 512-sample frame (32ms @ 16kHz), returning `(agc_frame, vad_frame, stats)`.
    pub fn process_frame(&mut self, frame: &[f32]) -> (Vec<f32>, Vec<f32>, AudioChunkStats) {
        let raw_rms = compute_rms(frame);
        let frame_peak = frame
            .iter()
            .fold(0.0f32, |acc, &x| acc.max(x.abs()));

        self.total_frames += 1;
        self.frame_idx += 1;
        if raw_rms < self.raw_rms_min {
            self.raw_rms_min = raw_rms;
        }
        if raw_rms > self.raw_rms_max {
            self.raw_rms_max = raw_rms;
        }
        self.raw_rms_sum += raw_rms as f64;

        // Asymmetric ambient floor tracker: tracks room noise accurately (up to 0.0010)
        // without chasing speech peaks!
        if raw_rms < self.ambient_rms {
            self.ambient_rms = (self.ambient_rms * 0.85 + raw_rms * 0.15).max(0.00004);
        } else if raw_rms < (self.ambient_rms * 2.4).max(0.00095) {
            self.ambient_rms = (self.ambient_rms * 0.90 + raw_rms * 0.10).min(0.0010);
        }

        let gate = self.effective_gate();
        let boost_cap = self.max_gain.max(1.0);
        let peak_safe_gain = if frame_peak > 1e-5 {
            (0.86 / frame_peak).clamp(1.0, boost_cap)
        } else {
            boost_cap
        };

        let prev_gain = self.current_gain.min(peak_safe_gain);
        let safe_idle_gain = (0.0012 / self.ambient_rms.max(0.0001)).clamp(1.0, 2.5);
        let speech_energy = raw_rms >= gate;

        if speech_energy {
            self.active_frames += 1;
            let desired = (self.target_rms / raw_rms.max(0.0004))
                .clamp(1.0, boost_cap)
                .min(peak_safe_gain);
            // Fast attack-down prevents loud onset clipping; smooth attack-up preserves envelope
            let alpha = if desired < self.current_gain { 0.88 } else { 0.55 };
            self.current_gain = (self.current_gain * (1.0 - alpha) + desired * alpha)
                .clamp(1.0, boost_cap)
                .min(peak_safe_gain);
            self.hold_frames = self.hold_frames_max;
        } else if self.hold_frames > 0 {
            self.hold_frames -= 1;
            self.current_gain = self.current_gain.min(peak_safe_gain).min(boost_cap);
        } else {
            self.current_gain = (self.current_gain * 0.90 + safe_idle_gain * 0.10)
                .clamp(1.0, boost_cap)
                .min(peak_safe_gain);
        }

        // Low-gain decoupled stream for Silero VAD (strictly <= 6.0x; <= 2.5x during silence)
        let vad_gain = if speech_energy || self.hold_frames > 0 {
            self.current_gain.min(VAD_MAX_GAIN).min(peak_safe_gain)
        } else {
            safe_idle_gain.min(2.5)
        };

        let n = frame.len();
        let mut agc_out = Vec::with_capacity(n);
        let mut vad_out = Vec::with_capacity(n);
        let mut clipped_samples = 0usize;

        if n > 0 {
            let inv_n = 1.0 / n as f32;
            let dg = self.current_gain - prev_gain;
            for (i, &x) in frame.iter().enumerate() {
                let g = prev_gain + dg * (i as f32 * inv_n);
                let y = x * g;
                let clamped = if y > 0.88 {
                    clipped_samples += 1;
                    0.88 + 0.08 * ((y - 0.88) / 0.25).tanh()
                } else if y < -0.88 {
                    clipped_samples += 1;
                    -0.88 + 0.08 * ((y + 0.88) / 0.25).tanh()
                } else {
                    y
                };
                agc_out.push(clamped.clamp(-0.96, 0.96));
                vad_out.push((x * vad_gain).clamp(-0.96, 0.96));
            }
        }

        // 7 fluid waveform bars driven by post-AGC speech envelope
        let eff_rms = (raw_rms * self.current_gain).min(0.18);
        let active_vis = speech_energy || self.hold_frames > 0;
        let norm_level = if active_vis {
            (eff_rms / 0.045).sqrt().clamp(0.0, 1.0)
        } else {
            0.0
        };
        let t = self.frame_idx as f32 * 0.34;
        let weights: [f32; 7] = [0.55, 0.78, 0.94, 1.0, 0.92, 0.76, 0.54];
        for (i, (bar, &w)) in self.bar_smooth.iter_mut().zip(weights.iter()).enumerate() {
            let wave = 0.70 + 0.30 * (t + i as f32 * 0.85).sin();
            let target = (0.08 + norm_level * w * wave * 0.92).clamp(0.08, 1.0);
            *bar = *bar * 0.45 + target * 0.55;
        }

        let stats = AudioChunkStats {
            raw_rms,
            agc_gain: self.current_gain,
            vad_gain,
            gate,
            bars: self.bar_smooth,
            speech_energy,
            clipped_samples,
        };
        (agc_out, vad_out, stats)
    }
}

pub struct MicCapture {
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    _stream: cpal::Stream,
    stop_flag: Arc<AtomicBool>,
}

impl MicCapture {
    pub fn start() -> Result<(Self, Receiver<MicSamplePacket>), String> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| "No default WASAPI input device found".to_string())?;
        let device_name = device.name().unwrap_or_else(|_| "Default Mic".to_string());
        let supported = device
            .default_input_config()
            .map_err(|e| format!("Failed to get default input config: {}", e))?;

        let sample_rate = supported.sample_rate().0;
        let channels = supported.channels();
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let (tx, rx): (Sender<MicSamplePacket>, Receiver<MicSamplePacket>) = mpsc::channel();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_cb = stop_flag.clone();

        let err_fn = |err| {
            crate::logger::log_event(
                "audio_error",
                serde_json::json!({ "error": format!("{}", err) }),
            );
        };

        let stream = match sample_format {
            cpal::SampleFormat::F32 => {
                let mut resampler = ResamplerTo16k::new(sample_rate, channels as usize);
                device.build_input_stream(
                    &config,
                    move |data: &[f32], _: &cpal::InputCallbackInfo| {
                        if stop_cb.load(Ordering::Relaxed) {
                            return;
                        }
                        let zeros = data.iter().filter(|&&x| x == 0.0).count();
                        let mut out =
                            Vec::with_capacity(data.len() / channels as usize / 2 + 16);
                        resampler.push_interleaved(data, &mut out);
                        let _ = tx.send((out, data.len(), zeros));
                    },
                    err_fn,
                    None,
                )
            }
            cpal::SampleFormat::I16 => {
                let mut resampler = ResamplerTo16k::new(sample_rate, channels as usize);
                device.build_input_stream(
                    &config,
                    move |data: &[i16], _: &cpal::InputCallbackInfo| {
                        if stop_cb.load(Ordering::Relaxed) {
                            return;
                        }
                        let zeros = data.iter().filter(|&&x| x == 0).count();
                        let f32s: Vec<f32> = data.iter().map(|&x| x as f32 / 32768.0).collect();
                        let mut out =
                            Vec::with_capacity(f32s.len() / channels as usize / 2 + 16);
                        resampler.push_interleaved(&f32s, &mut out);
                        let _ = tx.send((out, data.len(), zeros));
                    },
                    err_fn,
                    None,
                )
            }
            cpal::SampleFormat::U16 => {
                let mut resampler = ResamplerTo16k::new(sample_rate, channels as usize);
                device.build_input_stream(
                    &config,
                    move |data: &[u16], _: &cpal::InputCallbackInfo| {
                        if stop_cb.load(Ordering::Relaxed) {
                            return;
                        }
                        let zeros = data.iter().filter(|&&x| x == 32768).count();
                        let f32s: Vec<f32> = data
                            .iter()
                            .map(|&x| (x as f32 - 32768.0) / 32768.0)
                            .collect();
                        let mut out =
                            Vec::with_capacity(f32s.len() / channels as usize / 2 + 16);
                        resampler.push_interleaved(&f32s, &mut out);
                        let _ = tx.send((out, data.len(), zeros));
                    },
                    err_fn,
                    None,
                )
            }
            other => {
                return Err(format!("Unsupported WASAPI sample format: {:?}", other));
            }
        }
        .map_err(|e| format!("build_input_stream failed: {}", e))?;

        stream
            .play()
            .map_err(|e| format!("WASAPI stream.play failed: {}", e))?;

        Ok((
            Self {
                device_name,
                sample_rate,
                channels,
                _stream: stream,
                stop_flag,
            },
            rx,
        ))
    }
}

impl Drop for MicCapture {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

pub fn load_wav_16k(path: &str) -> Result<Vec<f32>, String> {
    let mut reader =
        hound::WavReader::open(path).map_err(|e| format!("open wav {}: {}", path, e))?;
    let spec = reader.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
        hound::SampleFormat::Int => {
            let max_val = ((1i64 << (spec.bits_per_sample - 1)) as f32).max(1.0);
            reader
                .samples::<i32>()
                .filter_map(Result::ok)
                .map(|s| s as f32 / max_val)
                .collect()
        }
    };
    let mut resampler = ResamplerTo16k::new(spec.sample_rate, spec.channels as usize);
    let mut out = Vec::new();
    resampler.push_interleaved(&interleaved, &mut out);
    Ok(out)
}
