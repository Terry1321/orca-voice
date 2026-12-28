//! One sound, read twice: as Mandarin, and as Cantonese when that can change what happens.
//! (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §九)
use super::planner::{is_lone_negation, HostCore};
use super::tool::RiskTier;
use super::{normalize, Verdict};
use crate::plugins::{cantonese, confirms_sending, has_negation_or_edit_intent, ScreenContext};

/// 「确认发送」, and nothing in front of it.
const SEND_CHARS: usize = 4;

/// Why the sound is read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doubt {
    /// As Mandarin it means nothing on this card.
    Meaningless,
    /// It would send. 「唔好确认发送」 may have been written as 「好确认发送」.
    Sends,
}

/// What is decided on after both readings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    Words(String),
    /// The readings do not agree that something should be sent.
    DoNotSend,
}

impl HostCore {
    fn would_send(&self, verdict: &Verdict) -> bool {
        matches!(verdict, Verdict::Do(plan) if self.risk(plan) == RiskTier::L2ExternalSend)
    }

    /// The sentence names somebody or carries words of its own: a contact, a message, a search.
    pub fn holds_free_text(&self, text: &str, ctx: &ScreenContext) -> bool {
        const FREE: &[&str] = &["name", "draft", "query", "site"];
        match self.understand(text, ctx) {
            Verdict::Do(plan) => plan.steps.iter().any(|s| s.args.keys().any(|k| FREE.contains(&k.as_str()))),
            _ => false,
        }
    }

    /// `both`: the user speaks Cantonese too. A sentence that sends is always read twice.
    pub fn doubt(&self, first: &str, ctx: &ScreenContext, both: bool) -> Option<Doubt> {
        let verdict = self.understand(first, ctx);
        if self.would_send(&verdict) {
            return Some(Doubt::Sends);
        }
        let lost = matches!(verdict, Verdict::NotMine | Verdict::Unclear) && !is_lone_negation(first);
        (both && lost).then_some(Doubt::Meaningless)
    }

    /// `second` is the Cantonese reading, or an error of the recogniser.
    pub fn settle(&self, doubt: Doubt, first: &str, second: Result<&str, &str>, ctx: &ScreenContext) -> Settled {
        let (norm, kept) = (normalize(first), Settled::Words(first.to_string()));
        let refuses = |t: &str| {
            let n = normalize(t);
            is_lone_negation(t) || cantonese::refuses(&n) || has_negation_or_edit_intent(t)
        };
        let Ok(second) = second else {
            return if doubt == Doubt::Sends { Settled::DoNotSend } else { kept };
        };
        if doubt == Doubt::Sends {
            // The bare four characters leave no room for a refusal that was not heard. Anything in front of
            // them must be agreed upon, because 「唔」 sounds like 「嗯」 and 「唔好」 loses its first half.
            let bare = norm.chars().count() == SEND_CHARS;
            let same_length = normalize(second).chars().count() <= SEND_CHARS;
            // 「好嘅」 is how the Cantonese reading writes 「好的」.
            let agreed = confirms_sending(&second.replace('嘅', "的")) || (bare && same_length);
            return if agreed && !refuses(second) { kept } else { Settled::DoNotSend };
        }
        let verdict = self.understand(second, ctx);
        if self.would_send(&verdict) {
            // Read as Mandarin it was something else: only the bare sentence, with nothing heard around it.
            let short = |t: &str| normalize(t).chars().count() <= SEND_CHARS;
            return if short(second) && short(first) && !refuses(first) { Settled::Words(second.to_string()) } else { kept };
        }
        let better = !matches!(verdict, Verdict::NotMine | Verdict::Unclear) || refuses(second);
        if better { Settled::Words(second.to_string()) } else { kept }
    }
}
