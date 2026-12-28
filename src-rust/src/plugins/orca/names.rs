//! Which bot a spoken name or number means.
use super::cards::{is_bot_name_command, OPEN_VERBS};
use super::cli::BotEntry;
use crate::host::{normalize, strip_filler};
use crate::plugins::windows_desktop::apps::{local_config_paths, log_config_error, read_small_text, SwitchCatalog};

const ORDINALS: [&str; 6] = ["第一个", "第二个", "第三个", "第四个", "第五个", "第六个"];

/// 1 to 6 as the card command.
pub fn ordinal_keyword(n: usize) -> Option<&'static str> {
    ORDINALS.get(n.wrapping_sub(1)).copied()
}

/// The user's own spoken names of bots: the `@` labels of `keywords_custom.txt`, a file made for the
/// keyword spotter of v6. Its pinyin column has no use any more.
pub fn load_bot_aliases() -> Vec<String> {
    let mut names = Vec::new();
    for path in local_config_paths("keywords_custom.txt") {
        match read_small_text(&path) {
            Ok(Some(text)) => names.extend(bot_aliases(&text)),
            Ok(None) => {}
            Err(e) => log_config_error("keywords_custom", &e),
        }
    }
    names.sort();
    names.dedup();
    names
}

pub fn bot_aliases(text: &str) -> Vec<String> {
    let label = |line: &str| {
        let line = line.trim();
        let label = line.split_once('@').filter(|_| !line.starts_with('#'))?.1.split_whitespace().next()?;
        let name = label.trim_start_matches("打开:").trim_start_matches("机器人:");
        (name.chars().count() >= 2 && is_bot_name_command(name)).then(|| name.to_string())
    };
    text.lines().filter_map(label).collect()
}

/// A bot called by one of those names, and whether the sentence asks to open its page.
pub fn aliased_bot(norm: &str, catalog: &SwitchCatalog, bots: &[BotEntry]) -> Option<(String, bool)> {
    let body = strip_filler(norm);
    let verb = OPEN_VERBS.iter().find_map(|v| body.strip_prefix(v));
    let name = verb.unwrap_or(body);
    let alias = catalog.bot_aliases.iter().find(|a| normalize(a) == name)?;
    let bot = resolve_bot_for_keyword(alias, bots)?;
    Some((bot.name, verb.is_some()))
}

pub fn resolve_bot_for_keyword(kw: &str, bots: &[BotEntry]) -> Option<BotEntry> {
    match kw {
        "第一" | "第一个" | "选一" => bots.iter().find(|b| b.index == 1).cloned(),
        "第二" | "第二个" | "选二" => bots.iter().find(|b| b.index == 2).cloned(),
        "第三" | "第三个" | "选三" => bots.iter().find(|b| b.index == 3).cloned(),
        "第四" | "第四个" | "选四" => bots.iter().find(|b| b.index == 4).cloned(),
        "第五" | "第五个" | "选五" => bots.iter().find(|b| b.index == 5).cloned(),
        "第六" | "第六个" | "选六" => bots.iter().find(|b| b.index == 6).cloned(),
        "本机" => bots
            .iter()
            .find(|b| b.server_on.is_none())
            .or_else(|| bots.first())
            .cloned(),
        raw => {
            let needle = raw.strip_prefix("机器人:").unwrap_or(raw).trim();
            if needle.is_empty() {
                return None;
            }
            let needle_low = needle.to_lowercase();
            // 1) Exact match (case-insensitive)
            if let Some(exact) = bots.iter().find(|b| b.name.to_lowercase() == needle_low) {
                return Some(exact.clone());
            }
            // 2) Generic bilingual alias equivalence (AssistantBot/主助理, DevBot/开发助手, OpsBot/运维助手, ResearchBot/研究助手)
            let eq_pair: Option<&[&str]> = match needle_low.as_str() {
                "主助理" | "assistantbot" | "assistant" => Some(&["主助理", "assistantbot"]),
                "开发助手" | "devbot" | "研发助手" => Some(&["开发助手", "devbot"]),
                "运维助手" | "opsbot" => Some(&["运维助手", "opsbot"]),
                "研究助手" | "researchbot" => Some(&["研究助手", "researchbot"]),
                _ => None,
            };
            if let Some(eqs) = eq_pair {
                if let Some(found) = bots.iter().find(|b| {
                    let bl = b.name.to_lowercase();
                    eqs.iter().any(|e| bl == *e)
                }) {
                    return Some(found.clone());
                }
            }
            // 3) Unique substring match against live `orca bot list` entries
            let matches: Vec<&BotEntry> = bots
                .iter()
                .filter(|b| b.name.to_lowercase().contains(&needle_low))
                .collect();
            if matches.len() == 1 {
                return Some(matches[0].clone());
            }
            None
        }
    }
}

pub fn resolve_open_bot_for_keyword(kw: &str, bots: &[BotEntry]) -> Option<BotEntry> {
    let target = kw.strip_prefix("打开:")?;
    match target {
        "1" => bots.iter().find(|b| b.index == 1).cloned(),
        "2" => bots.iter().find(|b| b.index == 2).cloned(),
        "3" => bots.iter().find(|b| b.index == 3).cloned(),
        "4" => bots.iter().find(|b| b.index == 4).cloned(),
        "5" => bots.iter().find(|b| b.index == 5).cloned(),
        "6" => bots.iter().find(|b| b.index == 6).cloned(),
        other => resolve_bot_for_keyword(other, bots),
    }
}
