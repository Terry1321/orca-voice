//! Order of planning: fixed phrases, then the user's own recordings, then (optional) a cloud model.
//! A sentence refused by the first is never offered to the others.
use super::policy::{Gate, PolicyGate, Source};
use super::tool::{ActionPlan, ArgKind, ArgSpec, RiskTier, ToolCall};
use super::{normalize, strip_particle, Registry, Route, Said, Verdict};
use crate::plugins::{cantonese, Choice, DesktopStep, ScreenContext};
use std::time::{Duration, Instant};

/// After a lone 「别」 on a card that can send, a sentence that starts within this time does nothing.
const NEGATION_HOLD: Duration = Duration::from_millis(1500);
/// The same on a card where everything can be undone.
const BROWSING_HOLD: Duration = Duration::from_millis(800);
/// Refusals that are complete on their own. Anything longer, or merely with one of these characters in it
/// (「识别」, 「到底不」), is not one.
const LONE_NEGATIONS: &[&str] = &[
    "别", "不", "没", "甭", "勿", "莫", "不要", "不行", "不用", "不对", "不是", "不可以", "不能", "不许", "不准", "别别", "不不", "不不不",
    "别动", "先别", "先不", "先不要", "先别动", "别这样", "别点", "别滚", "别翻", "别切", "别打开", "别关", "别发", "不要动", "不要点",
    "不要滚", "不要翻", "不要切", "不要发", "不要打开", "不要了", "算了", "停", "停下", "停一下", "暂停", "等等", "等一下", "慢着",
];
/// Said on a card that can send, these take the message back until the user asks for it twice.
const TAKE_BACK: &[&str] = &[
    "不", "别", "没", "甭", "勿", "莫", "免", "停", "等", "慢", "先", "无需", "无须", "拒绝", "禁止", "算了", "撤回", "取消",
    "稍后", "待会", "晚点", "以后", "明天", "回头", "忘了",
];
/// Said on their own before 「确认发送」 they are no reason to doubt it. Nothing of one syllable: 「停」 with a knock
/// on it is read as 「行」.
const AGREE: &[&str] = &["好的", "好了", "可以"];
const SAY_AGAIN: &str = "刚才的话不像是要发，没有发送。要发请再说一次「确认发送」，或点按钮";
const SOUND_BEFORE: &str = "前面有听不清的声音，没有发送。安静时再说一次「确认发送」，或点按钮";
const JOINERS: &[&str] = &["然后再", "然后", "接着", "之后", "再"];
/// Where a second step may begin without a joining word.
const SECOND_STARTS: &[&str] = &["打开第", "第", "点"];
/// Only a sentence that asks for something may leave the computer.
const CUES: &[&str] = &[
    "打开", "切", "滚", "翻", "搜", "点", "标", "发", "回复", "找", "选", "输入", "收藏", "网", "关", "换", "看",
];

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Run { plan: ActionPlan, source: Source },
    Reply(&'static str),
    Hint(String),
    /// Understood and deliberately without effect.
    Refused(String),
    /// Nobody understood it. `worth_asking`: it sounds like a request a cloud model could plan.
    Unknown { worth_asking: bool },
}

pub struct HostCore {
    pub registry: Registry,
    hold: Option<Hold>,
    /// Characters of the refusal that stopped the last sentence; 0 when none did.
    pub negated_by: usize,
    /// The user took the message on this card back, or said something nobody understood just before.
    taken_back: bool,
    doubt_until: Option<Instant>,
    /// The doubt is only a sound nobody could read, and no words.
    sound_only: bool,
}

/// When a sentence was said, and whether it was loud enough to be somebody speaking to this computer.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub started: Instant,
    pub ended: Instant,
    /// Breath and noise turn into words too. Such words never stop what is said next.
    pub faint: bool,
}

/// Left behind by a lone 「别」.
struct Hold {
    until: Instant,
    chars: usize,
}

/// Where an allowed plan goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Layout {
    /// A flow the session has, as its command.
    Session(String),
    /// `opens`: the card that belongs to the last step.
    Desktop { steps: Vec<DesktopStep>, opens: Option<&'static str> },
    Choose { prompt: String, options: Vec<Choice> },
    Hint(String),
}

/// 「别」 / 「不要」 on its own: what follows after a short pause is probably still negated.
pub fn is_lone_negation(text: &str) -> bool {
    let norm = normalize(text);
    LONE_NEGATIONS.contains(&strip_particle(&norm)) || cantonese::LONE_REFUSALS.contains(&strip_particle(&norm))
}

