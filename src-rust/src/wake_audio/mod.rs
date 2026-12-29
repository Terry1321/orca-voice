//! Layer 1: microphone in, wake word or one complete sentence out
//! (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §二). No command, app or card is known here.
pub mod capture;
pub mod segmenter;

use crate::config::AppConfig;
use crate::enrollment::EnrollmentProfile;
use crate::logger;
use crate::sherpa_ffi::{KeywordSpotter, SherpaLib, SileroVad};
use capture::{AudioChunkStats, SmoothHoldAgc, FRAME_SAMPLES};
use segmenter::{Segmenter, Sentence};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

const DICTATION_MAX_SAMPLES: usize = 16000 * 45;
const WAKE_BUFFER_SAMPLES: usize = 16000 * 4;
/// The wake spotter is only reset after this much silence and this long after the last reset.
const WAKE_RESET_SILENCE_FRAMES: u32 = 38;
const WAKE_RESET_INTERVAL: Duration = Duration::from_secs(3);

const FRAME: Duration = Duration::from_millis(1000 * FRAME_SAMPLES as u64 / 16000);
/// 256ms in front of a wake word or a dictation; the recorded wake words were cut the same way.
const RING_FRAMES: usize = 8;

fn push_ring(ring: &mut VecDeque<Vec<f32>>, frame: &[f32]) {
    if ring.len() >= RING_FRAMES {
        ring.pop_front();
    }
    ring.push_back(frame.to_vec());
}

/// What the microphone is used for right now. Chosen by the session, once per frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenMode {
    /// Wake word only; `sentences` also cuts sentences (the settings window can be closed by voice).
    Standby { sentences: bool },
    Sentences,
    /// Long dictation through another recogniser. `record` keeps the raw sound as a fallback.
    Dictation { record: bool },
    Off,
}

/// The first moments of a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// A word begun too early is kept and heard whole as soon as the card listens.
    KeepWord,
    /// A sentence begun too early is cut out whole and marked (`Sentence::in_guard`); it must not be obeyed.
    MarkSentence,
}

#[derive(Debug, Clone)]
pub enum AudioAction {
    None,
    /// `how` says which of the two wake paths fired.
    Wake { how: String },
    Sentence(Sentence),
}

#[derive(Debug, Clone)]
pub struct AudioFrameOutput {
    pub stats: AudioChunkStats,
    pub vad_speech: bool,
    pub action: AudioAction,
}

#[derive(Default)]
struct StandbySpeech {
    pcm: Vec<f32>,
    started: Option<Instant>,
    peak_rms: f32,
    peak_gain: f32,
}

/// The single frame processor shared by the daemon and every audio test.
pub struct AudioPipeline {
    pub agc: SmoothHoldAgc,
    pub vad: SileroVad,
    pub kws_wake: KeywordSpotter,
    segmenter: Segmenter,
    preroll: VecDeque<Vec<f32>>,
    standby: StandbySpeech,
    wake_silence_frames: u32,
    last_wake_reset: Instant,
    deaf_until: Option<Instant>,
    /// What a card does with a sentence begun while it is deaf.
    guard: Guard,
    dictation: Vec<f32>,
}

impl AudioPipeline {
    pub fn new(cfg: &AppConfig, lib: &Arc<SherpaLib>) -> Result<Self, String> {
        let kws_wake = KeywordSpotter::new(
            Arc::clone(lib),
            &cfg.kws_encoder,
            &cfg.kws_decoder,
            &cfg.kws_joiner,
            &cfg.kws_tokens,
            &cfg.kws_wake_keywords,
            cfg.kws_score,
            cfg.kws_threshold,
            1,
        )?;
        let vad = SileroVad::new(
            Arc::clone(lib),
            &cfg.silero_vad_model,
            cfg.vad_threshold,
            cfg.vad_min_silence_sec,
            cfg.vad_min_speech_sec,
            45.0,
        )?;
        Ok(Self {
            agc: SmoothHoldAgc::new(cfg),
            vad,
            kws_wake,
            segmenter: Segmenter::default(),
            preroll: VecDeque::new(),
            standby: StandbySpeech::default(),
            wake_silence_frames: 0,
            last_wake_reset: Instant::now(),
            deaf_until: None,
            guard: Guard::KeepWord,
            dictation: Vec::new(),
        })
    }

    /// Drops everything heard so far. `full` also resets the gain and the wake spotter.
    pub fn reset(&mut self, full: bool) {
        self.vad.reset();
        self.segmenter.reset();
        self.preroll.clear();
        self.standby = StandbySpeech::default();
        self.deaf_until = None;
        if full {
            self.agc.reset();
            self.kws_wake.reset_stream();
        }
    }

    /// Obeys no sentence until `ms` from now, so the tail of the last one cannot act on a new card.
    pub fn arm_guard(&mut self, now: Instant, ms: u64, guard: Guard) {
        self.reset(false);
        self.guard = guard;
        self.segmenter.set_guard(true);
        self.deaf_until = Some(now + Duration::from_millis(ms));
    }

    /// Someone is in the middle of a sentence.
    pub fn is_hearing(&self) -> bool {
        self.segmenter.is_open()
    }

    /// Something loud, voice or not, has sounded since the last sentence ended.
    pub fn has_sounded_since(&self) -> bool {
        self.segmenter.has_sounded_since()
    }

    pub fn clear_dictation(&mut self) {
        self.dictation.clear();
    }

