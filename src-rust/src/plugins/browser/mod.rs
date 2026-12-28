//! Tools for the browser window: tabs, addresses, the user's own bookmarks, web search.
pub mod bookmarks;
pub mod sites;

use super::windows_desktop::MAX_NUMBER;
use super::phrases::{after_any, is_remark, number};
use super::{Choice, DesktopStep, ScreenContext, DESK, READING_BROWSER, READING_WECHAT};
use crate::host::tool::{ArgKind, ArgSpec, RiskTier, ToolCall, ToolSpec};
use crate::host::{normalize, AppPlugin, Route, Said, Verdict};
use crate::session::control::{SEARCH_BY_VOICE_CMD, TAB_CMD_PREFIX};
use bookmarks::Found;

const L0: RiskTier = RiskTier::L0Reversible;
const MAX_QUERY_CHARS: usize = 60;
const QUERY: ArgKind = ArgKind::Line { max: MAX_QUERY_CHARS };

const TOOLS: &[ToolSpec] = &[
    ToolSpec::new(
        "switch_tab",
        "切换浏览器标签：下一个、上一个、最后一个或第几个",
        L0,
        &[ArgSpec::new("to", "哪个标签", ArgKind::Choice(&["next", "prev", "last", "1", "2", "3", "4", "5", "6", "7", "8"]))],
        DESK,
    )
    .leads()
    .follows(),
    ToolSpec::new("new_tab", "打开一个空白的新标签页", L0, &[], DESK).follows(),
    ToolSpec::new(
        "open_url",
        "在新标签页打开一个网站",
        L0,
        &[ArgSpec::new("site", "常见网站的名字或网址", QUERY)],
        DESK,
    )
    .follows(),
    ToolSpec::new(
        "open_bookmark",
        "打开用户浏览器收藏夹里的一条收藏",
        L0,
        &[ArgSpec::new("query", "收藏的标题或其中的词", QUERY)],
        DESK,
    )
    .follows(),
    ToolSpec::new("search_web", "在新标签页搜索", L0, &[ArgSpec::new("query", "搜索内容", QUERY)], DESK).follows(),
    // Closing can be undone, but only the user knows which tab is no longer needed.
    ToolSpec::new(
        "close_tab",
        "关闭浏览器里当前或某个编号的标签",
        L0,
        &[ArgSpec::new("number", "标签编号；不填就是当前标签", ArgKind::Number { min: 1, max: MAX_NUMBER as u8 }).optional()],
        &[READING_BROWSER],
    )
    .by_user_only(),
    ToolSpec::new("restore_tab", "重新打开刚关闭的标签", L0, &[], &[READING_BROWSER]),
    ToolSpec::new("voice_search", "先听写搜索内容，再搜索", L0, &[], DESK),
];

const TAB_VERBS: &[&str] = &["切换到", "切到", "切回", "换到", "跳到", "打开", "切换", "切", "切换道", "接到", "接", "开"];
const NEW_TAB: &[&str] = &[
    "新标签页", "新标签", "新建标签", "新建标签页", "新建一个标签", "新建一个标签页", "新开标签", "新开标签页", "新开一个标签",
    "新开一个标签页", "开新标签", "开新标签页", "开个新标签", "开个新标签页", "开一个新标签", "开一个新标签页", "打开新标签",
    "打开新标签页", "打开一个新标签", "打开一个新标签页",
];
/// These name the web, so they work on every card. The bare ones could belong to a message in WeChat.
const SEARCH_NAMED: &[&str] = &[
    "在浏览器里搜索", "在浏览器里搜", "在浏览器搜索", "在浏览器搜", "用浏览器搜索", "用浏览器搜", "浏览器搜索一下", "浏览器搜索",
    "浏览器搜一下", "浏览器搜", "百度一下", "百度搜索", "百度搜一下", "百度搜", "用百度搜索", "用百度搜一下", "用百度搜", "网上搜索", "网上搜一下", "网上搜", "上网搜索", "上网搜",
];
const SEARCH_BARE: &[&str] = &["搜索一下", "搜索", "搜一下", "搜搜", "搜"];
const URL_HEADS: &[&str] = &["打开网址", "打开网站", "访问网址", "访问网站"];
const BOOKMARK_HEADS: &[&str] = &[
    "打开收藏夹里的", "打开收藏夹的", "打开收藏夹", "打开书签里的", "打开书签", "收藏夹里的", "收藏夹", "书签",
];
const ADDRESS: &[&str] = &["地址栏", "聚焦地址栏", "点地址栏", "点一下地址栏", "打开地址栏", "切到地址栏"];
const NOUNS: &[&str] = &["标签", "收藏夹", "书签", "网址", "地址栏", "语音搜索", "搜索", "搜一下", "百度"];

