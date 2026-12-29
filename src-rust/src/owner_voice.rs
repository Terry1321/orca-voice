//! The owner's voice: the enrolled sentences on disk, and whether a spoken 「确认发送」 is theirs.
//! The recordings stay below `%LOCALAPPDATA%\OrcaVoice\enrollment\owner`, encrypted for this Windows user.
//! Voice prints are worked out from them in memory and are never stored, logged or sent anywhere.
use crate::audio_front::speaker_ffi::{likeness, mean, Voice};
use crate::audio_front::OwnerCheck;
use crate::dpapi;
use std::path::Path;
use std::time::{Duration, Instant};

const FILE: &str = "voice.dpapi";
const MAGIC: &[u8; 4] = b"OVO1";
const MAX_TAKES: usize = 16;

/// How sure the voice print has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Loose,
    Standard,
    Strict,
}

impl Level {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "loose" => Self::Loose,
            "strict" => Self::Strict,
            _ => Self::Standard,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Loose => "loose",
            Self::Standard => "standard",
            Self::Strict => "strict",
        }
    }

    pub fn threshold(self) -> f32 {
        match self {
            Self::Loose => 0.30,
            Self::Standard => 0.40,
            Self::Strict => 0.50,
        }
    }
}

/// Below this it is somebody else, at every level.
pub const STRANGER: f32 = 0.25;
/// A shorter sentence holds too little of a voice to be sure at once.
pub const SURE_MS: u64 = 800;
/// Two doubtful sentences together have to be this much surer than one good sentence. Measured on 20 real
/// people: with it a stranger gets through one card in 1.5% of the cases, two tries included.
pub const TOGETHER_EXTRA: f32 = 0.05;
/// Two sentences count together only this close to each other.
pub const TOGETHER: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Yes,
    /// Perhaps. Said once more, both sentences are judged together.
    SayAgain,
    No,
}

/// Remembers the first of two doubtful confirmations on one card. There is no third: after a refusal only the
/// button sends this card, or anybody could go on trying until one sentence happens to fit.
#[derive(Default)]
pub struct OwnerGate {
    first: Option<(Voice, Instant)>,
    refused: bool,
}

impl OwnerGate {
    /// Another command or a refusal: the doubtful sentence before it no longer counts.
    pub fn forget(&mut self) {
        self.first = None;
    }

    /// Another card or an edited draft: everything starts afresh.
    pub fn new_card(&mut self) {
        *self = Self::default();
    }

    /// For a valid, spoken confirmation only.
    pub fn judge(&mut self, check: &OwnerCheck, speech_ms: u64, level: Level, now: Instant) -> Owner {
        let (voice, owner) = match check {
            OwnerCheck::Off => return Owner::Yes,
            OwnerCheck::Failed => return Owner::SayAgain,
            OwnerCheck::Heard { voice, owner } => (voice, owner),
        };
        if self.refused {
            return Owner::No;
        }
        let score = likeness(voice, owner);
        let first = self.first.take().filter(|(_, at)| now.saturating_duration_since(*at) <= TOGETHER);
        // Also when the score is not a number.
        if score.is_nan() || score < STRANGER {
            self.refused = true;
            return Owner::No;
        }
        let Some((before, _)) = first else {
            if score >= level.threshold() && speech_ms >= SURE_MS {
                return Owner::Yes;
            }
            self.first = Some((voice.clone(), now));
            return Owner::SayAgain;
        };
        // Both have to be one person's: the middle of two different voices is closer to a third than either.
        let one_person = likeness(&before, voice) >= level.threshold();
        let together = mean(&[before, voice.clone()]).map_or(-1.0, |both| likeness(&both, owner));
        if one_person && together >= level.threshold() + TOGETHER_EXTRA {
            return Owner::Yes;
        }
        self.refused = true;
        Owner::No
    }
}

// --- on disk ---

