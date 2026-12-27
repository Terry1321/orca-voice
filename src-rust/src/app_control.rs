//! v6.3.1 browser tab and WeChat window control grammar
//! (docs/V631_BROWSER_TAB_AND_WECHAT_CONTROL_CONTRACT.md §一, §三). Pure text logic.
use crate::app_switch::{
    normalize_name, strip_filler, strip_particle, SwitchArbitration, SwitchCatalog,
};
use crate::command_parser::{is_scroll_command, parse_spoken_card_command};
use crate::orca_cli::BotEntry;

pub const TAB_CMD_PREFIX: &str = "标签:";
pub const WECHAT_CMD_PREFIX: &str = "微信操作:";
pub const FOCUS_CMD: &str = "微信操作:focus";
const TOP_CMD: &str = "微信操作:top";
const BOTTOM_CMD: &str = "微信操作:bottom";
pub const READING_WECHAT: &str = "reading_wechat";
pub const READING_BROWSER: &str = "reading_browser";

const MAX_CHARS: usize = 12;
const TAB_VERBS: &[&str] = &[
    "切换到", "切到", "切回", "换到", "跳到", "打开", "切换", "切",
    // What the recognisers write for a clipped 「切」 or 「打开」; the rest must still match exactly.
    "切换道", "接到", "接", "开",
];
const DIGITS: &[(char, u8)] = &[
    ('一', 1), ('二', 2), ('三', 3), ('四', 4), ('五', 5), ('六', 6), ('七', 7), ('八', 8),
    ('1', 1), ('2', 2), ('3', 3), ('4', 4), ('5', 5), ('6', 6), ('7', 7), ('8', 8),
];
/// Mishearings measured on synthetic audio. They count only when a second
/// source (keyword hit or second transcription) names the same command. Pairs of heard and meant.
const WEAK: &[(&str, &str)] = &[
    ("标前", "标签"), ("标千", "标签"), ("标钱", "标签"), ("表签", "标签"),
    ("下各", "下个"), ("上各", "上个"), ("天下个", "切下个"),
    ("数入况", "输入框"), ("输入况", "输入框"), ("输入款", "输入框"), ("收入款", "输入框"), ("书入框", "输入框"),
    ("据教书输", "聚焦输"), ("据交输", "聚焦输"), ("剧交输", "聚焦输"), ("聚交输", "聚焦输"),
    ("网上", "往上"), ("网下", "往下"), ("往上关", "往上滚"), ("往下关", "往下滚"),
];

/// Which app the compact bar is operating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppReadingMode {
    WeChat,
    Browser,
}

impl AppReadingMode {
    pub fn state_str(self) -> &'static str {
        match self {
            Self::WeChat => READING_WECHAT,
            Self::Browser => READING_BROWSER,
        }
    }

    pub fn target_id(self) -> &'static str {
        match self {
            Self::WeChat => "wechat",
            Self::Browser => "browser",
        }
    }

    pub fn for_target(id: &str) -> Option<Self> {
        [Self::WeChat, Self::Browser]
            .into_iter()
            .find(|m| m.target_id() == id)
    }
}

pub fn is_control_command(kw: &str) -> bool {
    kw.starts_with(TAB_CMD_PREFIX) || kw.starts_with(WECHAT_CMD_PREFIX)
}

pub fn is_app_reading_state(state: &str) -> bool {
    matches!(state, READING_WECHAT | READING_BROWSER)
}

/// Card states in which tab and WeChat commands may be spoken.
pub fn allows_control(state: &str) -> bool {
    matches!(state, "command_palette" | "reading_orca_chat") || is_app_reading_state(state)
}

/// The app a control command operates, and the action name sent to the UI.
pub fn control_target(kw: &str) -> Option<(AppReadingMode, &str)> {
    if let Some(action) = kw.strip_prefix(TAB_CMD_PREFIX) {
        return Some((AppReadingMode::Browser, action));
    }
    kw.strip_prefix(WECHAT_CMD_PREFIX)
        .map(|action| (AppReadingMode::WeChat, action))
}