fn tab(body: &str) -> Option<String> {
    let body = TAB_VERBS.iter().find_map(|v| body.strip_prefix(v)).unwrap_or(body);
    let which = body.strip_suffix('页').unwrap_or(body).strip_suffix("标签")?;
    Some(match which {
        "下一个" | "下个" | "下一" | "右边" | "右边的" | "右边一个" | "后一个" => "next".to_string(),
        "上一个" | "上个" | "上一" | "左边" | "左边的" | "左边一个" | "前一个" => "prev".to_string(),
        "最后一个" | "最后的" | "最后" | "最后一" => "last".to_string(),
        _ => {
            let nth = which.strip_prefix('第').map(|n| n.strip_suffix('个').unwrap_or(n));
            let n = number(nth.or_else(|| which.strip_suffix('号'))?).filter(|n| (1..=8).contains(n))?;
            n.to_string()
        }
    })
}

const CLOSE_CURRENT: &[&str] = &[
    "关闭当前标签", "关闭当前标签页", "关掉当前标签", "关掉当前标签页", "关闭这个标签", "关闭这个标签页", "关掉这个标签", "关掉这个标签页", "关闭当前页",
    "关掉当前页", "关闭当前页面", "关闭这一页", "关掉这一页", "关闭本页", "关闭当前网页", "关闭这个网页", "关掉这个网页",
];
const RESTORE_TAB: &[&str] = &[
    "恢复标签", "恢复标签页", "撤销关闭", "撤销关闭标签", "恢复关闭的标签", "恢复关闭的标签页", "恢复刚才的标签", "恢复刚关闭的标签", "重新打开标签",
    "重新打开关闭的标签", "恢复刚才关闭的标签",
];

/// 「关闭第三个」, 「关掉第三个标签」, 「关闭窗口 3」. The number has to be marked as one: 「关一个」 is not.
fn tab_to_close(body: &str) -> Option<usize> {
    let rest = ["关闭", "关掉", "关上", "关了", "关"].iter().find_map(|v| body.strip_prefix(v))?;
    let named = ["标签页", "标签", "窗口"].iter().find_map(|n| rest.strip_prefix(n));
    let rest = named.unwrap_or(rest);
    let nth = rest.strip_prefix('第');
    let core = nth.unwrap_or(rest);
    let core = ["标签页", "标签", "窗口"].iter().find_map(|n| core.strip_suffix(n)).unwrap_or(core);
    if named.is_none() && nth.is_none() && !core.ends_with('号') {
        return None;
    }
    number(core.strip_suffix(['个', '号']).unwrap_or(core)).filter(|n| (1..=MAX_NUMBER).contains(n))
}

/// A complete phrase without free text.
fn plain(body: &str, ctx: &ScreenContext) -> Option<ToolCall> {
    if NEW_TAB.contains(&body) {
        return Some(ToolCall::new("new_tab"));
    }
    if let Some(to) = tab(body) {
        return Some(ToolCall::new("switch_tab").with("to", to));
    }
    let here = ctx.state == READING_BROWSER;
    if here {
        if CLOSE_CURRENT.contains(&body) {
            return Some(ToolCall::new("close_tab"));
        }
        if let Some(n) = tab_to_close(body) {
            return Some(ToolCall::new("close_tab").with("number", n));
        }
        if RESTORE_TAB.contains(&body) {
            return Some(ToolCall::new("restore_tab"));
        }
    }
    if matches!(body, "语音搜索" | "用语音搜索" | "开始语音搜索") || (here && SEARCH_BARE.contains(&body)) {
        return Some(ToolCall::new("voice_search"));
    }
    (here && ADDRESS.contains(&body)).then(|| ToolCall::new("focus_input"))
}

/// A command head followed by free text. 「不」 may be part of the text, so there is no veto here.
fn with_text(said: &Said, ctx: &ScreenContext) -> Option<Verdict> {
    let checked = |tool: &str, arg: &str, text: &str| {
        let fits = !text.trim().is_empty() && text.chars().count() <= MAX_QUERY_CHARS;
        if fits && !is_remark(text) { ToolCall::new(tool).with(arg, text).into() } else { Verdict::Refused }
    };
    if let Some(site) = after_any(&said.raw, URL_HEADS) {
        return Some(checked("open_url", "site", site));
    }
    if let Some(name) = after_any(&said.raw, BOOKMARK_HEADS) {
        return Some(match name {
            "" => Verdict::Hint("请说「打开收藏夹里的…」加名字".to_string()),
            name => checked("open_bookmark", "query", name),
        });
    }
    let query = after_any(&said.raw, SEARCH_NAMED)
        .or_else(|| after_any(&said.raw, SEARCH_BARE).filter(|_| ctx.state != READING_WECHAT))
        .filter(|q| normalize(q).chars().count() >= 2)?;
    Some(checked("search_web", "query", &super::mishearings::repair_query(query)))
}

