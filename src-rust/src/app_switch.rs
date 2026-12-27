//! v6.3.0 voice app switching and whitelisted WeChat contact grammar (see docs/V63_APP_SWITCH_CONTRACT.md).
//! Pure text and config logic: the UI bridges do the Win32 work.
use crate::app_control::{
    allows_control, arbitrate_control, control_for_kws, is_app_reading_state, READING_BROWSER, READING_WECHAT,
};
use crate::command_parser::{
    has_negation_or_edit_intent, parse_open_bot_command_with_bots, parse_spoken_card_command,
};
use crate::config::AppConfig;
use crate::logger;
use crate::orca_cli::BotEntry;
use crate::wechat_contacts::{ContactBook, ContactMatch};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const APP_CMD_PREFIX: &str = "软件:";
pub const CONTACT_CMD_PREFIX: &str = "微信找:";
/// Canonical command for a contact request that matched nothing or more than one entry.
pub const CONTACT_REJECTED_CMD: &str = "微信找:?";
pub const CONTACT_REJECTED_HINT: &str = "未在微信常用联系人白名单中找到，已取消";

const APP_MAX_CHARS: usize = 8;
const CONTACT_MAX_CHARS: usize = 18;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

const DESKTOP_ID: &str = "desktop";
/// The only card states in which an app switch may be spoken.
pub const SWITCH_STATES: [&str; 5] = [
    "command_palette",
    "reading_orca_chat",
    "choosing_bot_to_open",
    READING_WECHAT,
    READING_BROWSER,
];
const VETO_CHARS: &[char] = &[
    '别', '不', '没', '甭', '勿', '未', '莫', '休', '否', '吗', '么', '呢',
];
const FILLERS: &[&str] = &["请帮我", "帮我", "给我", "我要", "我想", "请"];
const APP_VERBS: &[&str] = &["切换到", "打开", "切到", "切回", "换到", "切"];
/// What the streaming ASR tends to write for a clipped 「切」; only valid with a matching KWS hit.
const WEAK_VERBS: &[&str] = &["切换道", "接到", "接回", "接"];
const DESKTOP_VERBS: &[&str] = &["切换到", "回到", "切到", "切回", "显示", "切"];

