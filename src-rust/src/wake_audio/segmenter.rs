//! Cuts the microphone stream into complete sentences. Knows nothing about commands.
use super::capture::FRAME_SAMPLES;
use std::collections::VecDeque;
use std::time::Instant;

/// 256ms kept from before the voice was noticed, so the first consonant survives.
pub const PREROLL_FRAMES: usize = 8;
/// 320ms without a voice, after the detector's own hangover, end a sentence.
pub const END_SILENCE_FRAMES: u32 = 10;
/// Nobody speaks a command this long; the rest is dropped.
pub const MAX_SENTENCE_SAMPLES: usize = 16000 * 20;
/// Eight frames of preroll are always there, so anything shorter holds almost no voice.
const MIN_VOICED_FRAMES: u32 = 2;

/// One complete sentence of raw 16 kHz mono sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub pcm: Vec<f32>,
    pub peak_rms: f32,
    pub started: Instant,
    pub ended: Instant,
}

impl Sentence {
    pub fn seconds(&self) -> f32 {
        self.pcm.len() as f32 / 16000.0
    }
}

struct Open {
    pcm: Vec<f32>,
    peak_rms: f32,
    started: Instant,
    voiced: u32,
    silent: u32,
}

/// Preroll, voice, trailing silence.
pub struct Segmenter {
    preroll: VecDeque<Vec<f32>>,
    open: Option<Open>,
    room_rms: f32,
}

impl Default for Segmenter {
    fn default() -> Self {
        Self { preroll: VecDeque::with_capacity(PREROLL_FRAMES + 1), open: None, room_rms: 0.00012 }
    }
}

pub(super) fn push_ring(ring: &mut VecDeque<Vec<f32>>, frame: &[f32]) {
    if ring.len() >= PREROLL_FRAMES {
        ring.pop_front();
    }
    ring.push_back(frame.to_vec());
}

impl Segmenter {
    /// Forgets the sound so far; the measured room stays.
    pub fn reset(&mut self) {
        self.preroll.clear();
        self.open = None;
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The detector alone also fires on hum; a voice is louder than the room.
    fn is_voice(&self, vad_speech: bool, rms: f32) -> bool {
        vad_speech && rms >= (self.room_rms * 1.45).clamp(0.00008, 0.00045)
    }

    /// Follows the room while nobody speaks. Runs for every frame, whatever is listened for.
    pub fn follow_room(&mut self, vad_speech: bool, rms: f32) {
        if !vad_speech {
            self.room_rms = (self.room_rms * 0.96 + rms * 0.04).clamp(0.00003, 0.0005);
        }
    }

    pub fn push(&mut self, frame: &[f32], vad_speech: bool, rms: f32, now: Instant) -> Option<Sentence> {
        let voice = self.is_voice(vad_speech, rms);
        let Some(open) = &mut self.open else {
            if voice {
                let mut pcm: Vec<f32> = Vec::with_capacity(16000 * 3);
                self.preroll.drain(..).for_each(|f| pcm.extend(f));
                pcm.extend_from_slice(frame);
                self.open = Some(Open { pcm, peak_rms: rms, started: now, voiced: 1, silent: 0 });
            } else {
                push_ring(&mut self.preroll, frame);
            }
            return None;
        };
        if open.pcm.len() + FRAME_SAMPLES <= MAX_SENTENCE_SAMPLES {
            open.pcm.extend_from_slice(frame);
        }
        if voice {
            open.silent = 0;
            open.voiced += 1;
            open.peak_rms = open.peak_rms.max(rms);
            return None;
        }
        open.silent += 1;
        if open.silent < END_SILENCE_FRAMES {
            return None;
        }
        let done = self.open.take()?;
        (done.voiced >= MIN_VOICED_FRAMES).then_some(Sentence {
            pcm: done.pcm,
            peak_rms: done.peak_rms,
            started: done.started,
            ended: now,
        })
    }
}
