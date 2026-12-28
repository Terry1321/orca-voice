//! Items the user has answered and whose bot has not taken them yet. They stay off the card for a while.
//! On disk are only the computer, the number, a mark of the question and the time; never a word of either side.
use crate::logger;
use crate::plugins::orca::cli::{NeedsYouFetchResult, NeedsYouItem};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HIDE_SECS: u64 = 30 * 60;
/// An item nobody has asked about for a week is forgotten.
const KEEP_SECS: u64 = 7 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    environment: String,
    number: u64,
    /// The question that was answered. A new one on the same item is shown at once.
    question: String,
    /// Seconds since 1970.
    at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Not answered yet, or asked anew.
    Open,
    /// Answered a moment ago.
    Waiting,
    /// Answered this many minutes ago, and still not taken.
    Overdue(u64),
}

#[derive(Default)]
pub struct HandedOver {
    /// `None` keeps everything in memory.
    path: Option<PathBuf>,
    entries: Vec<Entry>,
    /// For the message only, and gone after a restart.
    bots: HashMap<(String, u64), String>,
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Orca's number of the question, or a fingerprint of it where the host sent none.
fn question_of(item: &NeedsYouItem) -> String {
    if !item.event_id.trim().is_empty() {
        return item.event_id.clone();
    }
    let mut hash = DefaultHasher::new();
    (&item.prompt, &item.context).hash(&mut hash);
    item.options.iter().for_each(|o| o.label.hash(&mut hash));
    format!("#{:016x}", hash.finish())
}

impl HandedOver {
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let entries = serde_json::from_str(&text).unwrap_or_default();
        Self { path: Some(path.to_path_buf()), entries, bots: HashMap::new() }
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let fresh = path.with_extension("tmp");
        let text = serde_json::to_string(&self.entries).unwrap_or_default();
        if let Err(e) = std::fs::write(&fresh, text).and_then(|()| std::fs::rename(&fresh, path)) {
            logger::log_event("handed_over_not_saved", json!({ "error": e.kind().to_string() }));
        }
    }

    pub fn add(&mut self, item: &NeedsYouItem, now: u64) {
        self.entries.retain(|e| (&e.environment, e.number) != (&item.environment, item.number));
        self.entries.push(Entry {
            environment: item.environment.clone(),
            number: item.number,
            question: question_of(item),
            at: now,
        });
        self.bots.insert((item.environment.clone(), item.number), item.bot_name.clone());
        self.save();
    }

    pub fn standing(&self, item: &NeedsYouItem, now: u64) -> Standing {
        let question = question_of(item);
        let hit = self.entries.iter().find(|e| {
            e.number == item.number && e.environment == item.environment && e.question == question
        });
        // A clock that was set back proves nothing, so the item is shown.
        match hit.and_then(|e| now.checked_sub(e.at)) {
            None => Standing::Open,
            Some(age) if age < HIDE_SECS => Standing::Waiting,
            Some(age) => Standing::Overdue(age / 60),
        }
    }

    /// Forgets what is settled and names the bots that have taken an item. Only a bot that has answered this
    /// time can show that an item is gone; one that is offline proves nothing.
    pub fn refresh(&mut self, fetched: &NeedsYouFetchResult, now: u64) -> Vec<String> {
        let mut taken = Vec::new();
        let before = self.entries.len();
        let bots = &self.bots;
        self.entries.retain(|e| {
            if now.saturating_sub(e.at) > KEEP_SECS {
                return false;
            }
            let same = fetched.items.iter().find(|i| i.number == e.number && i.environment == e.environment);
            if let Some(item) = same {
                return question_of(item) == e.question;
            }
            let mut answered = fetched.answered.iter().filter(|(env, _)| *env == e.environment);
            match bots.get(&(e.environment.clone(), e.number)) {
                Some(bot) if answered.any(|(_, name)| name == bot) => {
                    if !taken.contains(bot) {
                        taken.push(bot.clone());
                    }
                    false
                }
                Some(_) => true,
                None => answered.next().is_none(),
            }
        });
        let entries = &self.entries;
        self.bots.retain(|(env, number), _| entries.iter().any(|e| e.environment == *env && e.number == *number));
        if self.entries.len() != before {
            self.save();
        }
        taken
    }
}
