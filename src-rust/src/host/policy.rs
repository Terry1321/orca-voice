//! The one gate every plan passes, whoever made it.
use super::tool::{ActionPlan, RiskTier, ToolSpec, MAX_STEPS};
use super::Registry;

/// Who proposes the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A sentence of the user that one of the fixed phrases matched.
    Rules,
    /// A button on a card.
    Button,
    /// A sound that resembles one of the user's own recordings; it has no words to check.
    Template,
    /// A language model's answer.
    Cloud,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rules => "rules",
            Self::Button => "button",
            Self::Template => "personal_template",
            Self::Cloud => "cloud_planner",
        }
    }

    fn is_the_user(self) -> bool {
        matches!(self, Self::Rules | Self::Button)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Gate {
    Run(ActionPlan),
    /// Not allowed as proposed; this plan only opens the card on which the user can confirm.
    Confirm(ActionPlan),
    Refuse(String),
}

pub struct PolicyGate;

impl PolicyGate {
    pub fn check(registry: &Registry, mut plan: ActionPlan, source: Source, state: &str) -> Gate {
        if plan.steps.is_empty() || plan.steps.len() > MAX_STEPS {
            return Gate::Refuse("bad_step_count".to_string());
        }
        let several = plan.steps.len() > 1;
        let mut confirm = false;
        for (i, step) in plan.steps.iter_mut().enumerate() {
            let Some(mut spec) = registry.spec(&step.tool) else {
                return Gate::Refuse(format!("unknown_tool:{}", step.tool));
            };
            if spec.by_user_only && !source.is_the_user() {
                return Gate::Refuse(format!("user_only:{}", spec.name));
            }
            if several && spec.risk != RiskTier::L0Reversible {
                return Gate::Refuse(format!("must_stand_alone:{}", spec.name));
            }
            if several && i == 0 && !spec.may_lead {
                return Gate::Refuse(format!("cannot_lead:{}", spec.name));
            }
            if several && i == 1 && !spec.may_follow {
                return Gate::Refuse(format!("cannot_follow:{}", spec.name));
            }
            if !source.is_the_user() && spec.risk != RiskTier::L0Reversible && !spec.opens_confirmation() {
                let Some(opener) = confirmation_opener(registry, spec, source) else {
                    return Gate::Refuse(format!("needs_the_user:{}", spec.name));
                };
                spec = opener;
                step.tool = opener.name.to_string();
                step.args.retain(|name, _| opener.arg(name).is_some());
                confirm = true;
            }
            if source == Source::Template && spec.risk != RiskTier::L0Reversible {
                return Gate::Refuse(format!("not_by_sound:{}", spec.name));
            }
            if let Err(e) = spec.accepts(&step.args) {
                return Gate::Refuse(e);
            }
            // The second step works in whatever the first one opened, so only the first is tied to the card.
            if i == 0 && !spec.states.contains(&state) {
                return Gate::Refuse(format!("not_here:{}", spec.name));
            }
        }
        if confirm { Gate::Confirm(plan) } else { Gate::Run(plan) }
    }
}

/// A send proposed by a model becomes the preview of that message. Filling is simply refused.
fn confirmation_opener<'a>(registry: &'a Registry, spec: &ToolSpec, source: Source) -> Option<&'a ToolSpec> {
    let opener = spec.confirm_via.filter(|_| source == Source::Cloud && spec.risk == RiskTier::L2ExternalSend)?;
    registry.spec(opener)
}
