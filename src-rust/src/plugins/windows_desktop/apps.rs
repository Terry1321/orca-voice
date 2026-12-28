//! Which program a spoken name means, and everything the user can add to it
//! (docs/V63_APP_SWITCH_CONTRACT.md). Pure text and config logic: the UI process does the Win32 work.
use crate::config::AppConfig;
use crate::host::{normalize, strip_filler, strip_particle};
use crate::logger;
use crate::plugins::browser::bookmarks::BookmarkIndex;
use crate::plugins::browser::sites::SiteBook;
use crate::plugins::has_question_or_negation;
use crate::plugins::orca::names::load_bot_aliases;
use crate::plugins::wechat::contacts::ContactBook;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const APP_MAX_CHARS: usize = 12;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
pub const DESKTOP_ID: &str = "desktop";
const VETO_CHARS: &[char] = &[
    '别', '不', '没', '甭', '勿', '未', '莫', '休', '否', '吗', '么', '呢', '唔', '咪', '冇', '咩',
];
const APP_VERBS: &[&str] = &["切换到", "打开", "切到", "切回", "换到", "回到", "切", "开"];
const DESKTOP_VERBS: &[&str] = &["切换到", "回到", "切到", "切回", "显示", "切"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppTarget {
    pub id: String,
    pub label: String,
    /// Spoken nouns that switch on their own when the full utterance matches.
    pub aliases: Vec<String>,
    pub processes: Vec<String>,
    pub window_classes: Vec<String>,
    pub window_titles: Vec<String>,
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

impl AppTarget {
    fn builtin(id: &str, label: &str, aliases: &[&str], processes: &[&str]) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            aliases: strings(aliases),
            processes: strings(processes),
            window_classes: Vec::new(),
            window_titles: Vec::new(),
        }
    }
}

pub fn builtin_targets() -> Vec<AppTarget> {
    let mut wechat = AppTarget::builtin(
        "wechat",
        "微信",
        &["微信"],
        &["WeChat", "Weixin"],
    );
    wechat.window_classes = strings(&["WeChatMainWndForPC"]);
    wechat.window_titles = strings(&["微信", "WeChat", "Weixin"]);
    let mut orca = AppTarget::builtin(
        "orca",
        "欧卡",
        &["欧卡", "orca"],
        &["Orca"],
    );
    orca.window_titles = strings(&["Orca"]);
    let mut wps = AppTarget::builtin(
        "wps",
        "WPS",
        &["文档", "wps"],
        &["wps", "et", "wpp"],
    );
    // A leading `*` matches the end of the title; helper windows (shadow, cloud disk) never match.
    wps.window_titles = strings(&["* - WPS Office", "WPS Office"]);
    vec![
        wechat,
        AppTarget::builtin(
            "browser",
            "浏览器",
            &["浏览器", "chrome", "谷歌浏览器", "chrome浏览器", "edge", "edge浏览器"],
            &["chrome", "msedge"],
        ),
        orca,
        wps,
        AppTarget::builtin("desktop", "桌面", &["桌面"], &[]),
    ]
}

/// Everything the user can add by editing a file, reloaded on every wake so edits need no restart.
#[derive(Debug, Clone)]
pub struct SwitchCatalog {
    pub targets: Vec<AppTarget>,
    pub contacts: ContactBook,
    /// Other spoken names of the user's bots.
    pub bot_aliases: Vec<String>,
    pub sites: SiteBook,
    pub bookmarks: Arc<BookmarkIndex>,
}

impl Default for SwitchCatalog {
    fn default() -> Self {
        Self {
            targets: builtin_targets(),
            contacts: ContactBook::default(),
            bot_aliases: Vec::new(),
            sites: SiteBook::default(),
            bookmarks: Arc::default(),
        }
    }
}

impl SwitchCatalog {
    pub fn load() -> Self {
        let mut catalog = Self::default();
        for path in local_config_paths("app_targets.json") {
            let text = match read_small_text(&path) {
                Ok(Some(t)) => t,
                Ok(None) => continue,
                Err(e) => {
                    log_config_error("app_targets", &e);
                    break;
                }
            };
            match merge_app_targets(builtin_targets(), &text) {
                Ok(targets) => catalog.targets = targets,
                Err(e) => log_config_error("app_targets", &e),
            }
            break;
        }
        catalog.contacts = ContactBook::load();
        catalog.bot_aliases = load_bot_aliases();
        catalog.sites = SiteBook::load();
        catalog
    }

    /// Whole-utterance match on a strong alias. `None` when nothing or more than one target fits.
    pub fn match_app_phrase(&self, text: &str) -> Option<&AppTarget> {
        self.match_noun(&app_nouns(text)?)
    }

    /// Any negation or question character stops an app switch, whatever follows it: the streaming model
    /// often garbles the rest (「别现事桌面」). Only a configured alias may contain such a character.
    pub fn is_vetoed(&self, raw: &str) -> bool {
        if has_question_or_negation(raw) {
            return true;
        }
        let mut norm = normalize(raw);
        for alias in self.targets.iter().flat_map(|t| &t.aliases) {
            let alias = normalize(alias);
            if alias.contains(VETO_CHARS) {
                norm = norm.replace(&alias, "");
            }
        }
        norm.contains(VETO_CHARS)
    }