    pub fn take_dictation(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.dictation)
    }

    pub fn process_audio_frame(
        &mut self,
        frame: &[f32],
        now: Instant,
        mode: ListenMode,
        enrolled: Option<&EnrollmentProfile>,
    ) -> AudioFrameOutput {
        let (agc_frame, vad_frame, stats) = self.agc.process_frame(frame);
        // The detector gets its own quieter signal (at most 6x), so amplified hum is not a voice.
        self.vad.accept_waveform(&vad_frame);
        let vad_speech = self.vad.is_speech_detected();
        self.vad.drain_segments();
        self.segmenter.follow_room(vad_speech, stats.raw_rms);

        let action = match mode {
            ListenMode::Standby { sentences } => {
                match self.standby_frame(frame, &agc_frame, &stats, vad_speech, now, enrolled) {
                    AudioAction::None if sentences => self.sentence_frame(frame, &stats, vad_speech, now),
                    other => other,
                }
            }
            ListenMode::Sentences => {
                push_ring(&mut self.preroll, frame);
                self.sentence_frame(frame, &stats, vad_speech, now)
            }
            ListenMode::Dictation { record } => {
                self.record_dictation(frame, record);
                self.sentence_frame(frame, &stats, vad_speech, now)
            }
            ListenMode::Off => {
                push_ring(&mut self.preroll, frame);
                AudioAction::None
            }
        };
        AudioFrameOutput { stats, vad_speech, action }
    }

    fn sentence_frame(&mut self, frame: &[f32], stats: &AudioChunkStats, vad: bool, now: Instant) -> AudioAction {
        if let Some(until) = self.deaf_until {
            // `now` is the end of this frame; its beginning counts.
            if now >= until + FRAME {
                self.deaf_until = None;
                self.segmenter.set_guard(false);
            } else if self.guard == Guard::KeepWord {
                self.segmenter.hold_back(frame, stats.raw_rms);
                return AudioAction::None;
            }
        }
        self.segmenter.push(frame, vad, stats.raw_rms, now).map_or(AudioAction::None, AudioAction::Sentence)
    }

    fn record_dictation(&mut self, frame: &[f32], record: bool) {
        if !record {
            push_ring(&mut self.preroll, frame);
            return;
        }
        if self.dictation.is_empty() {
            self.preroll.iter().for_each(|f| self.dictation.extend_from_slice(f));
        }
        if self.dictation.len() < DICTATION_MAX_SAMPLES {
            self.dictation.extend_from_slice(frame);
        }
    }

    fn standby_frame(
        &mut self,
        frame: &[f32],
        agc_frame: &[f32],
        stats: &AudioChunkStats,
        vad_speech: bool,
        now: Instant,
        enrolled: Option<&EnrollmentProfile>,
    ) -> AudioAction {
        if vad_speech {
            self.wake_silence_frames = 0;
            if self.standby.started.is_none() {
                self.standby = StandbySpeech { started: Some(now), ..Default::default() };
                self.preroll.iter().for_each(|f| self.standby.pcm.extend_from_slice(f));
            }
            self.standby.peak_rms = self.standby.peak_rms.max(stats.raw_rms);
            self.standby.peak_gain = self.standby.peak_gain.max(stats.agc_gain);
            if self.standby.pcm.len() < WAKE_BUFFER_SAMPLES {
                self.standby.pcm.extend_from_slice(frame);
            }
        } else {
            self.wake_silence_frames = self.wake_silence_frames.saturating_add(1);
            push_ring(&mut self.preroll, frame);
            if self.standby.started.is_some() {
                let speech = std::mem::take(&mut self.standby);
                if let Some(how) = match_enrolled(&speech, now, enrolled) {
                    self.reset_wake(now);
                    return AudioAction::Wake { how };
                }
            }
            if self.wake_silence_frames >= WAKE_RESET_SILENCE_FRAMES
                && now.saturating_duration_since(self.last_wake_reset) >= WAKE_RESET_INTERVAL
            {
                self.reset_wake(now);
            }
        }
        match self.kws_wake.accept_and_decode(agc_frame) {
            Some(keyword) => {
                self.standby = StandbySpeech::default();
                self.reset_wake(now);
                logger::log_event(
                    "kws_hit",
                    json!({ "keyword": keyword, "raw_rms": stats.raw_rms, "agc_gain": stats.agc_gain }),
                );
                AudioAction::Wake { how: format!("kws_wake:{keyword}") }
            }
            None => AudioAction::None,
        }
    }

    fn reset_wake(&mut self, now: Instant) {
        self.kws_wake.reset_stream();
        self.last_wake_reset = now;
    }
}

/// The user's own recorded wake word, checked when the spotter stayed silent.
fn match_enrolled(speech: &StandbySpeech, now: Instant, enrolled: Option<&EnrollmentProfile>) -> Option<String> {
    let dur_ms = now.saturating_duration_since(speech.started?).as_millis() as u64;
    let result = enrolled.filter(|_| dur_ms >= 280).map(|p| p.match_audio(&speech.pcm, speech.peak_rms));
    if let Some(m) = result.as_ref().filter(|m| m.matched) {
        logger::log_event(
            "enrollment_dtw_wake",
            json!({
                "hits": m.hits, "avg_score": m.avg_score, "max_score": m.max_score, "threshold": m.threshold,
                "raw_rms_peak": speech.peak_rms, "dur_ms": dur_ms,
            }),
        );
        return Some("enrollment_dtw_wake".to_string());
    }
    if dur_ms >= 250 {
        logger::log_event(
            "standby_speech_no_wake",
            json!({
                "dur_ms": dur_ms,
                "raw_rms_peak": speech.peak_rms,
                "agc_gain_peak": speech.peak_gain,
                "dtw_reject_reason": result.as_ref().map_or("no_profile", |m| m.reject_reason.as_str()),
                "dtw_scores": result.as_ref().map(|m| m.scores.clone()).unwrap_or_default(),
                "dtw_threshold": result.as_ref().map_or(0.0, |m| m.threshold),
            }),
        );
    }
    None
}