pub fn scroll_direction(kw: &str) -> Option<&'static str> {
    match kw {
        "往上滚" | "往上翻" => Some("up"),
        "往下滚" | "往下翻" => Some("down"),
        "滚到顶部" => Some("top"),
        "滚到底部" => Some("bottom"),
        _ => None,
    }
}

fn tab_command(body: &str) -> Option<String> {
    let body = TAB_VERBS
        .iter()
        .find_map(|v| body.strip_prefix(v))
        .unwrap_or(body);
    let which = body.strip_suffix('页').unwrap_or(body).strip_suffix("标签")?;
    let action = match which {
        "下一个" | "下个" | "下一" | "右边" | "右边的" | "右边一个" | "后一个" => "next".to_string(),
        "上一个" | "上个" | "上一" | "左边" | "左边的" | "左边一个" | "前一个" => "prev".to_string(),
        "最后一个" | "最后的" | "最后" | "最后一" => "last".to_string(),
        _ => {
            let digit = which
                .strip_prefix('第')
                .map(|n| n.strip_suffix('个').unwrap_or(n))
                .or_else(|| which.strip_suffix('号'))?;
            let mut chars = digit.chars();
            let (c, rest) = (chars.next()?, chars.next());
            let n = DIGITS.iter().find(|(d, _)| *d == c && rest.is_none())?.1;
            n.to_string()
        }
    };
    Some(format!("{TAB_CMD_PREFIX}{action}"))
}

fn focus_command(body: &str, state: &str) -> Option<String> {
    let named = matches!(
        body,
        "微信输入框"
            | "微信的输入框"
            | "微信聊天输入框"
            | "聚焦微信输入框"
            | "聚焦到微信输入框"
            | "点微信输入框"
            | "点击微信输入框"
            | "点一下微信输入框"
            | "切到微信输入框"
            | "打开微信输入框"
            | "微信聚焦输入框"
            | "微信点输入框"
    );
    // Without the app name the phrase points at whatever the user is looking at.
    let bare = state != READING_BROWSER
        && matches!(body, "聚焦输入框" | "聚焦到输入框" | "点输入框" | "点击输入框" | "点一下输入框");
    let in_bar = state == READING_WECHAT && matches!(body, "输入框" | "准备打字" | "聊天输入框");
    (named || bare || in_bar).then(|| FOCUS_CMD.to_string())
}

fn wechat_scroll_command(body: &str) -> Option<String> {
    let rest = body
        .strip_prefix("切到微信")
        .or_else(|| body.strip_prefix("微信"))?;
    let rest = ["聊天记录", "聊天"]
        .iter()
        .find_map(|p| rest.strip_prefix(p))
        .unwrap_or(rest);
    // 「微信上」/「微信下」 is more likely a clipped sentence than a command.
    if rest.chars().count() < 2 {
        return None;
    }
    let scroll = parse_spoken_card_command(rest, "reading_orca_chat").filter(|c| is_scroll_command(c))?;
    scroll_direction(&scroll).map(|d| format!("{WECHAT_CMD_PREFIX}{d}"))
}

fn parse(norm: &str, state: &str) -> Option<String> {
    if norm.is_empty() || norm.chars().count() > MAX_CHARS {
        return None;
    }
    let body = strip_particle(strip_filler(norm));
    tab_command(body)
        .or_else(|| focus_command(body, state))
        .or_else(|| wechat_scroll_command(body))
}

/// Known mishearings replaced by what was said; `None` when there are none.
fn unweaken(norm: &str) -> Option<String> {
    let out = WEAK
        .iter()
        .fold(norm.to_string(), |text, (heard, meant)| text.replace(heard, meant));
    (out != norm).then_some(out)
}

/// 「标签」 itself was read, only the short direction word in front was garbled (「又敢标签」), and nothing
/// in the text speaks against the direction the keyword spotter heard. Numbers are never guessed.
fn supports_step(norm: &str, kws: &str) -> bool {
    let against = match kws.strip_prefix(TAB_CMD_PREFIX) {
        Some("next") => ['上', '左', '前'],
        Some("prev") => ['下', '右', '后'],
        _ => return false,
    };
    norm.strip_suffix("标签").is_some_and(|head| {
        head.chars().count() <= 4
            && !head.contains(against)
            && !head.contains(['第', '号', '最', '新', '关', '二', '三', '四', '五', '六', '七', '八', '九', '十'])
    })
}

