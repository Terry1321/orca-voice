//! Tools for the WeChat window. Writing always goes through a preview card, sending always through a
//! person saying all of 「确认发送」 or 「确定发送」 (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §四).
pub mod contacts;

use super::orca::cards::{is_clean_affirmative_confirm_send, is_close_phrase, is_continue_phrase};
use super::phrases::{after_any, direction, direction_label, loose_number, numbered_item};
use super::windows_desktop::{list_direction, DIRECTIONS};
use super::{
    has_question_or_negation, DesktopStep, ScreenContext, DESK, PALETTE, PREVIEW_DRAFT, READING_BROWSER, READING_ORCA,
    READING_SCREEN, READING_WECHAT,
};
use crate::host::tool::{ArgKind, ArgSpec, RiskTier, ToolCall, ToolSpec};
use crate::host::{normalize, strip_filler, strip_particle, AppPlugin, Route, Said, Verdict};
use crate::session::control::{COMPOSE_CMD_PREFIX, CONTACT_CMD_PREFIX, WECHAT_CMD_PREFIX};
use contacts::{ContactBook, ContactMatch};

pub const CONTACT_REJECTED_HINT: &str = "未在微信常用联系人白名单中找到，已取消";
/// Rows of the chat list that can be on screen at once.
pub const MAX_ROW: usize = 12;
pub const MAX_DRAFT_CHARS: usize = 2000;
const CONTACT_MAX_CHARS: usize = 18;

const L0: RiskTier = RiskTier::L0Reversible;
const DIRECTION: ArgSpec = ArgSpec::new("direction", "方向", DIRECTIONS);
const CONFIRM: &str = "wechat_dictate_and_send";

const TOOLS: &[ToolSpec] = &[
    ToolSpec::new("wechat_list_scroll", "滚动微信左侧的聊天列表", L0, &[DIRECTION], DESK).only_looks().leads().follows(),
    ToolSpec::new(
        "wechat_open_visible_row",
        "打开微信列表里当前从上往下数的第几个聊天",
        L0,
        &[ArgSpec::new("row", "第几行", ArgKind::Number { min: 1, max: MAX_ROW as u8 })],
        &[READING_WECHAT],
    )
    .follows(),
    ToolSpec::new(
        "wechat_open_contact",
        "打开与白名单联系人或群的微信聊天",
        L0,
        &[ArgSpec::new("name", "联系人或群的名字", ArgKind::Line { max: 64 })],
        DESK,
    ),
    ToolSpec::new("wechat_chat_scroll", "滚动微信右侧的聊天内容", L0, &[DIRECTION], DESK).only_looks().follows(),
    ToolSpec::new("wechat_focus_input", "把光标放进微信输入框，不输入任何内容", L0, &[], DESK).follows(),
    ToolSpec::new(
        CONFIRM,
        "准备一条微信消息：只打开预览卡，由用户核对后自己确认。没有正文时先听写",
        RiskTier::L1WriteInput,
        &[ArgSpec::new("draft", "消息正文，只能取自用户原话", ArgKind::Message { max: MAX_DRAFT_CHARS }).optional()],
        &[READING_WECHAT],
    )
    .confirmed_via(CONFIRM),
    ToolSpec::new("wechat_fill_draft", "把预览的正文填入微信输入框，不发送", RiskTier::L1WriteInput, &[], &[PREVIEW_DRAFT]),
    ToolSpec::new(
        "wechat_send_draft",
        "把预览的正文发送到微信",
        RiskTier::L2ExternalSend,
        &[],
        &[PREVIEW_DRAFT],
    )
    .confirmed_via(CONFIRM),
];

const CONTACT_PREFIXES: &[&str] = &["切换到微信找", "打开微信找", "切到微信找", "切微信找", "微信找", "信找"];
const CHAT_PREFIXES: &[&str] = &["切换到和", "打开和", "切到和", "开和"];
const CHAT_SUFFIXES: &[&str] = &["的聊天窗口", "的聊天窗", "的聊天"];
const REPLY_HEADS: &[&str] = &[
    "回复他说", "回复她说", "回复它说", "回复对方说", "回复一下说", "回复说", "回他说", "回她说", "跟他说", "跟她说",
    "给他发消息说", "给她发消息说", "发消息说", "告诉他说", "告诉她说", "告诉他", "告诉她", "回复他", "回复她", "回复",
];
const COMPOSE: &[&str] = &[
    "语音输入", "帮我打字", "打字", "回复", "回复一下", "回复他", "回复她", "发消息", "发个消息", "给他发消息", "给她发消息", "给他发个消息", "给她发个消息",
    "说话", "开始说话", "写消息", "写回复",
    "开始语音输入", "我来说话", "我来说", "开始打字", "打字输入", "语音回复",
];
const FILL: &[&str] = &[
    "填入", "仅填入", "只填入", "填进去", "填入输入框", "填到输入框", "放输入框", "放到输入框", "放进输入框", "放到输入框里", "放进输入框里", "填到输入框里",
];
const FOCUS_NAMED: &[&str] = &[
    "微信输入框", "微信的输入框", "微信聊天输入框", "聚焦微信输入框", "聚焦到微信输入框", "点微信输入框", "点击微信输入框",
    "点一下微信输入框", "切到微信输入框", "打开微信输入框", "微信聚焦输入框", "微信点输入框",
];
const FOCUS_BARE: &[&str] = &["聚焦输入框", "聚焦到输入框", "点输入框", "点击输入框", "点一下输入框"];
const FOCUS_IN_BAR: &[&str] = &["输入框", "准备打字", "聊天输入框"];