/// The recogniser puts a question mark behind plain commands. Returns the sentence without it, unless its
/// words ask something themselves.
fn without_added_mark(text: &str) -> Option<&str> {
    const ASKING: &[char] = &['吗', '么', '嘛', '呢', '啥', '谁', '哪', '几', '咩', '乜', '怎', '多', '何', '否', '是', '能', '可'];
    let plain = text.trim_end().strip_suffix(['?', '？'])?;
    let short = (1..=8).contains(&normalize(plain).chars().count());
    (short && !plain.contains(['?', '？']) && !plain.contains(ASKING)).then_some(plain)
}

fn takes_back(norm: &str) -> bool {
    TAKE_BACK.iter().any(|w| norm.contains(w)) || cantonese::refuses(norm)
}

impl HostCore {
    pub fn new(registry: Registry) -> Self {
        Self { registry, hold: None, negated_by: 0, taken_back: false, doubt_until: None, sound_only: false }
    }

    /// Another message is on the card now; what was said about the last one no longer counts.
    pub fn new_card(&mut self) {
        self.taken_back = false;
        self.doubt_until = None;
    }

    /// A sound too short to be read came right before the sentence that is decided next.
    pub fn after_sound(&mut self, started: Instant) {
        // Words said just before weigh more than a sound.
        self.sound_only = self.doubt_until.is_none_or(|t| started > t);
        self.doubt_until = Some(started);
    }

    /// Words nobody understood may have been a refusal.
    fn doubt_words(&mut self, ended: Instant) {
        self.sound_only = false;
        self.doubt_until = Some(ended + NEGATION_HOLD);
    }

    /// A sentence that is not acted on: it was read too late (`text`), or nothing could be read (`None`).
    /// It may have been the user taking the message back. True when a confirmation is doubted from now on.
    pub fn passed_over(&mut self, text: Option<&str>, ended: Instant, ctx: &ScreenContext) -> bool {
        if !self.can_send(ctx.state) {
            return false;
        }
        let text = text.unwrap_or("");
        let norm = normalize(text);
        if AGREE.contains(&norm.as_str()) {
            return false;
        }
        match self.understand(text, ctx) {
            Verdict::Do(plan) if self.risk(&plan) == RiskTier::L2ExternalSend => return false,
            Verdict::NotMine | Verdict::Unclear => self.doubt_words(ended),
            // 「重说」, 「关闭」: something else was wanted than sending.
            _ => self.taken_back = true,
        }
        self.taken_back |= takes_back(&norm);
        true
    }

    /// One clear sentence.
    #[cfg(test)]
    pub fn decide(
        &mut self,
        text: &str,
        started: Instant,
        ended: Instant,
        ctx: &ScreenContext,
        template: impl FnOnce() -> Option<String>,
    ) -> Decision {
        self.decide_at(text, Moment { started, ended, faint: false }, ctx, template)
    }

    /// One complete sentence. `template` names the phrase of the user's own recording that sounds like
    /// it; it is only asked when the words said nothing.
    pub fn decide_at(
        &mut self,
        text: &str,
        moment: Moment,
        ctx: &ScreenContext,
        template: impl FnOnce() -> Option<String>,
    ) -> Decision {
        let Moment { started, ended, faint } = moment;
        let verdict = self.understand(text, ctx);
        let lost = matches!(verdict, Verdict::NotMine | Verdict::Unclear);
        let held = self.hold.as_ref().filter(|h| started <= h.until).map(|h| h.chars);
        // Noise between 「别」 and the next sentence does not use the refusal up.
        if !(lost && faint) {
            self.hold = None;
        }
        self.negated_by = 0;
        if lost && !faint && is_lone_negation(text) {
            let hold = if self.can_send(ctx.state) { NEGATION_HOLD } else { BROWSING_HOLD };
            self.hold = Some(Hold { until: ended + hold, chars: normalize(text).chars().count() });
        }
        if matches!(&verdict, Verdict::Do(plan) if self.risk(plan) == RiskTier::L2ExternalSend) {
            let doubted = self.doubt_until.take().is_some_and(|t| started <= t);
            let taken_back = std::mem::take(&mut self.taken_back);
            if taken_back || doubted || held.is_some() {
                let only_a_sound = self.sound_only && !taken_back && held.is_none();
                let why = if only_a_sound { SOUND_BEFORE } else { SAY_AGAIN };
                return Decision::Hint(why.to_string());
            }
        } else if self.can_send(ctx.state) {
            let norm = normalize(text);
            self.taken_back |= takes_back(&norm);
            if lost && !AGREE.contains(&norm.as_str()) {
                self.doubt_words(ended);
            }
        }
        if let Some(chars) = held.filter(|_| !matches!(verdict, Verdict::Reply(_))) {
            self.negated_by = chars;
            return Decision::Refused("after_negation".to_string());
        }
        match verdict {
            Verdict::NotMine => {}
            Verdict::Unclear => return Decision::Unknown { worth_asking: !faint && worth_asking(text, ctx) },
            other => return self.gate(other, Source::Rules, ctx),
        }
        if !ctx.is_vetoed(text) {
            if let Some(phrase) = template() {
                return self.gate(self.understand(&phrase, ctx), Source::Template, ctx);
            }
        }
        Decision::Unknown { worth_asking: !faint && worth_asking(text, ctx) }
    }