const CONTACT_PREFIXES: &[&str] = &[
    "切换到微信找",
    "打开微信找",
    "切到微信找",
    "切微信找",
    "微信找",
    // First syllable clipped by the streaming ASR; the name must still match the whitelist exactly.
    "信找",
];
const CHAT_PREFIXES: &[&str] = &["切换到和", "打开和", "切到和", "开和"];
const CHAT_SUFFIXES: &[&str] = &["的聊天窗口", "的聊天窗", "的聊天"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppTarget {
    pub id: String,
    pub label: String,
    /// Spoken nouns that switch on their own when the full utterance matches.
    pub aliases: Vec<String>,
    /// Near-homophones the streaming ASR produces; these need a KWS hit on the same target.
    pub weak_aliases: Vec<String>,
    pub processes: Vec<String>,
    pub window_classes: Vec<String>,
    pub window_titles: Vec<String>,
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

impl AppTarget {
    fn builtin(id: &str, label: &str, aliases: &[&str], weak: &[&str], processes: &[&str]) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            aliases: strings(aliases),
            weak_aliases: strings(weak),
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
        &["威信", "微型", "卫星"],
        &["WeChat", "Weixin"],
    );
    wechat.window_classes = strings(&["WeChatMainWndForPC"]);
    wechat.window_titles = strings(&["微信", "WeChat", "Weixin"]);
    let mut orca = AppTarget::builtin(
        "orca",
        "欧卡",
        &["欧卡", "orca"],
        &["欧咖", "偶卡", "殴卡", "鸥卡", "呕卡", "殴", "欧"],
        &["Orca"],
    );
    orca.window_titles = strings(&["Orca"]);
    let mut wps = AppTarget::builtin(
        "wps",
        "WPS",
        &["文档", "wps"],
        &["文挡", "文当", "文的", "文道", "闻道", "wups"],
        &["wps", "et", "wpp"],
    );
    // A leading `*` matches the end of the title; helper windows (shadow, cloud disk) never match.
    wps.window_titles = strings(&["* - WPS Office", "WPS Office"]);
    vec![
        wechat,
        AppTarget::builtin(
            "browser",
            "浏览器",
            &["浏览器", "chrome", "谷歌浏览器"],
            &["流览器", "游览器", "流览气"],
            &["chrome", "msedge"],
        ),
        orca,
        wps,
        AppTarget::builtin("desktop", "桌面", &["桌面"], &[], &[]),
    ]
}

/// Lowercased, letters/digits/CJK only, so brackets, spaces and emoji never affect matching.
pub fn normalize_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchArbitration {
    /// Not ours: continue with the normal card arbitration.
    Pass,
    /// Recognised as our grammar but refused: nothing else may act on this utterance.
    Block,
    /// About our nouns but not understood: nothing may act on it except a second transcription.
    Unclear,
    Command(String, &'static str),
}

/// Targets plus contact whitelist, reloaded on every wake so edits need no restart.
#[derive(Debug, Clone)]
pub struct SwitchCatalog {
    pub targets: Vec<AppTarget>,
    pub contacts: ContactBook,
}

impl Default for SwitchCatalog {
    fn default() -> Self {
        Self {
            targets: builtin_targets(),
            contacts: ContactBook::default(),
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
        let mut norm = normalize_name(raw);
        for alias in self.targets.iter().flat_map(|t| &t.aliases) {
            let alias = normalize_name(alias);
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

    /// True when the text is a known mishearing of `verb + this target`.
    fn is_near_homophone(&self, nouns: &AppNouns, target: &AppTarget) -> bool {
        has_alias(&target.weak_aliases, nouns.app.as_deref())
            || has_alias(&target.weak_aliases, nouns.weak_app.as_deref())
            || has_alias(&target.aliases, nouns.weak_app.as_deref())
    }

    /// The single target whose known mishearing follows a strong app verb. Callers need other evidence.
    pub fn command_for_near_homophone(&self, text: &str) -> Option<String> {
        let nouns = app_nouns(text)?;
        let mut hits = self
            .targets
            .iter()
            .filter(|t| has_alias(&t.weak_aliases, nouns.app.as_deref()));
        let first = hits.next()?;
        hits.next()
            .is_none()
            .then(|| format!("{}{}", APP_CMD_PREFIX, first.id))
    }

    /// Maps a raw KWS label such as `打开微信` or `下一个标签` to its canonical command.
    pub fn command_for_kws(&self, label: &str) -> Option<String> {
        if let Some(cmd) = control_for_kws(label) {
            return Some(cmd);
        }
        self.match_app_phrase(label)
            .map(|t| format!("{}{}", APP_CMD_PREFIX, t.id))
    }

    pub fn target_by_id(&self, id: &str) -> Option<&AppTarget> {
        self.targets.iter().find(|t| t.id == id)
    }

    pub fn target_for_command(&self, cmd: &str) -> Option<&AppTarget> {
        self.target_by_id(cmd.strip_prefix(APP_CMD_PREFIX)?)
    }
}

pub fn is_app_command(kw: &str) -> bool {
    kw.starts_with(APP_CMD_PREFIX)
}

pub fn is_contact_command(kw: &str) -> bool {
    kw.starts_with(CONTACT_CMD_PREFIX)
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
            .filter(|a| normalize_name(a).chars().count() >= 2)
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
                t.weak_aliases.clear();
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
                weak_aliases: Vec::new(),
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
    weak_app: Option<String>,
    desktop: Option<String>,
}

fn has_alias(aliases: &[String], noun: Option<&str>) -> bool {
    noun.is_some_and(|n| aliases.iter().any(|a| normalize_name(a) == n))
}

pub fn strip_filler(norm: &str) -> &str {
    FILLERS
        .iter()
        .find_map(|f| norm.strip_prefix(f))
        .unwrap_or(norm)
}

pub fn strip_particle(s: &str) -> &str {
    s.strip_suffix(['吧', '啊', '呀']).unwrap_or(s)
}

/// 「别」/「不要」 said on its own: what follows after a short pause is probably still negated.
pub fn is_lone_negation(text: &str) -> bool {
    let norm = normalize_name(text);
    norm.chars().count() <= 3 && norm.contains(['别', '不', '没', '甭', '勿', '莫'])
}

pub fn starts_with_app_verb(text: &str) -> bool {
    let norm = normalize_name(text);
    let body = strip_filler(&norm);
    APP_VERBS.iter().any(|v| body.starts_with(v))
}

fn has_question_or_negation(raw: &str) -> bool {
    raw.contains(['?', '？']) || has_negation_or_edit_intent(raw)
}

fn app_nouns(text: &str) -> Option<AppNouns> {
    let norm = normalize_name(text);
    if norm.is_empty() || norm.chars().count() > APP_MAX_CHARS || has_question_or_negation(text) {
        return None;
    }
    let body = strip_particle(strip_filler(&norm));
    let after = |verbs: &[&str]| {
        verbs
            .iter()
            .find_map(|v| body.strip_prefix(v))
            .filter(|n| !n.is_empty())
            .map(str::to_string)
    };
    Some(AppNouns {
        app: after(APP_VERBS),
        weak_app: after(WEAK_VERBS),
        desktop: after(DESKTOP_VERBS),
    })
}

fn is_close_phrase(text: &str, state: &str) -> bool {
    parse_spoken_card_command(text, state).as_deref() == Some("关闭")
}

enum ContactPhrase {
    /// `微信找X` family: unmistakably ours.
    Explicit(String),
    /// `打开和X的聊天`: X may also be a bot.
    Chat(String),
    /// Mentions `微信找` but is negated, a question, too long or not anchored.
    Refused,
    NotOurs,
}

fn contact_phrase(text: &str) -> ContactPhrase {
    let norm = normalize_name(text);
    let clean = norm.chars().count() <= CONTACT_MAX_CHARS && !has_question_or_negation(text);
    let body = strip_filler(&norm);
    let rest = CONTACT_PREFIXES.iter().find_map(|p| body.strip_prefix(p));
    if rest.is_some() || norm.contains("微信找") {
        return match rest {
            Some(name) if clean => ContactPhrase::Explicit(name.to_string()),
            _ => ContactPhrase::Refused,
        };
    }
    if clean {
        let name = CHAT_PREFIXES
            .iter()
            .find_map(|p| body.strip_prefix(p))
            .and_then(|rest| {
                let rest = strip_particle(rest);
                CHAT_SUFFIXES.iter().find_map(|s| rest.strip_suffix(s))
            })
            .filter(|n| !n.is_empty());
        if let Some(n) = name {
            return ContactPhrase::Chat(n.to_string());
        }
    }
    ContactPhrase::NotOurs
}

fn lookup_spoken(book: &ContactBook, spoken: &str) -> ContactMatch {
    match book.lookup(spoken) {
        ContactMatch::NotFound => book.lookup(strip_particle(spoken)),
        hit => hit,
    }
}

/// Runs before the normal card arbitration, only on a tail-flushed full utterance.
pub fn arbitrate_switch(
    asr_text: &str,
    pending_app_kws: Option<&str>,
    state: &str,
    catalog: &SwitchCatalog,
    bots: &[BotEntry],
) -> SwitchArbitration {
    if !SWITCH_STATES.contains(&state) {
        return SwitchArbitration::Pass;
    }
    let contact_ok = allows_control(state);
    let rejected =
        || SwitchArbitration::Command(CONTACT_REJECTED_CMD.to_string(), "wechat_contact_rejected");
    let found = |i: usize| {
        SwitchArbitration::Command(format!("{}{}", CONTACT_CMD_PREFIX, i), "wechat_contact")
    };
    match contact_phrase(asr_text) {
        ContactPhrase::Refused => return SwitchArbitration::Block,
        ContactPhrase::Explicit(_) if !contact_ok => return SwitchArbitration::Block,
        ContactPhrase::Explicit(name) => {
            return match lookup_spoken(&catalog.contacts, &name) {
                ContactMatch::Unique(i) => found(i),
                _ => rejected(),
            }
        }
        ContactPhrase::Chat(name) if contact_ok => {
            return match lookup_spoken(&catalog.contacts, &name) {
                ContactMatch::Unique(i) => found(i),
                ContactMatch::Ambiguous => rejected(),
                ContactMatch::NotFound
                    if parse_open_bot_command_with_bots(&normalize_name(asr_text), bots)
                        .is_some() =>
                {
                    SwitchArbitration::Pass
                }
                ContactMatch::NotFound => rejected(),
            }
        }
        _ => {}
    }

    match arbitrate_control(asr_text, pending_app_kws, state, catalog, bots) {
        SwitchArbitration::Pass => {}
        ours => return ours,
    }
    if catalog.is_vetoed(asr_text) {
        // In the app bars any negated sentence is inert; only a close may still come out of it.
        let words = normalize_name(asr_text).chars().count() > 1;
        return if words && is_app_reading_state(state) && !is_close_phrase(asr_text, state) {
            SwitchArbitration::Block
        } else {
            SwitchArbitration::Pass
        };
    }
    let nouns = match app_nouns(asr_text) {
        Some(n) => n,
        None => return SwitchArbitration::Pass,
    };
    if let Some(noun) = &nouns.app {
        if bots.iter().any(|b| normalize_name(&b.name) == *noun) {
            return SwitchArbitration::Pass;
        }
    }
    if let Some(t) = catalog.match_noun(&nouns) {
        return SwitchArbitration::Command(format!("{}{}", APP_CMD_PREFIX, t.id), "streaming_asr");
    }
    if let Some(kws) = pending_app_kws {
        if let Some(t) = catalog.target_for_command(kws) {
            if catalog.is_near_homophone(&nouns, t) {
                return SwitchArbitration::Command(kws.to_string(), "kws_app_tail_verified");
            }
        }
    }
    SwitchArbitration::Pass
}