enum ContactPhrase {
    /// 「微信找 X」: unmistakably ours.
    Explicit(String),
    /// 「打开和 X 的聊天」: X may also be a bot.
    Chat(String),
    Refused,
    NotOurs,
}

fn contact_phrase(said: &Said) -> ContactPhrase {
    let clean = said.norm.chars().count() <= CONTACT_MAX_CHARS && !has_question_or_negation(&said.raw);
    let body = strip_filler(&said.norm);
    let rest = CONTACT_PREFIXES.iter().find_map(|p| body.strip_prefix(p));
    if rest.is_some() || said.norm.contains("微信找") {
        return match rest {
            Some(name) if clean => ContactPhrase::Explicit(name.to_string()),
            _ => ContactPhrase::Refused,
        };
    }
    let name = CHAT_PREFIXES.iter().find_map(|p| body.strip_prefix(p)).and_then(|rest| {
        let rest = strip_particle(rest);
        CHAT_SUFFIXES.iter().find_map(|s| rest.strip_suffix(s))
    });
    match name.filter(|n| clean && !n.is_empty()) {
        Some(n) => ContactPhrase::Chat(n.to_string()),
        None => ContactPhrase::NotOurs,
    }
}

fn lookup(book: &ContactBook, spoken: &str) -> ContactMatch {
    match book.lookup(spoken) {
        ContactMatch::NotFound => {}
        hit => return hit,
    }
    let spoken = strip_particle(spoken);
    // Nobody is called 账 or 帐; the surname 张 is written that way at times.
    match spoken.strip_prefix(['账', '帐']) {
        Some(rest) => book.lookup(&format!("张{rest}")),
        None => book.lookup(spoken),
    }
}

fn contact(said: &Said, ctx: &ScreenContext) -> Verdict {
    let (name, may_be_bot) = match contact_phrase(said) {
        ContactPhrase::Refused => return Verdict::Refused,
        ContactPhrase::NotOurs => return Verdict::NotMine,
        ContactPhrase::Explicit(name) => (name, false),
        ContactPhrase::Chat(name) => (name, true),
    };
    if !ctx.allows_desktop() {
        return if may_be_bot { Verdict::NotMine } else { Verdict::Refused };
    }
    match lookup(&ctx.catalog.contacts, &name) {
        ContactMatch::Unique(i) => match ctx.catalog.contacts.get(i) {
            Some(c) => ToolCall::new("wechat_open_contact").with("name", c.wechat_name.as_str()).into(),
            None => Verdict::Refused,
        },
        ContactMatch::NotFound if may_be_bot && super::orca::cards::opens_a_bot(&said.norm, ctx.bots) => Verdict::NotMine,
        _ => Verdict::Hint(CONTACT_REJECTED_HINT.to_string()),
    }
}

/// 「微信往下滚」. A lone 「微信上」 is more likely a clipped sentence.
fn chat_direction(body: &str) -> Option<&'static str> {
    let rest = body.strip_prefix("切到微信").or_else(|| body.strip_prefix("微信"))?;
    let rest = ["聊天记录", "聊天"].iter().find_map(|p| rest.strip_prefix(p)).unwrap_or(rest);
    direction(rest).filter(|_| rest.chars().count() >= 2)
}

/// The card that shows a message before it goes out. Nothing else is understood there.
fn on_draft_card(said: &Said) -> Verdict {
    let body = said.body.as_str();
    if is_clean_affirmative_confirm_send(&said.raw) {
        return ToolCall::new("wechat_send_draft").into();
    }
    if FILL.contains(&body) {
        return ToolCall::new("wechat_fill_draft").into();
    }
    if matches!(body, "重说" | "重新说" | "重录") {
        return Verdict::Reply("重说");
    }
    if is_continue_phrase(body) {
        return Verdict::Reply("继续说");
    }
    if is_close_phrase(&said.norm) { Verdict::Reply("关闭") } else { Verdict::Unclear }
}

pub struct WeChatPlugin;

