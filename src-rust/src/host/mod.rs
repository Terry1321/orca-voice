//! Layer 3: from words to a checked plan (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §二).
//! The host knows tools, risks and the order of planning. It names no application.
pub mod hearing;
pub mod llm_planner;
pub mod planner;
pub mod policy;
pub mod tool;

use crate::plugins::ScreenContext;
use tool::{ActionPlan, ToolCall, ToolSpec};

/// One sentence, prepared once for all plugins.
#[derive(Debug, Clone)]
pub struct Said {
    /// As recognised.
    pub raw: String,
    /// Lower case letters, digits and characters only.
    pub norm: String,
    /// `norm` without a polite opening and a closing particle.
    pub body: String,
}

impl Said {
    pub fn new(raw: &str) -> Self {
        let norm = normalize(raw);
        let body = strip_particle(strip_filler(&norm)).to_string();
        Self { raw: raw.trim().to_string(), norm, body }
    }
}

/// Lower case letters, digits and characters only.
pub fn normalize(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

const FILLERS: &[&str] = &["请帮我", "帮我", "给我", "我要", "我想", "请"];

pub fn strip_filler(norm: &str) -> &str {
    FILLERS.iter().find_map(|f| norm.strip_prefix(f)).unwrap_or(norm)
}

pub fn strip_particle(s: &str) -> &str {
    s.strip_suffix(['吧', '啊', '呀']).unwrap_or(s)
}

/// What a plugin makes of a sentence.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Do(ActionPlan),
    /// An answer to the card that is open, such as 「重说」. Never writes, never sends.
    Reply(&'static str),
    /// Understood, but it cannot be done; the text says why.
    Hint(String),
    /// Ours, and deliberately without effect. Nobody else may act on the sentence.
    Refused,
    /// About our words but not understood: a plugin that guesses from single words must not try.
    Unclear,
    NotMine,
}

impl From<ToolCall> for Verdict {
    fn from(call: ToolCall) -> Self {
        Self::Do(call.into())
    }
}

/// How a checked step is carried out.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// A flow the session already has, as its command.
    Session(String),
    /// A step for the desktop executor.
    Desktop(crate::plugins::DesktopStep),
    /// Several matches: the user picks one by its number.
    Choose { prompt: String, options: Vec<crate::plugins::Choice> },
    Hint(String),
}

/// A group of tools for one application, or for the desktop as a whole.
pub trait AppPlugin: Send + Sync {
    fn tools(&self) -> &'static [ToolSpec];
    /// A complete sentence. `step` is true for one half of a two-step sentence.
    fn understand(&self, said: &Said, ctx: &ScreenContext, step: bool) -> Verdict;
    /// `alone` is false for one of two steps, which only the desktop executor can run in one go.
    fn route(&self, call: &ToolCall, ctx: &ScreenContext, alone: bool) -> Route;
    /// True for a plugin that finds its names anywhere in a sentence. It is asked last, and not at all
    /// when another plugin's words were in the sentence.
    fn matches_loosely(&self) -> bool {
        false
    }
    /// The card whose words apply after `call`.
    fn state_after(&self, _call: &ToolCall) -> Option<&'static str> {
        None
    }
    /// What `call` does, for the receipt.
    fn describe(&self, call: &ToolCall) -> String;
}

/// All plugins, in the order in which they are asked.
pub struct Registry {
    plugins: Vec<Box<dyn AppPlugin>>,
}

impl Registry {
    pub fn new(plugins: Vec<Box<dyn AppPlugin>>) -> Self {
        Self { plugins }
    }

    pub fn plugins(&self) -> impl Iterator<Item = &dyn AppPlugin> {
        self.plugins.iter().map(|p| p.as_ref())
    }

    pub fn specs(&self) -> impl Iterator<Item = &ToolSpec> {
        self.plugins().flat_map(|p| p.tools())
    }

    pub fn spec(&self, tool: &str) -> Option<&ToolSpec> {
        self.specs().find(|s| s.name == tool)
    }

    pub fn owner(&self, tool: &str) -> Option<&dyn AppPlugin> {
        self.plugins().find(|p| p.tools().iter().any(|s| s.name == tool))
    }

    pub fn route(&self, call: &ToolCall, ctx: &ScreenContext, alone: bool) -> Route {
        match self.owner(&call.tool) {
            Some(plugin) => plugin.route(call, ctx, alone),
            None => Route::Hint("没有这个功能".to_string()),
        }
    }

    pub fn describe(&self, plan: &ActionPlan) -> String {
        let parts = plan.steps.iter().filter_map(|s| self.owner(&s.tool).map(|p| p.describe(s)));
        parts.collect::<Vec<_>>().join("，")
    }
}
