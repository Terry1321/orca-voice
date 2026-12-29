//! Cuts the microphone stream into complete sentences. Knows nothing about commands.
use super::capture::FRAME_SAMPLES;
use std::collections::VecDeque;
use std::time::Instant;

/// 480ms kept from before the voice was noticed: the detector needs a while, and a soft first syllable longer.
pub const PREROLL_FRAMES: usize = 15;
/// 320ms without a voice, after the detector's own hangover, end a sentence.
pub const END_SILENCE_FRAMES: u32 = 10;
const FRAME_MS: u64 = 1000 * FRAME_SAMPLES as u64 / 16000;
/// Nobody speaks a command this long; the rest is dropped.
pub const MAX_SENTENCE_SAMPLES: usize = 16000 * 20;
/// Preroll and trailing silence are always there, so anything shorter holds almost no voice.
const MIN_VOICED_FRAMES: u32 = 2;
/// A quick 「停」 can be too short for the voice detector. This many loud frames, then this many quiet ones,
/// are a sound of their own, and it counts for a sentence that starts within `RECENT_FRAMES`.
const SOUND_FRAMES: u32 = 4;
const GAP_FRAMES: u32 = 3;
const RECENT_FRAMES: u32 = 47;
/// While a new card is deaf: this many frames below a tenth of the loudest one end what was being said
/// before, and it is forgotten.
const TAIL_FRAMES: u32 = 4;
const TAIL_SHARE: f32 = 0.1;
/// Quiet frames inside a word (the closure of a 「第」 or 「确」) do not end it.
const ONSET_GAP_FRAMES: usize = 2;
/// What sounds after a sentence, this loud compared with it and for this many frames, can have covered a 「停」.
const AFTER_SHARE: f32 = 0.15;
const AFTER_FRAMES: u32 = 3;
/// 256ms in front of a sentence, more only if speech began earlier: added silence makes the recogniser worse.
pub const LEAD_FRAMES: usize = 8;

/// One complete sentence of raw 16 kHz mono sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Sentence {
    pub pcm: Vec<f32>,
    pub peak_rms: f32,
    pub started: Instant,
    pub ended: Instant,
    /// Right before it came a sound too short to be read, or its own beginning is missing. It may have been a
    /// 「停」 or a 「别」.
    pub after_sound: bool,
    /// It began while the card was still deaf to sentences.
    pub in_guard: bool,
    /// How long someone was heard, from the first loud frame.
    pub speech_ms: u64,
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
    /// Loud frames before the detector noticed.
    onset: u32,
    silent: u32,
    after_sound: bool,
    in_guard: bool,
}

/// One frame from before the sentence.
struct Kept {
    pcm: Vec<f32>,
    loud: bool,
    in_guard: bool,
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
    preroll: VecDeque<Kept>,
    guard: bool,
    guard_peak: f32,
    guard_quiet: u32,
    open: Option<Open>,
    room_rms: f32,
    sounds: Sounds,
    /// How loud the last sentence was, and the loud frames since it ended.
    last_peak: f32,
    after: u32,
}

impl Default for Segmenter {
    fn default() -> Self {
        Self {
            preroll: VecDeque::with_capacity(PREROLL_FRAMES + 1),
            guard: false,
            guard_peak: 0.0,
            guard_quiet: 0,
            open: None,
            room_rms: 0.00012,
            sounds: Sounds::default(),
            last_peak: 0.0,
            after: 0,
        }
    }
}

impl Segmenter {
    /// Forgets the sound so far; the measured room stays.
    pub fn reset(&mut self) {
        self.preroll.clear();
        self.open = None;
        self.sounds = Sounds::default();
        (self.last_peak, self.after) = (0.0, 0);
        (self.guard, self.guard_peak, self.guard_quiet) = (false, 0.0, 0);
    }

    /// Everything pushed until this is switched off again counts as said too early.
    pub fn set_guard(&mut self, on: bool) {
        self.guard = on;
    }

    fn is_loud(&self, rms: f32) -> bool {
        rms >= (self.room_rms * 6.0).max(0.0015)
    }

    fn keep(&mut self, frame: &[f32], rms: f32) {
        if self.preroll.len() >= PREROLL_FRAMES {
            self.preroll.pop_front();
        }
        self.preroll.push_back(Kept { pcm: frame.to_vec(), loud: self.is_loud(rms), in_guard: self.guard });
    }

    /// The card does not listen yet, but a word begun now has to be complete once it does.
    pub fn hold_back(&mut self, frame: &[f32], rms: f32) {
        self.keep(frame, rms);
        self.guard_peak = self.guard_peak.max(rms);
        self.guard_quiet = if rms < self.guard_peak * TAIL_SHARE { self.guard_quiet + 1 } else { 0 };
        if self.guard_quiet >= TAIL_FRAMES {
            // The end of the sentence before is not the beginning of the next one.
            self.preroll.drain(..self.preroll.len().saturating_sub(TAIL_FRAMES as usize));
            (self.guard_peak, self.guard_quiet) = (rms, 0);
        }
    }

    /// How many frames the voice noticed now was already there, and whether the card was deaf for one of them.
    fn onset(&self) -> (u32, usize, bool) {
        let (mut frames, mut start, mut gap, mut in_guard) = (0, 0, 0, self.guard);
        for (n, kept) in self.preroll.iter().rev().enumerate() {
            if kept.loud {
                (frames, start, gap) = (frames + 1, n + 1, 0);
            } else {
                gap += 1;
                if gap > ONSET_GAP_FRAMES {
                    break;
                }
            }
            // A quiet frame right before a loud one may be the breath of a 「确」.
            in_guard |= kept.in_guard;
        }
        (frames, start, in_guard)
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Something loud, voice or not, has sounded since the last sentence ended.
    pub fn has_sounded_since(&self) -> bool {
        self.after >= AFTER_FRAMES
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
        self.after += u32::from(self.last_peak > 0.0 && rms >= self.last_peak * AFTER_SHARE);
        let Some(open) = &mut self.open else {
            self.sounds.follow(self.is_loud(rms));
            if voice {
                let (onset, start, in_guard) = self.onset();
                // Loud as far back as anything was kept: what came first is lost, a bang on a 「不」 for one.
                let cut_off = start + ONSET_GAP_FRAMES > PREROLL_FRAMES;
                let after_sound = std::mem::take(&mut self.sounds).since.is_some() || cut_off;
                let lead = if start > LEAD_FRAMES { start + ONSET_GAP_FRAMES } else { LEAD_FRAMES };
                self.preroll.drain(..self.preroll.len().saturating_sub(lead));
                let mut pcm: Vec<f32> = Vec::with_capacity(16000 * 3);
                self.preroll.drain(..).for_each(|kept| pcm.extend(kept.pcm));
                pcm.extend_from_slice(frame);
                self.open = Some(Open { pcm, peak_rms: rms, started: now, voiced: 1, onset, silent: 0, after_sound, in_guard });
            } else {
                self.keep(frame, rms);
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
        (self.last_peak, self.after) = (done.peak_rms, 0);
        Some(Sentence {
            pcm: done.pcm,
            peak_rms: done.peak_rms,
            started: done.started,
            ended: now,
            after_sound: done.after_sound,
            in_guard: done.in_guard,
            speech_ms: u64::from(done.onset + done.voiced) * FRAME_MS,
        })
    }
}