    fn match_noun(&self, nouns: &AppNouns) -> Option<&AppTarget> {
        let mut hits = self.targets.iter().filter(|t| {
            let noun = if t.id == DESKTOP_ID {
                &nouns.desktop
            } else {
                &nouns.app
            };
            has_alias(&t.aliases, noun.as_deref())
        });
        let first = hits.next()?;
        hits.next().is_none().then_some(first)
    }

    pub fn target_by_id(&self, id: &str) -> Option<&AppTarget> {
        self.targets.iter().find(|t| t.id == id)
    }
}

/// `%LOCALAPPDATA%\OrcaVoice` first, then `ORCAVOICE_HOME`.
pub fn local_config_paths(file: &str) -> Vec<PathBuf> {
    let mut paths = vec![AppConfig::app_data_dir().join(file)];
    let home = AppConfig::default_base_dir().join(file);
    if !paths.contains(&home) {
        paths.push(home);
    }
    paths
}

/// `Ok(None)` means the file does not exist; every other problem is an error.
pub fn read_small_text(path: &Path) -> Result<Option<String>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("stat_failed:{:?}", e.kind())),
    };
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return Err("not_a_small_file".to_string());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("read_failed:{:?}", e.kind()))?;
    Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
}

/// Error kinds only: config content may hold real names.
pub fn log_config_error(what: &str, error: &str) {
    logger::log_event(
        "switch_config_ignored",
        json!({ "config": what, "error": error }),
    );
}

pub fn json_strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => vec![s.trim().to_string()],
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .collect(),
        _ => Vec::new(),
    }
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect()
}

/// Same `id` replaces only the provided fields; a new `id` needs aliases and processes.
pub fn merge_app_targets(base: Vec<AppTarget>, json_text: &str) -> Result<Vec<AppTarget>, String> {
    let root: Value =
        serde_json::from_str(json_text).map_err(|e| format!("bad_json:{:?}", e.classify()))?;
    let list = root
        .get("targets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "missing_targets".to_string())?;
    let mut out = base;
    for item in list {
        let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        {
            continue;
        }
        let aliases: Vec<String> = json_strings(item.get("aliases"))
            .into_iter()
            .filter(|a| normalize(a).chars().count() >= 2)
            .collect();
        let processes: Vec<String> = json_strings(item.get("processes"))
            .into_iter()
            .map(|p| strip_exe(&p))
            .filter(|p| !p.is_empty())
            .collect();
        let label = json_strings(item.get("label")).into_iter().next();
        let classes = json_strings(item.get("window_classes"));
        let titles = json_strings(item.get("window_titles"));
        if let Some(t) = out.iter_mut().find(|t| t.id == id) {
            if !aliases.is_empty() {
                t.aliases = aliases;
            }
            if !processes.is_empty() {
                let kept = |p: &String| t.processes.iter().any(|old| old.eq_ignore_ascii_case(p));
                if !processes.iter().any(kept) {
                    // Another program altogether: the builtin window names cannot apply to it.
                    t.window_classes.clear();
                    t.window_titles.clear();
                }
                t.processes = processes;
            }
            if let Some(l) = label {
                t.label = l;
            }
            if !classes.is_empty() {
                t.window_classes = classes;
            }
            if !titles.is_empty() {
                t.window_titles = titles;
            }
        } else if !aliases.is_empty() && !processes.is_empty() {
            out.push(AppTarget {
                id: id.to_string(),
                label: label.unwrap_or_else(|| aliases[0].clone()),
                aliases,
                processes,
                window_classes: classes,
                window_titles: titles,
            });
        }
    }
    Ok(out)
}

fn strip_exe(p: &str) -> String {
    let n = p.len();
    if n > 4 && p.is_char_boundary(n - 4) && p[n - 4..].eq_ignore_ascii_case(".exe") {
        p[..n - 4].to_string()
    } else {
        p.to_string()
    }
}

/// The noun left after an app verb and after a desktop verb (`回到/显示` only fit the desktop).
struct AppNouns {
    app: Option<String>,
    desktop: Option<String>,
}

fn has_alias(aliases: &[String], noun: Option<&str>) -> bool {
    noun.is_some_and(|n| aliases.iter().any(|a| normalize(a) == n))
}

fn app_nouns(text: &str) -> Option<AppNouns> {
    let norm = normalize(text);
    if norm.is_empty() || norm.chars().count() > APP_MAX_CHARS || has_question_or_negation(text) {
        return None;
    }
    let body = strip_particle(strip_filler(&norm));
    let after = |verbs: &[&str]| {
        verbs.iter().find_map(|v| body.strip_prefix(v)).filter(|n| !n.is_empty()).map(str::to_string)
    };
    Some(AppNouns { app: after(APP_VERBS), desktop: after(DESKTOP_VERBS) })
}
