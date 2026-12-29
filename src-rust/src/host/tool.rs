//! What a tool looks like: name, parameters, risk, and where it may be used. The same declaration
//! checks what the rules produce and becomes the schema a cloud model sees.
use serde::Serialize;
use serde_json::{json, Map, Value};

/// Fixed per tool at compile time. Nothing at run time, least of all a model, can lower it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskTier {
    /// Switching, scrolling, opening: runs at once.
    L0Reversible,
    /// Writes into an input box and never sends.
    L1WriteInput,
    /// Leaves the computer under the user's name.
    L2ExternalSend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    Choice(&'static [&'static str]),
    Number { min: u8, max: u8 },
    /// One line of at most `max` characters.
    Line { max: usize },
    /// A message; may be empty and may have line breaks.
    Message { max: usize },
}

#[derive(Debug, Clone, Copy)]
pub struct ArgSpec {
    pub name: &'static str,
    pub about: &'static str,
    pub kind: ArgKind,
    pub required: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ToolSpec {
    pub name: &'static str,
    pub about: &'static str,
    pub risk: RiskTier,
    pub args: &'static [ArgSpec],
    /// Card states in which the tool exists at all.
    pub states: &'static [&'static str],
    /// May be the first, or the second, of two steps.
    pub may_lead: bool,
    pub may_follow: bool,
    /// The tool that opens the confirmation card for this one. A tool that names itself is that opener.
    pub confirm_via: Option<&'static str>,
    /// Only words or a button of the user may ask for it, never a model.
    pub by_user_only: bool,
    /// Scrolls or shows another place and nothing else. Only such a tool may be run on words that noise removal
    /// made out (`host::hearing`), because those may be invented. Off unless a tool says so.
    pub only_looks: bool,
}

impl ArgSpec {
    pub const fn new(name: &'static str, about: &'static str, kind: ArgKind) -> Self {
        Self { name, about, kind, required: true }
    }

    pub const fn optional(self) -> Self {
        Self { required: false, ..self }
    }
}

impl ToolSpec {
    /// A tool that stands alone.
    pub const fn new(
        name: &'static str,
        about: &'static str,
        risk: RiskTier,
        args: &'static [ArgSpec],
        states: &'static [&'static str],
    ) -> Self {
        Self { name, about, risk, args, states, may_lead: false, may_follow: false, confirm_via: None, by_user_only: false, only_looks: false }
    }

    pub const fn leads(self) -> Self {
        Self { may_lead: true, ..self }
    }

    pub const fn follows(self) -> Self {
        Self { may_follow: true, ..self }
    }

    pub const fn by_user_only(self) -> Self {
        Self { by_user_only: true, ..self }
    }

    pub const fn only_looks(self) -> Self {
        Self { only_looks: true, ..self }
    }

    pub const fn confirmed_via(self, opener: &'static str) -> Self {
        Self { confirm_via: Some(opener), ..self }
    }

    pub fn arg(&self, name: &str) -> Option<&ArgSpec> {
        self.args.iter().find(|a| a.name == name)
    }

    pub fn opens_confirmation(&self) -> bool {
        self.confirm_via == Some(self.name)
    }

    /// JSON schema of the parameters.
    pub fn parameters(&self) -> Value {
        let mut properties = Map::new();
        for a in self.args {
            let mut p = match a.kind {
                ArgKind::Choice(options) => json!({ "type": "string", "enum": options }),
                ArgKind::Number { min, max } => json!({ "type": "integer", "minimum": min, "maximum": max }),
                ArgKind::Line { max } | ArgKind::Message { max } => json!({ "type": "string", "maxLength": max }),
            };
            p["description"] = json!(a.about);
            properties.insert(a.name.to_string(), p);
        }
        let required: Vec<&str> = self.args.iter().filter(|a| a.required).map(|a| a.name).collect();
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        })
    }

    /// Every argument is declared, present when required, and inside its limits.
    pub fn accepts(&self, args: &Map<String, Value>) -> Result<(), String> {
        if let Some(name) = args.keys().find(|k| self.arg(k).is_none()) {
            return Err(format!("unknown_arg:{}:{name}", self.name));
        }
        for a in self.args {
            let ok = match args.get(a.name) {
                None => !a.required,
                Some(v) => fits(a.kind, v),
            };
            if !ok {
                return Err(format!("bad_arg:{}:{}", self.name, a.name));
            }
        }
        Ok(())
    }
}

fn fits(kind: ArgKind, v: &Value) -> bool {
    match kind {
        ArgKind::Choice(options) => v.as_str().is_some_and(|s| options.contains(&s)),
        ArgKind::Number { min, max } => v.as_u64().is_some_and(|n| (u64::from(min)..=u64::from(max)).contains(&n)),
        ArgKind::Line { max } => v.as_str().is_some_and(|s| {
            !s.trim().is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control)
        }),
        ArgKind::Message { max } => v.as_str().is_some_and(|s| {
            s.chars().count() <= max && !s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolCall {
    pub tool: String,
    pub args: Map<String, Value>,
}

impl ToolCall {
    pub fn new(tool: &str) -> Self {
        Self { tool: tool.to_string(), args: Map::new() }
    }

    pub fn with(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.args.insert(name.to_string(), value.into());
        self
    }

    pub fn text(&self, name: &str) -> &str {
        self.args.get(name).and_then(Value::as_str).unwrap_or("")
    }

    pub fn number(&self, name: &str) -> usize {
        self.args.get(name).and_then(Value::as_u64).unwrap_or(0) as usize
    }
}

pub const MAX_STEPS: usize = 2;

/// One or two steps, in order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ActionPlan {
    pub steps: Vec<ToolCall>,
}

impl From<ToolCall> for ActionPlan {
    fn from(step: ToolCall) -> Self {
        Self { steps: vec![step] }
    }
}
