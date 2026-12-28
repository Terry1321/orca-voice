//! The four tool plugins and what they are told about the screen.
pub mod browser;
pub mod mishearings;
pub mod orca;
pub mod phrases;
pub mod wechat;
pub mod windows_desktop;

use crate::host::{normalize, strip_filler, strip_particle, Registry};
use orca::cards::has_negation_or_edit_intent;
use orca::cli::BotEntry;
use serde::Serialize;
use windows_desktop::apps::{AppTarget, SwitchCatalog};

pub const PALETTE: &str = "command_palette";
pub const READING_ORCA: &str = "reading_orca_chat";
pub const PICKER: &str = "choosing_bot_to_open";
pub const READING_WECHAT: &str = "reading_wechat";
pub const READING_BROWSER: &str = "reading_browser";
pub const READING_SCREEN: &str = "reading_screen";
pub const PREVIEW_DRAFT: &str = "preview_wechat_draft";
/// Cards on which the desktop may be operated.
pub const DESK: &[&str] = &[PALETTE, READING_ORCA, READING_WECHAT, READING_BROWSER, READING_SCREEN];
pub const DESK_AND_PICKER: &[&str] =
    &[PALETTE, READING_ORCA, READING_WECHAT, READING_BROWSER, READING_SCREEN, PICKER];
pub const BARS: &[&str] = &[READING_WECHAT, READING_BROWSER, READING_SCREEN];

/// One checked step for the executor in the UI process. It does and verifies, it does not decide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopStep {
    pub tool: String,
    /// Direction, number, tab, address or search text.
    pub value: String,
    /// `left` or empty.
    pub pane: String,
    pub target: Option<AppTarget>,
}

impl DesktopStep {
    pub fn new(tool: &str, value: impl Into<String>) -> Self {
        Self { tool: tool.to_string(), value: value.into(), pane: String::new(), target: None }
    }
}

/// One line of a numbered list on a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub title: String,
    #[serde(skip)]
    pub url: String,
}

#[derive(Clone, Copy)]
pub struct ScreenContext<'a> {
    pub state: &'a str,
    pub catalog: &'a SwitchCatalog,
    pub bots: &'a [BotEntry],
    /// The numbered list currently shown, if any.
    pub choices: &'a [Choice],
}

impl<'a> ScreenContext<'a> {
    pub fn in_state(&self, state: &'a str) -> Self {
        Self { state, choices: &[], ..*self }
    }

    pub fn in_bar(&self) -> bool {
        BARS.contains(&self.state)
    }

    pub fn allows_desktop(&self) -> bool {
        DESK.contains(&self.state)
    }

    /// Any negation or question stops a command, whatever else was heard.
    pub fn is_vetoed(&self, raw: &str) -> bool {
        self.catalog.is_vetoed(raw)
    }

    /// The sentence is exactly a bot's name, with at most a verb before it: 「打开微信翻译」.
    pub fn names_a_bot(&self, body: &str) -> bool {
        const VERBS: &[&str] = &[
            "切换到", "切换道", "跳转到", "打开", "切到", "跳到", "换到", "换成", "看看", "查看", "进入",
        ];
        if self.in_bar() || self.state == PREVIEW_DRAFT {
            return false;
        }
        let body = strip_particle(strip_filler(body));
        let rest = VERBS.iter().find_map(|v| body.strip_prefix(v)).unwrap_or(body);
        self.bots.iter().any(|b| {
            let name = normalize(&b.name);
            !name.is_empty() && (name == rest || name == body)
        })
    }

    /// One of `nouns` is in the sentence, and not merely as part of a bot's name.
    pub fn mentions(&self, norm: &str, nouns: &[&str]) -> bool {
        let has = |s: &str| nouns.iter().any(|n| s.contains(n));
        if !has(norm) || crate::llama::is_check_needs_you_intent(norm) {
            return false;
        }
        let bots = self.bots.iter().map(|b| normalize(&b.name)).filter(|n| has(n) && norm.contains(n.as_str()));
        !bots.map(|n| norm.replacen(&n, "", 1)).any(|rest| !has(&rest) && !rest.contains(['第', '号']))
    }
}

pub fn has_question_or_negation(raw: &str) -> bool {
    raw.contains(['?', '？']) || has_negation_or_edit_intent(raw)
}

/// Asked in this order; the bot grammar, which looks for names anywhere in a sentence, comes last.
pub fn registry() -> Registry {
    Registry::new(vec![
        Box::new(wechat::WeChatPlugin),
        Box::new(browser::BrowserPlugin),
        Box::new(windows_desktop::WindowsDesktopPlugin),
        Box::new(orca::OrcaPlugin),
    ])
}