pub fn save(dir: &Path, takes: &[Vec<f32>]) -> Result<(), String> {
    let mut plain = MAGIC.to_vec();
    plain.extend((takes.len() as u32).to_le_bytes());
    for take in takes {
        plain.extend((take.len() as u32).to_le_bytes());
        plain.extend(take.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    }
    let locked = dpapi::protect_bytes(&plain)?;
    std::fs::create_dir_all(dir).map_err(|e| e.kind().to_string())?;
    // Never half a file: the old enrolment stays until the new one is complete.
    let (path, part) = (dir.join(FILE), dir.join("voice.part"));
    std::fs::write(&part, locked).map_err(|e| e.kind().to_string())?;
    std::fs::rename(&part, &path).map_err(|e| e.kind().to_string())
}

/// Empty when nobody has enrolled or the file cannot be read by this Windows user.
pub fn load(dir: &Path) -> Vec<Vec<f32>> {
    let Ok(locked) = std::fs::read(dir.join(FILE)) else {
        return Vec::new();
    };
    dpapi::unprotect_bytes(&locked).ok().and_then(|plain| parse(&plain)).unwrap_or_default()
}

fn parse(plain: &[u8]) -> Option<Vec<Vec<f32>>> {
    let mut rest = plain.strip_prefix(MAGIC)?;
    let number = |rest: &mut &[u8]| {
        let (head, tail) = rest.split_at_checked(4)?;
        *rest = tail;
        Some(u32::from_le_bytes(head.try_into().ok()?) as usize)
    };
    let count = number(&mut rest).filter(|n| (1..=MAX_TAKES).contains(n))?;
    let mut takes = Vec::with_capacity(count);
    for _ in 0..count {
        let len = number(&mut rest)?;
        let (sound, tail) = rest.split_at_checked(len.checked_mul(2)?)?;
        takes.push(sound.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect());
        rest = tail;
    }
    rest.is_empty().then_some(takes)
}

pub fn clear(dir: &Path) -> Result<(), String> {
    for name in [FILE, "voice.part"] {
        match std::fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.kind().to_string()),
            _ => {}
        }
    }
    Ok(())
}

// --- enrolling ---

/// Read out loud one after the other. One of them is the sentence it is all about.
pub const SENTENCES: [&str; 5] = [
    "小冰小冰，帮我看看今天有什么需要我处理的事情",
    "先往下翻一点，再帮我打开微信和浏览器",
    "今天天气不错，我们等会儿出去走一走吧",
    "这个文档先放在这里，等我忙完了再回来看",
    "确认发送",
];
pub const ONE_MORE: &str = "再随便说一句长一点的话，比如今天做了些什么";
/// Voice needed altogether, and in a long sentence.
pub const ENOUGH_MS: u64 = 12_000;
pub const LONG_MS: u64 = 1_500;
/// A sentence less like the others than this may be somebody else's.
const SAME_VOICE: f32 = 0.40;
/// 「确认发送」 alone is less than a second long, and less like the long ones for that reason only.
const SAME_VOICE_SHORT: f32 = 0.30;

/// Each sentence against the middle of the others: the worst likeness, and the first one that is too unlike.
pub fn consistency(voices: &[Option<Voice>], voiced_ms: &[u64]) -> (f32, Option<usize>) {
    let mut worst = 1.0f32;
    let mut odd = None;
    for (i, voice) in voices.iter().enumerate() {
        let others: Vec<Voice> =
            voices.iter().enumerate().filter(|(j, _)| *j != i).filter_map(|(_, v)| v.clone()).collect();
        let score = match (voice, mean(&others)) {
            (Some(v), Some(m)) => likeness(v, &m),
            _ => -1.0,
        };
        let least = if voiced_ms.get(i).is_some_and(|ms| *ms < LONG_MS) { SAME_VOICE_SHORT } else { SAME_VOICE };
        if score < least && odd.is_none() {
            odd = Some(i);
        }
        worst = worst.min(score);
    }
    (worst, odd)
}
