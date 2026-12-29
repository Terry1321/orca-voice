//! Is there a voice in the sound that the recognised words do not account for?
//!
//! With somebody else talking, 「不确认发送」 can be read as 「确认发送」 in Mandarin and in Cantonese alike: the
//! first syllable drowns in the other voice, and the recogniser leaves out what it cannot make out. Reading
//! again cannot find it, because both readings come from the same network. The sound itself still can: the
//! recogniser says when each character began, and something as loud as the sentence is sounding outside of them.
//!
//! So before a sentence may send, everything voiced in it has to be explained by its characters:
//! * in front of the first one, where 「不」, 「别」, 「没」 would be,
//! * between two of them, further apart than spoken syllables are (「确认不发送」),
//! * behind the last one (「确认发送吗」, 「确认发送不要」).
//!
//! In front and behind, a voice counts when it is nearly as loud as the sentence. The user speaking alone has
//! silence there.
//!
//! Crying, a slammed door or a hiss cover a 「停」 just as well and are no voice (`noisy`). So any sound around
//! the sentence that is not far below it stops the message too, and so does a hiss inside it.
//!
//! All this makes the sentence unusable for sending; that costs a repetition or a click, never a wrong message.
use super::Token;
use crate::enrollment::fft_512;
use crate::sherpa_ffi::{SherpaLib, SileroVad};
use std::sync::Arc;

/// Louder than this, compared with the sentence itself, is not background.
pub const LOUD_DB: f32 = -5.0;
/// A room this far below the sentence is quiet.
const QUIET_DB: f32 = 20.0;
/// A character is written down up to this long before or after it begins.
const EDGE_MS: i32 = 60;
const BEFORE_MS: i32 = 600;
/// A syllable was left out where one step is this much longer than any other step of the sentence. Slow
/// speakers reach 1.6 times, a missing syllable makes it 2.
const MISSING_STEP: f32 = 1.8;
const SHORTEST_MISSING_STEP_MS: i32 = 330;
/// Longest syllable, in the middle and at the end of a sentence.
const SYLLABLE_MS: i32 = 260;
const LAST_SYLLABLE_MS: i32 = 420;
/// Nobody holds the last one longer than this. Slow speakers reach 450.
const HELD_SYLLABLE_MS: i32 = 480;
/// Someone who speaks fast ends fast: the last syllable is at most this many usual steps long.
const LAST_SYLLABLE_STEPS: f32 = 1.7;
const SHORTEST_LAST_MS: i32 = 300;
/// Without times: four characters are never spoken this slowly.
const SLOWEST_MS_PER_CHAR: usize = 330;
/// Louder than this around the words, voice or not, can have covered another one.
const NOISE_DB: f32 = -15.0;
/// A hiss is a sound at least this loud, spread this evenly over all pitches, for this long. The longest
/// 「s」 or 「f」 of a sentence that sends lasts 60 ms.
const HISS_DB: f32 = -8.0;
const HISS_EVENNESS: f32 = 0.35;
const HISS_MS: usize = 150;
/// A bang or a shriek on 「不」 or 「吗」 makes the syllable next to it this much louder than the others. Clean
/// sentences reach 9.3 at the start and 3.6 at the end, where a voice sinks.
const FIRST_LOUDER_DB: f32 = 10.5;
const LAST_LOUDER_DB: f32 = 4.5;
/// The last syllable has sounded this long after it began; the pause inside a slow 「送」 is over by 100 ms.
const LAST_SOUNDED_MS: i32 = 140;
/// It is over when the sound has sunk this far. What then comes up again is not part of it.
const SUNK_DB: f32 = 10.0;
/// A last syllable sinks: this long after its beginning it is no longer this much louder than the whole sentence.
const LAST_SINKS_MS: i32 = 240;
const STILL_LOUD_DB: f32 = 1.0;
const FRAME: usize = 512;
const VOICE_THRESHOLD: f32 = 0.3;

pub struct AloneCheck {
    vad: SileroVad,
}

/// What else sounds in a sentence that would send. Only `Nothing` may send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Around {
    Nothing,
    Voice,
    Noise,
    /// One syllable stands in front of the words. A covered 「停」 is read as 「请」, a covered 「不要」 as 「好」.
    Opener,
}

/// What was found, for the log and the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    Before,
    Between,
    After,
    /// No times were given and the voice lasts too long for these characters.
    TooLong,
}

/// The same sound 8% slower.
pub fn slower(pcm: &[f32]) -> Vec<f32> {
    const STEP: f64 = 0.92;
    let len = (pcm.len().saturating_sub(1) as f64 / STEP) as usize;
    (0..len)
        .map(|i| {
            let at = i as f64 * STEP;
            let (k, part) = (at as usize, at.fract() as f32);
            pcm[k] * (1.0 - part) + pcm[k + 1] * part
        })
        .collect()
}

