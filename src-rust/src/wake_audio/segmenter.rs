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
/// A quick 「停」 can be too short for the voice detector. This many loud frames, then this many quiet ones,
/// are a sound of their own, and it counts for a sentence that starts within `RECENT_FRAMES`.
const SOUND_FRAMES: u32 = 4;
const GAP_FRAMES: u32 = 3;
const RECENT_FRAMES: u32 = 47;

/// One complete sentence of raw 16 kHz mono sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub pcm: Vec<f32>,
    pub peak_rms: f32,
    pub started: Instant,
    pub ended: Instant,
    /// Right before it came a sound too short to be read. It may have been a 「停」 or a 「别」.
    pub after_sound: bool,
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
    after_sound: bool,
}

/// Loud frames outside of any sentence.
#[derive(Default)]
struct Sounds {
    loud: u32,
    quiet: u32,
    /// Frames since the last complete sound.
    since: Option<u32>,
}

impl Sounds {
    fn follow(&mut self, loud: bool) {
        self.since = self.since.map(|n| n + 1).filter(|n| *n <= RECENT_FRAMES);
        if loud {
            self.loud += 1;
            self.quiet = 0;
            return;
        }
        self.quiet += 1;
        if self.quiet >= GAP_FRAMES {
            if self.loud >= SOUND_FRAMES {
                self.since = Some(0);
            }
            self.loud = 0;
        }
    }
}

/// Preroll, voice, trailing silence.
pub struct Segmenter {
    preroll: VecDeque<Vec<f32>>,
    open: Option<Open>,
    room_rms: f32,
    sounds: Sounds,
}

impl Default for Segmenter {
    fn default() -> Self {
        Self { preroll: VecDeque::with_capacity(PREROLL_FRAMES + 1), open: None, room_rms: 0.00012, sounds: Sounds::default() }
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
        self.sounds = Sounds::default();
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
            self.sounds.follow(rms >= (self.room_rms * 6.0).max(0.0015));
            if voice {
                let after_sound = std::mem::take(&mut self.sounds).since.is_some();
                let mut pcm: Vec<f32> = Vec::with_capacity(16000 * 3);
                self.preroll.drain(..).for_each(|f| pcm.extend(f));
                pcm.extend_from_slice(frame);
                self.open = Some(Open { pcm, peak_rms: rms, started: now, voiced: 1, silent: 0, after_sound });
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
        if done.voiced < MIN_VOICED_FRAMES {
            self.sounds.since = Some(END_SILENCE_FRAMES);
            return None;
        }
        Some(Sentence {
            pcm: done.pcm,
            peak_rms: done.peak_rms,
            started: done.started,
            ended: now,
            after_sound: done.after_sound,
        })
    }
}
