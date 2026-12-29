//! One sound, read twice: as Mandarin, and as Cantonese when that can change what happens.
//! (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §九)
use crate::asr::{Again, Meaning};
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

impl Doubt {
    /// What the recogniser has to do about it.
    pub fn again(doubt: Option<Self>) -> Again {
        match doubt {
            None => Again::No,
            Some(Self::Meaningless) => Again::Meaningless,
            Some(Self::Sends) => Again::Sends,
        }
    }
}

/// One card, as the recogniser sees it.
pub struct OnCard<'a> {
    pub host: &'a HostCore,
    pub ctx: ScreenContext<'a>,
    pub both: bool,
    /// The setting `denoise_mode`, or "only the owner".
    pub rescue: bool,
}

impl Meaning for OnCard<'_> {
    fn again(&self, first: &str) -> Again {
        // With the rescue on a lost sentence is looked at again whatever languages are spoken.
        Doubt::again(self.host.doubt(first, &self.ctx, self.both || self.rescue))
    }

    fn needs_rescue(&self, first: &str, second: Option<&str>) -> bool {
        // After a refusal nothing may be guessed, whichever reading heard it.
        let lost = |t: &str| {
            matches!(self.host.understand(t, &self.ctx), Verdict::NotMine | Verdict::Unclear) && !refuses(t)
        };
        self.rescue && !self.host.can_send(self.ctx.state) && lost(first) && second.is_none_or(lost)
    }

    fn has_short_opener(&self, text: &str) -> bool {
        normalize(text).chars().count() == SEND_CHARS + 1
    }
}

/// The user says no, in either language.
fn refuses(text: &str) -> bool {
    is_lone_negation(text) || cantonese::refuses(&normalize(text)) || has_negation_or_edit_intent(text)
}

/// The answers to a card that a reading of cleaned sound may give. Noise removal invents words, and nothing
/// invented may close, click, pick, write or send.
const RESCUE_REPLIES: &[&str] = &["往上滚", "往下滚", "往上翻", "往下翻", "滚到顶部", "滚到底部"];

impl HostCore {
    /// What a reading of cleaned sound may lead to, on a card that cannot send: looking somewhere
    /// else (`ToolSpec::only_looks`). Every other tool is refused, new ones included.
    pub fn accepts_rescue(&self, text: &str, ctx: &ScreenContext) -> bool {
        if self.can_send(ctx.state) || refuses(text) || self.holds_free_text(text, ctx) {
            return false;
        }
        match self.understand(text, ctx) {
            Verdict::Do(plan) => {
                self.risk(&plan) == RiskTier::L0Reversible && plan.steps.iter().all(|s| self.registry.spec(&s.tool).is_some_and(|t| t.only_looks))
            }
            Verdict::Reply(reply) => RESCUE_REPLIES.contains(&reply),
            _ => false,
        }
    }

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