impl WeChatPlugin {
    fn command(said: &Said, ctx: &ScreenContext) -> Option<ToolCall> {
        let (body, state) = (said.body.as_str(), ctx.state);
        if FOCUS_NAMED.contains(&body)
            || (FOCUS_BARE.contains(&body) && !matches!(state, READING_BROWSER | READING_SCREEN))
            || (FOCUS_IN_BAR.contains(&body) && state == READING_WECHAT)
        {
            return Some(ToolCall::new("wechat_focus_input"));
        }
        if matches!(state, PALETTE | READING_ORCA | READING_WECHAT) || body.starts_with("微信") {
            if let Some(d) = list_direction(body.strip_prefix("微信").unwrap_or(body)) {
                return Some(ToolCall::new("wechat_list_scroll").with("direction", d));
            }
        }
        if let Some(d) = chat_direction(body) {
            return Some(ToolCall::new("wechat_chat_scroll").with("direction", d));
        }
        if state != READING_WECHAT {
            return None;
        }
        if let Some(n) = numbered_item(body).or_else(|| loose_number(body)).filter(|n| (1..=MAX_ROW).contains(n)) {
            return Some(ToolCall::new("wechat_open_visible_row").with("row", n));
        }
        COMPOSE.contains(&body).then(|| ToolCall::new(CONFIRM))
    }
}

impl AppPlugin for WeChatPlugin {
    fn tools(&self) -> &'static [ToolSpec] {
        TOOLS
    }

    fn understand(&self, said: &Said, ctx: &ScreenContext, step: bool) -> Verdict {
        if ctx.state == PREVIEW_DRAFT {
            return on_draft_card(said);
        }
        match contact(said, ctx) {
            Verdict::NotMine => {}
            ours => return ours,
        }
        if !ctx.allows_desktop() {
            return Verdict::NotMine;
        }
        let vetoed = ctx.is_vetoed(&said.raw);
        if let Some(call) = Self::command(said, ctx).filter(|_| !vetoed) {
            return call.into();
        }
        if ctx.state == READING_WECHAT && !step {
            // 「不」 and 「吗」 are ordinary words of a message, so there is no veto here.
            if let Some(text) = after_any(&said.raw, REPLY_HEADS).filter(|t| t.contains(char::is_alphanumeric)) {
                let content = normalize(text);
                let remark = ["不了", "了吗", "了没"].iter().any(|r| content.starts_with(r));
                let fits = text.chars().count() <= MAX_DRAFT_CHARS;
                return if remark || !fits { Verdict::Refused } else { ToolCall::new(CONFIRM).with("draft", text).into() };
            }
        }
        let scrolls = ["滚", "翻", "底", "顶", "页", "往上", "往下", "向上", "向下"];
        let about_scrolling = scrolls.iter().any(|w| said.norm.contains(w)) && ctx.mentions(&said.norm, &["微信", "列表"]);
        match about_scrolling || ctx.mentions(&said.norm, &["输入框", "语音输入"]) {
            true if vetoed => Verdict::Refused,
            true => Verdict::Unclear,
            false => Verdict::NotMine,
        }
    }

    fn route(&self, call: &ToolCall, ctx: &ScreenContext, alone: bool) -> Route {
        let session = |command: String| Route::Session(command);
        match call.tool.as_str() {
            "wechat_open_contact" => match lookup(&ctx.catalog.contacts, call.text("name")) {
                ContactMatch::Unique(i) => session(format!("{CONTACT_CMD_PREFIX}{i}")),
                _ => Route::Hint(CONTACT_REJECTED_HINT.to_string()),
            },
            "wechat_chat_scroll" if alone => session(format!("{WECHAT_CMD_PREFIX}{}", call.text("direction"))),
            "wechat_focus_input" if alone => session(format!("{WECHAT_CMD_PREFIX}focus")),
            CONFIRM => session(format!("{COMPOSE_CMD_PREFIX}{}", call.text("draft"))),
            "wechat_fill_draft" => session("填入".to_string()),
            "wechat_send_draft" => session("确认发送".to_string()),
            "wechat_open_visible_row" => Route::Desktop(DesktopStep::new(&call.tool, call.number("row").to_string())),
            _ => Route::Desktop(DesktopStep::new(&call.tool, call.text("direction"))),
        }
    }

    fn state_after(&self, _call: &ToolCall) -> Option<&'static str> {
        Some(READING_WECHAT)
    }

    fn describe(&self, call: &ToolCall) -> String {
        match call.tool.as_str() {
            "wechat_list_scroll" => format!("微信列表{}", direction_label(call.text("direction"))),
            "wechat_open_visible_row" => format!("打开第 {} 个聊天", call.number("row")),
            "wechat_open_contact" => "打开微信聊天".to_string(),
            "wechat_chat_scroll" => format!("微信{}", direction_label(call.text("direction"))),
            "wechat_focus_input" => "聚焦微信输入框".to_string(),
            "wechat_fill_draft" => "填入微信输入框".to_string(),
            "wechat_send_draft" => "发送到微信".to_string(),
            _ => "核对微信收件人".to_string(),
        }
    }
}