fn level_db(pcm: &[f32]) -> f32 {
    let power = pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32;
    10.0 * (power + 1e-12).log10()
}

fn between(pcm: &[f32], from_ms: i32, to_ms: i32) -> &[f32] {
    let at = |ms: i32| (ms.max(0) as usize * 16).min(pcm.len());
    let (from, to) = (at(from_ms), at(to_ms));
    if from < to { &pcm[from..to] } else { &[] }
}

/// The loudest 30 ms.
fn loudest_db(pcm: &[f32]) -> f32 {
    pcm.windows(480).step_by(160).map(level_db).fold(-120.0, f32::max)
}

impl AloneCheck {
    pub fn new(lib: Arc<SherpaLib>, vad_model: &str) -> Result<Self, String> {
        Ok(Self { vad: SileroVad::new(lib, vad_model, VOICE_THRESHOLD, 0.1, 0.05, 20.0)? })
    }

    /// Milliseconds in which a voice is heard.
    fn voiced_ms(&mut self, pcm: &[f32]) -> usize {
        self.vad.reset();
        let peak = pcm.iter().fold(1e-6f32, |m, s| m.max(s.abs()));
        let gain = (0.5 / peak).min(30.0);
        let mut loud: Vec<f32> = pcm.iter().map(|s| s * gain).collect();
        // The detector answers a little late.
        loud.resize(loud.len() + 3 * FRAME, 0.0);
        let mut frames = 0;
        for frame in loud.as_chunks::<FRAME>().0 {
            self.vad.accept_waveform(frame);
            frames += usize::from(self.vad.is_speech_detected());
            self.vad.drain_segments();
        }
        frames * FRAME / 16
    }

    /// `None`: the characters explain every voice in `pcm`.
    pub fn extra(&mut self, pcm: &[f32], tokens: &[Token], text: &str) -> Option<Extra> {
        unexplained(pcm, tokens, text, |part| self.voiced_ms(part))
    }
}

fn starts(tokens: &[Token]) -> Vec<i32> {
    tokens.iter().filter(|t| t.text.chars().any(char::is_alphanumeric)).map(|t| t.at_ms).collect()
}

fn last_syllable_ms(mut steps: Vec<i32>) -> i32 {
    steps.sort_unstable();
    let pace = steps.get(steps.len() / 2).map_or(LAST_SYLLABLE_MS as f32, |s| *s as f32 * LAST_SYLLABLE_STEPS);
    (pace as i32).clamp(SHORTEST_LAST_MS, LAST_SYLLABLE_MS)
}

/// Nothing at all sounds around the words: nothing can have drowned a syllable.
pub fn is_quiet_around(pcm: &[f32], tokens: &[Token]) -> bool {
    let spoken = starts(tokens);
    let (Some(&first), Some(&last)) = (spoken.first(), spoken.last()) else {
        return false;
    };
    let done = last + last_syllable_ms(spoken.windows(2).map(|w| w[1] - w[0]).collect());
    let around = loudest_db(between(pcm, 0, first - EDGE_MS)).max(loudest_db(between(pcm, done, (pcm.len() / 16) as i32)));
    around < level_db(between(pcm, first, last + 200)) - QUIET_DB
}

/// How long the longest hiss in `pcm` is, in milliseconds.
fn hiss_ms(pcm: &[f32]) -> usize {
    const HOP: usize = 160;
    const BAND: usize = 16;
    let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let sounding: Vec<f32> = pcm.iter().copied().filter(|s| s.abs() > 0.05 * peak).collect();
    let floor = level_db(&sounding) + HISS_DB;
    let (mut longest, mut now) = (0, 0);
    for frame in pcm.windows(FRAME).step_by(HOP) {
        let even = level_db(frame) > floor && {
            let (mut re, mut im) = ([0.0f32; FRAME], [0.0f32; FRAME]);
            for (i, s) in frame.iter().enumerate() {
                re[i] = s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos());
            }
            fft_512(&mut re, &mut im);
            // 125 Hz to 7.6 kHz.
            let bands: Vec<f32> = (4..244)
                .step_by(BAND)
                .map(|from| (from..from + BAND).map(|k| re[k] * re[k] + im[k] * im[k]).sum::<f32>() + 1e-12)
                .collect();
            let n = bands.len() as f32;
            (bands.iter().map(|b| b.ln()).sum::<f32>() / n).exp() > HISS_EVENNESS * bands.iter().sum::<f32>() / n
        };
        now = if even { now + HOP / 16 } else { 0 };
        longest = longest.max(now);
    }
    longest
}

/// What may have covered a word without being a voice, for the log and the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noise {
    /// In front of the sentence or behind it.
    Around,
    /// After the last syllable had died away, or on top of its end.
    Tail,
    /// On the first or on the last syllable.
    OnSyllable,
    Hiss,
}

