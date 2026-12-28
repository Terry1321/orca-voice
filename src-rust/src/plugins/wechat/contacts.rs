//! v6.3.0 local WeChat contact whitelist (never stored in the repo, never logged by name).
use crate::host::normalize;
use crate::plugins::windows_desktop::apps::{
    json_strings, local_config_paths, log_config_error, read_small_text,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

const MAX_NAME_CHARS: usize = 64;
const MIN_KEY_CHARS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    /// Exact WeChat remark or group name, the only text ever put into the search box.
    pub wechat_name: String,
    /// Normalised spoken forms (remark + aliases).
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactMatch {
    Unique(usize),
    Ambiguous,
    NotFound,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContactBook {
    pub entries: Vec<Contact>,
}

impl ContactBook {
    pub fn load() -> Self {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        let compat = Path::new(&local)
            .join("DailyActivity")
            .join("contacts-rules.json");
        Self::load_from(&local_config_paths("wechat_contacts.json"), &compat)
    }

    /// The first existing own file wins, even when broken: a typo there must not silently switch
    /// to the read-only DailyActivity list. Any problem yields an empty (refuse-everything) book.
    /// `"merge_daily_activity": true` in the own file adds the DailyActivity entries to it.
    pub fn load_from(own: &[PathBuf], compat: &Path) -> Self {
        for path in own.iter().map(PathBuf::as_path).chain([compat]) {
            let parsed = match read_small_text(path) {
                Ok(None) => continue,
                Ok(Some(text)) => Self::parse(&text).map(|book| (book, wants_merge(&text))),
                Err(e) => Err(e),
            };
            let (mut book, merge) = parsed.unwrap_or_else(|e| {
                log_config_error("wechat_contacts", &e);
                (Self::default(), false)
            });
            if merge && path != compat {
                match read_small_text(compat).and_then(|t| t.map_or(Ok(Self::default()), |t| Self::parse(&t))) {
                    Ok(other) => book.merge(other),
                    Err(e) => log_config_error("daily_activity_contacts", &e),
                }
            }
            return book;
        }
        Self::default()
    }

    /// Same remark: spoken forms are joined. Different remarks sharing one spoken form stay
    /// separate, so `lookup` reports them as ambiguous and the request is refused.
    fn merge(&mut self, other: Self) {
        for entry in other.entries {
            let keys = entry.keys;
            self.add(&entry.wechat_name, &keys);
        }
    }

    /// Accepts `contacts` as a map keyed by remark or as an array of objects, plus `groups` /
    /// `work_groups` as an array of names (or objects) or a map.
    pub fn parse(json_text: &str) -> Result<Self, String> {
        let root: Value =
            serde_json::from_str(json_text).map_err(|e| format!("bad_json:{:?}", e.classify()))?;
        if !root.is_object() {
            return Err("not_an_object".to_string());
        }
        let mut book = Self::default();
        for section in ["contacts", "groups", "work_groups"] {
            match root.get(section) {
                Some(Value::Object(map)) => {
                    for (name, v) in map {
                        book.add(name, &aliases_of(v));
                    }
                }
                Some(Value::Array(list)) => {
                    for v in list {
                        let name = v.as_str().or_else(|| {
                            ["wechat_name", "key", "name"]
                                .iter()
                                .find_map(|k| v.get(*k).and_then(Value::as_str))
                        });
                        if let Some(name) = name {
                            let aliases = if v.is_object() { aliases_of(v) } else { Vec::new() };
                            book.add(name, &aliases);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(book)
    }

    fn add(&mut self, name: &str, aliases: &[String]) {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > MAX_NAME_CHARS
            || name.chars().any(char::is_control)
        {
            return;
        }
        let mut keys = vec![spoken_key(name)];
        for alias in aliases {
            keys.push(spoken_key(alias));
            keys.extend(alias.split(is_alias_separator).map(spoken_key));
        }
        keys.retain(|k| k.chars().count() >= MIN_KEY_CHARS);
        if keys.is_empty() {
            return;
        }
        let idx = match self.entries.iter().position(|e| e.wechat_name == name) {
            Some(i) => i,
            None => {
                self.entries.push(Contact {
                    wechat_name: name.to_string(),
                    keys: Vec::new(),
                });
                self.entries.len() - 1
            }
        };
        let entry = &mut self.entries[idx];
        for k in keys {
            if !entry.keys.contains(&k) {
                entry.keys.push(k);
            }
        }
    }

    /// Exact match only (punctuation and case aside); no prefix, substring or fuzzy matching.
    pub fn lookup(&self, spoken: &str) -> ContactMatch {
        let key = spoken_key(spoken);
        let mut hits = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.keys.contains(&key));
        match (hits.next(), hits.next()) {
            (Some((i, _)), None) => ContactMatch::Unique(i),
            (Some(_), Some(_)) => ContactMatch::Ambiguous,
            _ => ContactMatch::NotFound,
        }
    }

    pub fn get(&self, index: usize) -> Option<&Contact> {
        self.entries.get(index)
    }
}

/// The recogniser writes 「张三」 as 「张3」, so digits and their characters count as the same.
fn spoken_key(name: &str) -> String {
    let digit = |c: char| "零一二三四五六七八九".chars().zip('0'..='9').find(|(han, _)| *han == c).map_or(c, |(_, d)| d);
    normalize(name).chars().map(digit).collect()
}

fn wants_merge(json_text: &str) -> bool {
    serde_json::from_str::<Value>(json_text)
        .is_ok_and(|v| v.get("merge_daily_activity") == Some(&Value::Bool(true)))
}

fn aliases_of(v: &Value) -> Vec<String> {
    if v.is_object() {
        let mut out = json_strings(v.get("alias"));
        out.extend(json_strings(v.get("aliases")));
        out
    } else {
        json_strings(Some(v))
    }
}

fn is_alias_separator(c: char) -> bool {
    "（）()【】[]「」/／\\、，,|｜；;".contains(c)
}