    /// Any other source of a plan: a button or a cloud answer.
    pub fn propose(&self, plan: ActionPlan, source: Source, ctx: &ScreenContext) -> Decision {
        self.gate(Verdict::Do(plan), source, ctx)
    }

    /// Splits an allowed plan into what the session does and what the desktop executor does.
    pub fn lay_out(&self, plan: &ActionPlan, ctx: &ScreenContext) -> Layout {
        let alone = plan.steps.len() == 1;
        let (mut steps, mut opens) = (Vec::new(), None);
        for call in &plan.steps {
            let here = opens.map_or(*ctx, |state| ctx.in_state(state));
            match self.registry.route(call, &here, alone) {
                Route::Desktop(step) => steps.push(step),
                Route::Session(command) if alone => return Layout::Session(command),
                Route::Session(_) => return Layout::Hint("请分成两句说".to_string()),
                Route::Hint(hint) => return Layout::Hint(hint),
                Route::Choose { prompt, options } => return Layout::Choose { prompt, options },
            }
            opens = self.registry.owner(&call.tool).and_then(|p| p.state_after(call)).or(opens);
        }
        Layout::Desktop { steps, opens }
    }

    fn gate(&self, verdict: Verdict, source: Source, ctx: &ScreenContext) -> Decision {
        match verdict {
            Verdict::Do(plan) => match PolicyGate::check(&self.registry, plan, source, ctx.state) {
                Gate::Run(plan) | Gate::Confirm(plan) => Decision::Run { plan, source },
                Gate::Refuse(why) => Decision::Refused(why),
            },
            Verdict::Reply(r) => Decision::Reply(r),
            Verdict::Hint(h) => Decision::Hint(h),
            Verdict::Refused => Decision::Refused("refused_by_grammar".to_string()),
            Verdict::Unclear | Verdict::NotMine => Decision::Unknown { worth_asking: false },
        }
    }

    pub fn understand(&self, text: &str, ctx: &ScreenContext) -> Verdict {
        let verdict = self.understand_or_repair(text, ctx);
        if !matches!(verdict, Verdict::NotMine | Verdict::Unclear | Verdict::Refused) || self.can_send(ctx.state) {
            return verdict;
        }
        match without_added_mark(text).map(|plain| self.understand_or_repair(plain, ctx)) {
            Some(Verdict::Do(plan)) if self.is_plain_navigation(&plan) => Verdict::Do(plan),
            Some(Verdict::Reply(r)) => Verdict::Reply(r),
            _ => verdict,
        }
    }

    /// One reversible step that names nothing: no search, no person, no program, no numbered button.
    fn is_plain_navigation(&self, plan: &ActionPlan) -> bool {
        let [step] = plan.steps.as_slice() else {
            return false;
        };
        self.registry.spec(&step.tool).is_some_and(|t| {
            let fixed = |a: &ArgSpec| !matches!(a.kind, ArgKind::Line { .. } | ArgKind::Message { .. });
            t.risk == RiskTier::L0Reversible && !t.by_user_only && t.args.iter().all(fixed)
        })
    }

    fn understand_or_repair(&self, text: &str, ctx: &ScreenContext) -> Verdict {
        let verdict = self.understand_exactly(text, ctx);
        if !matches!(verdict, Verdict::NotMine | Verdict::Unclear) {
            return verdict;
        }
        let Some(repaired) = crate::plugins::mishearings::repair(&normalize(text), ctx.state) else {
            return verdict;
        };
        // A guess about what was meant must never send anything.
        match self.understand_exactly(&repaired, ctx) {
            Verdict::Do(plan) if self.risk(&plan) == RiskTier::L2ExternalSend => verdict,
            better @ (Verdict::Do(_) | Verdict::Reply(_)) => better,
            _ => verdict,
        }
    }