pub fn noisy(pcm: &[f32], tokens: &[Token]) -> Option<Noise> {
    let spoken = starts(tokens);
    if let (Some(&first), Some(&last)) = (spoken.first(), spoken.last()) {
        let floor = level_db(between(pcm, first, last + 200)) + NOISE_DB;
        let behind = between(pcm, last + HELD_SYLLABLE_MS, (pcm.len() / 16) as i32);
        if loudest_db(between(pcm, 0, first - EDGE_MS)).max(loudest_db(behind)) > floor {
            return Some(Noise::Around);
        }
        if tail_is_covered(pcm, last, floor) {
            return Some(Noise::Tail);
        }
    }
    if stands_out(pcm, &spoken) {
        return Some(Noise::OnSyllable);
    }
    (hiss_ms(pcm) >= HISS_MS).then_some(Noise::Hiss)
}

/// Something loud sounds where a 「停」 or a 「吗」 behind the last syllable would be, voice or not.
fn tail_is_covered(pcm: &[f32], last: i32, floor: f32) -> bool {
    let levels: Vec<f32> = between(pcm, last, (pcm.len() / 16) as i32).windows(480).step_by(160).map(level_db).collect();
    let (sounded, sinks) = ((LAST_SOUNDED_MS / 10) as usize, (LAST_SINKS_MS / 10) as usize);
    let mut peak = levels.iter().take(sounded).copied().fold(-120.0, f32::max);
    let mut lowest = peak;
    for &level in levels.iter().skip(sounded) {
        if lowest < peak - SUNK_DB && level > lowest + SUNK_DB && level > floor {
            return true;
        }
        if level > peak {
            (peak, lowest) = (level, level);
        }
        lowest = lowest.min(level);
    }
    levels.iter().skip(sinks).any(|level| *level > floor - NOISE_DB + STILL_LOUD_DB)
}

/// The first or the last syllable is far louder than the rest: something else sounds with it.
fn stands_out(pcm: &[f32], spoken: &[i32]) -> bool {
    let Some(&last) = spoken.last().filter(|_| spoken.len() > 2) else {
        return false;
    };
    let mut each: Vec<f32> = spoken.windows(2).map(|w| loudest_db(between(pcm, w[0], w[1]))).collect();
    each.push(loudest_db(between(pcm, last, last + LAST_SYLLABLE_MS)));
    let middle = |some: &[f32]| {
        let mut some = some.to_vec();
        some.sort_by(f32::total_cmp);
        (some[(some.len() - 1) / 2] + some[some.len() / 2]) / 2.0
    };
    let end = each.len() - 1;
    each[0] > middle(&each[1..]) + FIRST_LOUDER_DB || each[end] > middle(&each[..end]) + LAST_LOUDER_DB
}

/// `voiced_ms`: for how long a voice is heard in a stretch of sound.
pub fn unexplained(pcm: &[f32], tokens: &[Token], text: &str, mut voiced_ms: impl FnMut(&[f32]) -> usize) -> Option<Extra> {
    let spoken = starts(tokens);
    let (Some(&first), Some(&last)) = (spoken.first(), spoken.last()) else {
        let chars = text.chars().filter(|c| c.is_alphanumeric()).count();
        return (voiced_ms(pcm) > chars * SLOWEST_MS_PER_CHAR).then_some(Extra::TooLong);
    };
    let floor = level_db(between(pcm, first, last + 200)) + LOUD_DB;
    let loud = |from: i32, to: i32| loudest_db(between(pcm, from, to)) > floor;
    // A pause between two characters is quiet. Next to both of them a voice detector would always fire,
    // so there loudness alone decides.
    let steps: Vec<i32> = spoken.windows(2).map(|w| w[1] - w[0]).collect();
    let missing = |i: usize| {
        let other = steps.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, s)| *s).max().unwrap_or(0);
        steps[i] > SHORTEST_MISSING_STEP_MS && steps[i] as f32 > MISSING_STEP * other as f32
    };
    if (0..steps.len()).any(|i| missing(i) && loud(spoken[i] + SYLLABLE_MS, spoken[i + 1] - EDGE_MS)) {
        return Some(Extra::Between);
    }
    let end = (pcm.len() / 16) as i32;
    if loud(first - BEFORE_MS, first - EDGE_MS) && voiced_ms(between(pcm, first - BEFORE_MS, first - EDGE_MS)) > 0 {
        return Some(Extra::Before);
    }
    let done = last + last_syllable_ms(steps);
    let after = between(pcm, done - EDGE_MS, end);
    if loud(done, end) && voiced_ms(after) > 0 {
        return Some(Extra::After);
    }
    None
}