/// In an app bar: same correction as above for the bare 「到顶部」.
pub fn correct_bar_scroll(cmd: &str, kws: Option<&str>, state: &str) -> Option<&'static str> {
    (is_app_reading_state(state) && cmd == "滚到底部" && kws == Some("滚到顶部")).then_some("滚到顶部")
}

/// The utterance is about our nouns, so no other command may be guessed from it.
pub fn mentions_control(norm: &str, bots: &[BotEntry]) -> bool {
    let norm = &unweaken(norm).unwrap_or_else(|| norm.to_string());
    has_our_nouns(norm) && without_bot_name(norm, bots).is_none()
}

fn has_our_nouns(norm: &str) -> bool {
    let scrolls = ["滚", "翻", "底", "顶", "页", "往上", "往下", "向上", "向下"];
    norm.contains("标签")
        || norm.contains("输入框")
        || (norm.contains("微信") && scrolls.iter().any(|w| norm.contains(w)))
}

/// What is left of the sentence when our nouns came only from the full name of a bot, such as 「微信翻译」.
/// `None` when they did not, or when a number is left over that could select another bot.
fn without_bot_name(norm: &str, bots: &[BotEntry]) -> Option<String> {
    bots.iter()
        .map(|b| normalize_name(&b.name))
        .filter(|name| has_our_nouns(name) && norm.contains(name.as_str()))
        .map(|name| norm.replacen(&name, "", 1))
        .find(|rest| !has_our_nouns(rest) && !rest.contains(['第', '号']))
}

/// 「打开微信翻译」, or just the name: the bot is meant, as before v6.3.1, whatever else the words could say.
fn opens_named_bot(norm: &str, state: &str, bots: &[BotEntry]) -> bool {
    const VERBS: &[&str] = &["", "打开", "切到", "切换到", "切换道", "跳到", "跳转到", "换到", "换成", "看看", "查看", "进入"];
    !is_app_reading_state(state)
        && without_bot_name(norm, bots).is_some_and(|rest| VERBS.contains(&strip_particle(strip_filler(&rest))))
}

/// Maps a KWS label such as `第一个标签` to its canonical command.
pub fn control_for_kws(label: &str) -> Option<String> {
    parse(&normalize_name(label), READING_WECHAT)
}

/// A mishearing that yields a command once a second source agrees.
pub fn control_for_near_homophone(text: &str, state: &str) -> Option<String> {
    unweaken(&normalize_name(text)).and_then(|t| parse(&t, state))
}

/// Runs on a complete utterance, before anything else may interpret it.
pub fn arbitrate_control(
    text: &str,
    kws: Option<&str>,
    state: &str,
    catalog: &SwitchCatalog,
    bots: &[BotEntry],
) -> SwitchArbitration {
    let norm = normalize_name(text);
    if opens_named_bot(&norm, state, bots) {
        return SwitchArbitration::Pass;
    }
    let kws = kws.filter(|k| is_control_command(k));
    if allows_control(state) && !catalog.is_vetoed(text) {
        if let Some(cmd) = parse(&norm, state) {
            return match kws {
                // The streaming model writes 「底部」 for a spoken 「顶部」; the spotter tells them apart.
                Some(top) if top == TOP_CMD && cmd == BOTTOM_CMD => {
                    SwitchArbitration::Command(top.to_string(), "kws_top_over_bottom")
                }
                _ => SwitchArbitration::Command(cmd, "streaming_asr"),
            };
        }
        let agreed = kws.filter(|k| {
            control_for_near_homophone(text, state).as_deref() == Some(*k) || supports_step(&norm, k)
        });
        if let Some(kws) = agreed {
            return SwitchArbitration::Command(kws.to_string(), "kws_control_tail_verified");
        }
    }
    match kws.is_some() || mentions_control(&norm, bots) {
        true if catalog.is_vetoed(text) => SwitchArbitration::Block,
        true => SwitchArbitration::Unclear,
        false => SwitchArbitration::Pass,
    }
}
