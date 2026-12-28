//! Read-only index of the bookmarks in every Chrome and Edge profile. Nothing found here is ever
//! logged, sent or stored: only counts leave this file.
use crate::host::normalize;
use crate::logger;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 32;
/// More matches than this do not fit on the card.
pub const MAX_CHOICES: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
    key: String,
    host: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found<'a> {
    None,
    /// One clear answer.
    One(&'a Bookmark),
    /// Two to six, or a single one that only resembles what was said.
    Several(Vec<&'a Bookmark>),
    TooMany(usize),
}

/// Bookmarks of the last used profile first.
#[derive(Debug, Clone, Default)]
pub struct BookmarkIndex {
    entries: Vec<Bookmark>,
}

/// The `User Data` folders of both browsers.
fn default_roots() -> Vec<PathBuf> {
    let Ok(local) = std::env::var("LOCALAPPDATA") else {
        return Vec::new();
    };
    let base = Path::new(&local);
    vec![base.join("Google/Chrome/User Data"), base.join("Microsoft/Edge/User Data")]
}

fn read_json(path: &Path) -> Option<Value> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    serde_json::from_str(std::fs::read_to_string(path).ok()?.trim_start_matches('\u{feff}')).ok()
}

/// `Default` and every `Profile N` that has bookmarks, the last used one first.
fn profiles(root: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n == "Default" || n.starts_with("Profile "))
        .filter(|n| root.join(n).join("Bookmarks").is_file())
        .collect();
    names.sort();
    let state = read_json(&root.join("Local State")).unwrap_or(Value::Null);
    let last_used = state.pointer("/profile/last_used").and_then(Value::as_str).unwrap_or("");
    let active: Vec<&str> = state
        .pointer("/profile/last_active_profiles")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    names.sort_by_key(|n| (n != last_used, !active.contains(&n.as_str())));
    names.into_iter().map(|n| root.join(n)).collect()
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.rsplit('@').next().unwrap_or(host).to_lowercase()
}

fn is_web(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")) && !url.chars().any(|c| c.is_control() || c == ' ')
}

/// How many characters of `query` appear in `title` in the same order, relative to both lengths.
fn resemblance(query: &str, title: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (query.chars().collect(), title.chars().collect());
    let mut row = vec![0usize; b.len() + 1];
    for x in &a {
        let mut diagonal = 0;
        for (j, y) in b.iter().enumerate() {
            let next = if x == y { diagonal + 1 } else { row[j].max(row[j + 1]) };
            diagonal = std::mem::replace(&mut row[j + 1], next);
        }
    }
    2.0 * row[b.len()] as f32 / (a.len() + b.len()).max(1) as f32
}

impl BookmarkIndex {
    pub fn load() -> Self {
        Self::load_from(&default_roots())
    }

    /// A missing or broken file only loses that one profile.
    pub fn load_from(roots: &[PathBuf]) -> Self {
        let mut index = Self::default();
        let (mut files, mut broken) = (0, 0);
        for profile in roots.iter().flat_map(|r| profiles(r)) {
            files += 1;
            match read_json(&profile.join("Bookmarks")) {
                Some(v) => {
                    for root in ["bookmark_bar", "other", "synced"] {
                        index.collect(&v["roots"][root], 0);
                    }
                }
                None => broken += 1,
            }
        }
        logger::log_event("bookmarks_indexed", json!({ "profiles": files, "unreadable": broken, "count": index.len() }));
        index
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    fn collect(&mut self, node: &Value, depth: usize) {
        if let Some(children) = node["children"].as_array().filter(|_| depth < MAX_DEPTH) {
            children.iter().for_each(|c| self.collect(c, depth + 1));
        }
        let (Some(title), Some(url)) = (node["name"].as_str(), node["url"].as_str()) else {
            return;
        };
        if node["type"] != "url" || !is_web(url) || self.entries.iter().any(|b| b.url == url && b.title == title) {
            return;
        }
        self.entries.push(Bookmark {
            title: title.to_string(),
            url: url.to_string(),
            key: normalize(title),
            host: host_of(url),
        });
    }

    /// The best kind of match decides; weaker ones are not mixed in.
    pub fn find(&self, query: &str) -> Found<'_> {
        let key = normalize(query);
        if key.chars().count() < 2 {
            return Found::None;
        }
        let words: Vec<String> = query.split_whitespace().map(normalize).filter(|w| !w.is_empty()).collect();
        let tests: [&dyn Fn(&Bookmark) -> bool; 4] = [
            &|b| b.key == key,
            &|b| b.key.starts_with(&key),
            &|b| b.key.contains(&key) || (words.len() > 1 && words.iter().all(|w| b.key.contains(w.as_str()))),
            &|b| key.is_ascii() && key.len() >= 3 && b.host.contains(&key),
        ];
        for test in tests {
            let hits = self.distinct(|b| test(b));
            match hits.len() {
                0 => {}
                1 => return Found::One(hits[0]),
                2..=MAX_CHOICES => return Found::Several(hits),
                n => return Found::TooMany(n),
            }
        }
        let mut close = self.distinct(|b| resemblance(&key, &b.key) >= 0.6);
        close.sort_by(|a, b| resemblance(&key, &b.key).total_cmp(&resemblance(&key, &a.key)));
        close.truncate(MAX_CHOICES);
        if close.is_empty() { Found::None } else { Found::Several(close) }
    }

    /// The same address saved in two profiles is one answer.
    fn distinct(&self, test: impl Fn(&Bookmark) -> bool) -> Vec<&Bookmark> {
        let mut out: Vec<&Bookmark> = Vec::new();
        for b in self.entries.iter().filter(|b| test(b)) {
            if !out.iter().any(|o| o.url.trim_end_matches('/') == b.url.trim_end_matches('/')) {
                out.push(b);
            }
        }
        out
    }

    /// Titles worth showing a cloud planner for this sentence; never addresses.
    pub fn titles_near(&self, text: &str, most: usize) -> Vec<String> {
        let text = normalize(text);
        let chars: Vec<char> = text.chars().collect();
        let shares_a_pair = |b: &&Bookmark| chars.windows(2).any(|w| b.key.contains(&w.iter().collect::<String>()));
        self.entries.iter().filter(shares_a_pair).take(most).map(|b| b.title.clone()).collect()
    }
}