    /// True for a decision that sends a message out of this computer.
    pub fn sends(&self, decision: &Decision) -> bool {
        matches!(decision, Decision::Run { plan, .. } if self.risk(plan) == RiskTier::L2ExternalSend)
    }

    /// A sentence on this card can send something out of the computer.
    pub fn can_send(&self, state: &str) -> bool {
        self.registry.specs().any(|t| t.risk == RiskTier::L2ExternalSend && t.states.contains(&state))
    }

    pub(super) fn risk(&self, plan: &ActionPlan) -> RiskTier {
        let risks = plan.steps.iter().map(|s| self.registry.spec(&s.tool).map_or(RiskTier::L2ExternalSend, |t| t.risk));
        risks.max().unwrap_or(RiskTier::L0Reversible)
    }

    fn understand_exactly(&self, text: &str, ctx: &ScreenContext) -> Verdict {
        let mandarin = cantonese::to_mandarin(&normalize(text));
        let text = mandarin.as_deref().unwrap_or(text);
        if let Some(plan) = self.two_steps(text, ctx) {
            return Verdict::Do(plan);
        }
        self.ask_plugins(&Said::new(text), ctx, false)
    }

    fn ask_plugins(&self, said: &Said, ctx: &ScreenContext, step: bool) -> Verdict {
        if said.norm.is_empty() {
            return Verdict::NotMine;
        }
        let named = ctx.names_a_bot(&said.body);
        let mut unclear = false;
        for plugin in self.registry.plugins() {
            let loose = plugin.matches_loosely();
            if (named && !loose) || (loose && unclear) {
                continue;
            }
            match plugin.understand(said, ctx, step) {
                Verdict::NotMine => {}
                Verdict::Unclear => unclear = true,
                Verdict::Do(plan) if !step && !self.fits_here(&plan, ctx) => {}
                other => return other,
            }
        }
        if unclear { Verdict::Unclear } else { Verdict::NotMine }
    }

    fn fits_here(&self, plan: &ActionPlan, ctx: &ScreenContext) -> bool {
        plan.steps.first().and_then(|s| self.registry.spec(&s.tool)).is_some_and(|t| t.states.contains(&ctx.state))
    }

    fn single_step(&self, text: &str, ctx: &ScreenContext) -> Option<ToolCall> {
        match self.ask_plugins(&Said::new(text), ctx, true) {
            Verdict::Do(plan) if plan.steps.len() == 1 && self.risk(&plan) == RiskTier::L0Reversible => {
                plan.steps.into_iter().next()
            }
            _ => None,
        }
    }

    /// 「列表往下滚然后打开第二个」. Both halves must be complete commands on their own.
    fn two_steps(&self, text: &str, ctx: &ScreenContext) -> Option<ActionPlan> {
        if !ctx.allows_desktop() || ctx.is_vetoed(text) {
            return None;
        }
        let join = |left: &str, right: &str| {
            let first = self.single_step(left, ctx)?;
            let spec = self.registry.spec(&first.tool)?;
            if !spec.may_lead || !spec.states.contains(&ctx.state) {
                return None;
            }
            let next = self.registry.owner(&first.tool)?.state_after(&first).unwrap_or(ctx.state);
            let second = self.single_step(right, &ctx.in_state(next))?;
            self.registry.spec(&second.tool).filter(|t| t.may_follow)?;
            Some(ActionPlan { steps: vec![first, second] })
        };
        let joined = JOINERS.iter().find_map(|j| text.split_once(j).and_then(|(l, r)| join(l, r)));
        joined.or_else(|| {
            let at = SECOND_STARTS.iter().find_map(|s| text.find(s).filter(|at| *at > 0))?;
            join(&text[..at], &text[at..])
        })
    }
}

/// The optional cloud planner only sees short requests made on a card where tools exist.
pub fn worth_asking(text: &str, ctx: &ScreenContext) -> bool {
    let norm = normalize(text);
    ctx.allows_desktop()
        && (4..=40).contains(&norm.chars().count())
        && CUES.iter().any(|c| norm.contains(c))
        && !ctx.is_vetoed(text)
}

impl Decision {
    /// For the log: never the words themselves.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Run { source, .. } => source.as_str(),
            Self::Reply(_) => "reply",
            Self::Hint(_) => "hint",
            Self::Refused(_) => "refused",
            Self::Unknown { .. } => "unknown",
        }
    }

    pub fn tools(&self) -> Vec<&str> {
        match self {
            Self::Run { plan, .. } => plan.steps.iter().map(|s| s.tool.as_str()).collect(),
            _ => Vec::new(),
        }
    }
}
