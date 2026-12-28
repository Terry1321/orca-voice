//! One sentence on one card, decided as the daemon decides it.
use crate::config::AppConfig;
use crate::eval::default_eval_bots;
use crate::eval::listener::command_of;
use crate::host::planner::{Decision, HostCore};
use crate::plugins::orca::cli::BotEntry;
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::plugins::{registry, ScreenContext};
use std::time::Instant;

pub struct Desk {
    pub catalog: SwitchCatalog,
    pub bots: Vec<BotEntry>,
}

impl Desk {
    pub fn new(catalog: SwitchCatalog) -> Self {
        Self { catalog, bots: default_eval_bots(&AppConfig::default()) }
    }

    pub fn with_bot_named(mut self, name: &str) -> Self {
        self.bots[0].name = name.to_string();
        self
    }

    pub fn ctx<'a>(&'a self, state: &'a str) -> ScreenContext<'a> {
        ScreenContext { state, catalog: &self.catalog, bots: &self.bots, choices: &[] }
    }

    /// `template`: the phrase of the user's own recording that sounds like it.
    pub fn decide(&self, text: &str, template: Option<&str>, state: &str) -> Decision {
        let now = Instant::now();
        HostCore::new(registry()).decide(text, now, now, &self.ctx(state), || template.map(str::to_string))
    }

    pub fn command(&self, text: &str, state: &str) -> Option<String> {
        self.command_or(text, None, state)
    }

    pub fn command_or(&self, text: &str, template: Option<&str>, state: &str) -> Option<String> {
        let decision = self.decide(text, template, state);
        command_of(&HostCore::new(registry()), decision, &self.ctx(state))
    }
}