/// 「打开 X」: a site by its exact name anywhere, or one of the user's bookmarks in the browser bar.
fn open_something(said: &Said, ctx: &ScreenContext) -> Option<ToolCall> {
    let bare = |name: &str| ["网站", "官网", "网页"].iter().find_map(|s| name.strip_suffix(s)).unwrap_or(name).to_string();
    if let Some(site) = after_any(&said.raw, &["打开", "访问", "去"]).map(bare) {
        if ctx.catalog.sites.by_name(&site).is_some() {
            return Some(ToolCall::new("open_url").with("site", site));
        }
    }
    let name = after_any(&said.raw, &["打开"])?;
    let fits = (2..=16).contains(&normalize(name).chars().count())
        && !name.starts_with(['第', '新'])
        && !["标签", "微信"].iter().any(|w| name.contains(w))
        && !is_remark(name);
    let ours = ctx.state == READING_BROWSER && fits && ctx.catalog.match_app_phrase(&said.raw).is_none();
    ours.then(|| ToolCall::new("open_bookmark").with("query", name))
}

pub struct BrowserPlugin;

impl AppPlugin for BrowserPlugin {
    fn tools(&self) -> &'static [ToolSpec] {
        TOOLS
    }

    fn understand(&self, said: &Said, ctx: &ScreenContext, _step: bool) -> Verdict {
        if !ctx.allows_desktop() {
            // On the bot picker 「下一个标签」 must not turn into a bot.
            let repaired = super::mishearings::repair(&said.norm, ctx.state);
            let about_tabs = [Some(&said.norm), repaired.as_ref()].into_iter().flatten().any(|t| ctx.mentions(t, &["标签"]));
            return if about_tabs { Verdict::Unclear } else { Verdict::NotMine };
        }
        let vetoed = ctx.is_vetoed(&said.raw);
        if let Some(call) = plain(&said.body, ctx).filter(|_| !vetoed) {
            return call.into();
        }
        if let Some(verdict) = with_text(said, ctx) {
            return verdict;
        }
        if let Some(call) = open_something(said, ctx).filter(|_| !vetoed) {
            return call.into();
        }
        match ctx.mentions(&said.norm, NOUNS) {
            true if vetoed => Verdict::Refused,
            true => Verdict::Unclear,
            false => Verdict::NotMine,
        }
    }

    fn route(&self, call: &ToolCall, ctx: &ScreenContext, alone: bool) -> Route {
        let step = |tool: &str, value: &str| Route::Desktop(DesktopStep::new(tool, value));
        match call.tool.as_str() {
            "switch_tab" if alone => Route::Session(format!("{TAB_CMD_PREFIX}{}", call.text("to"))),
            "switch_tab" => step("switch_tab", call.text("to")),
            "close_tab" => step("close_tab", &call.args.get("number").map_or(String::new(), |_| call.number("number").to_string())),
            "voice_search" => Route::Session(SEARCH_BY_VOICE_CMD.to_string()),
            "search_web" => step("search_web", call.text("query")),
            "open_url" => match ctx.catalog.sites.resolve(call.text("site")) {
                Some(url) => step("open_url", &url),
                None => Route::Hint(format!("没有「{}」的网址，可说「搜索 {0}」", call.text("site"))),
            },
            "open_bookmark" => {
                let query = call.text("query");
                match ctx.catalog.bookmarks.find(query) {
                    Found::One(b) => step("open_url", &b.url),
                    Found::Several(hits) => Route::Choose {
                        prompt: format!("收藏夹里有 {} 条「{query}」· 说「第一个 / 第二个…」", hits.len()),
                        options: hits.iter().map(|b| Choice { title: b.title.clone(), url: b.url.clone() }).collect(),
                    },
                    Found::TooMany(n) => Route::Hint(format!("收藏夹里有 {n} 条「{query}」，请说具体一些")),
                    Found::None => Route::Hint(format!("收藏夹里没有找到「{query}」")),
                }
            }
            other => step(other, ""),
        }
    }

    fn state_after(&self, _call: &ToolCall) -> Option<&'static str> {
        Some(READING_BROWSER)
    }

    fn describe(&self, call: &ToolCall) -> String {
        match call.tool.as_str() {
            "switch_tab" => "切换标签".to_string(),
            "new_tab" => "打开新标签页".to_string(),
            "close_tab" if call.number("number") > 0 => format!("关闭第 {} 个标签", call.number("number")),
            "close_tab" => "关闭当前标签".to_string(),
            "restore_tab" => "恢复刚关闭的标签".to_string(),
            "open_url" => format!("打开「{}」", call.text("site")),
            "open_bookmark" => format!("打开收藏「{}」", call.text("query")),
            "search_web" => format!("搜索「{}」", call.text("query")),
            _ => "语音搜索".to_string(),
        }
    }
}
