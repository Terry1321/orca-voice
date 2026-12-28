//! Mandarin and Cantonese with one model in memory (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §九).
//! A sentence is read as Mandarin first. Only when that means nothing on the open card, or when it is
//! about to send something, the same sound is read once more as Cantonese.

/// A command is short. Longer sentences are not worth the time of a second reading.
pub const MAX_SECOND_SAMPLES: usize = 16000 * 34 / 10;

/// What one sentence is read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Spoken {
    #[default]
    Mandarin,
    Cantonese,
}

impl Spoken {
    /// SenseVoice's own name for it.
    pub fn code(self) -> &'static str {
        match self {
            Self::Mandarin => "zh",
            Self::Cantonese => "yue",
        }
    }
}

/// The setting `asr_language_mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanguageMode {
    Mandarin,
    Both,
}

impl LanguageMode {
    pub fn parse(s: &str) -> Self {
        if s.trim() == "zh" { Self::Mandarin } else { Self::Both }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mandarin => "zh",
            Self::Both => "zh_yue",
        }
    }
}

/// Japanese or Korean letters: the model guessed the wrong language, so nothing was understood.
pub fn is_foreign(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{3041}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}'))
}
