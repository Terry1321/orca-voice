//! Tools for any program: switch to it, scroll it, number what can be clicked, click a number.
pub mod apps;

use super::phrases::{direction, direction_label, numbered_item};
use super::{DesktopStep, ScreenContext, BARS, DESK, DESK_AND_BROWSING, PICKER, READING_BROWSER, READING_ORCA, READING_SCREEN, READING_WECHAT, REVIEWING};
use crate::host::tool::{ArgKind, ArgSpec, RiskTier, ToolCall, ToolSpec};
use crate::host::{AppPlugin, Route, Said, Verdict};
use crate::session::control::{AppReadingMode, APP_CMD_PREFIX};

pub const DIRECTIONS: ArgKind = ArgKind::Choice(&["up", "down", "top", "bottom"]);
const L0: RiskTier = RiskTier::L0Reversible;
pub const MAX_NUMBER: usize = 30;

const TOOLS: &[ToolSpec] = &[
    ToolSpec::new(
        "focus_app",
        "把一个已打开的软件切到最前面",
        L0,
        &[ArgSpec::new("app", "软件标识：wechat、browser、orca、wps 或 desktop", ArgKind::Line { max: 40 })],
        DESK_AND_BROWSING,
    )
    .only_looks()
    .leads()
    .follows(),
    ToolSpec::new(
        "scroll_region",
        "滚动当前软件：main 是主区域，left 是左侧列表",
        L0,
        &[
            ArgSpec::new("pane", "区域", ArgKind::Choice(&["main", "left"])),
            ArgSpec::new("direction", "方向", DIRECTIONS),
        ],
        BARS,
    )
    .only_looks()
    .leads()
    .follows(),
    ToolSpec::new("show_numbers", "给屏幕上可点的项目贴上编号", L0, &[], DESK).follows(),
    ToolSpec::new("show_page_numbers", "给网页里可点的内容贴上编号，而不是给标签", L0, &[], &[READING_BROWSER]),
    ToolSpec::new(
        "window_size",
        "把当前窗口最大化，或还原成原来的大小",
        L0,
        &[ArgSpec::new("to", "max 或 restore", ArgKind::Choice(&["max", "restore"]))],
        &[READING_ORCA, READING_WECHAT, READING_BROWSER, READING_SCREEN],
    ),
    ToolSpec::new("hide_numbers", "清除屏幕上的编号", L0, &[], DESK),
    ToolSpec::new(
        "click_number",
        "点击屏幕上的某个编号",
        L0,
        &[ArgSpec::new("number", "编号", ArgKind::Number { min: 1, max: MAX_NUMBER as u8 })],
        // In WeChat the numbers belong to the chat list (`wechat_open_visible_row`).
        &[READING_BROWSER, READING_SCREEN],
    )
    // Not after another step either: the user has to see the number first.
    .by_user_only(),
    ToolSpec::new("focus_input", "把光标放进当前软件的输入框，不输入任何内容", L0, &[], BARS).follows(),
];

const SHOW: &[&str] = &[
    "标号", "编号", "显示编号", "显示标号", "屏幕标号", "屏幕编号", "打标号", "打编号", "标上号", "标一下号", "显示数字",
    "打开编号", "打开标号", "标上编号", "标上标号", "加上编号", "加编号", "显示屏幕编号", "显示序号", "给屏幕标号", "给屏幕编号",
];
const SHOW_PAGE: &[&str] = &[
    "网页标号", "页面标号", "网页编号", "页面编号", "给网页标号", "给页面标号", "显示网页标号", "显示页面标号", "显示网页编号", "显示页面编号", "网页内容标号",
];
const MAXIMISE: &[&str] = &[
    "全屏", "最大化", "放大窗口", "窗口最大化", "最大化窗口", "窗口放大", "把窗口放大", "把窗口最大化", "全屏显示", "窗口全屏", "打开全屏",
];
const RESTORE: &[&str] = &[
    "还原窗口", "取消全屏", "退出全屏", "恢复窗口", "窗口还原", "取消最大化", "关闭全屏", "窗口恢复", "把窗口还原", "缩小窗口", "还原窗口大小",
];
const HIDE: &[&str] =
    &["隐藏编号", "隐藏标号", "关闭编号", "关闭标号", "关掉编号", "去掉编号", "取消编号", "清除编号"];
const NOUNS: &[&str] = &["标号", "编号"];
const FOCUS: &[&str] = &["输入框", "点输入框", "点击输入框", "点一下输入框", "聚焦输入框", "聚焦到输入框"];

pub struct WindowsDesktopPlugin;

impl AppPlugin for WindowsDesktopPlugin {
    fn tools(&self) -> &'static [ToolSpec] {
        TOOLS
    }

    fn understand(&self, said: &Said, ctx: &ScreenContext, _step: bool) -> Verdict {
        let body = said.body.as_str();
        if ctx.state == REVIEWING {
            // Its numbers and scrolling belong to the item on the card; only another program is ours.
            let target = ctx.catalog.match_app_phrase(&said.raw).filter(|_| !ctx.is_vetoed(&said.raw));
            return target.map_or(Verdict::NotMine, |t| ToolCall::new("focus_app").with("app", t.id.as_str()).into());
        }
        if !ctx.allows_desktop() && ctx.state != PICKER {
            return Verdict::NotMine;
        }
        if HIDE.contains(&body) {
            return ToolCall::new("hide_numbers").into();
        }
        // 「取消」 is part of the name here, not a refusal.
        if RESTORE.contains(&body) {
            return ToolCall::new("window_size").with("to", "restore").into();
        }
        if ctx.is_vetoed(&said.raw) {
            return if ctx.mentions(&said.norm, NOUNS) { Verdict::Refused } else { Verdict::NotMine };
        }
        if MAXIMISE.contains(&body) {
            return ToolCall::new("window_size").with("to", "max").into();
        }
        if ctx.state == READING_BROWSER && SHOW_PAGE.contains(&body) {
            return ToolCall::new("show_page_numbers").into();
        }
        if SHOW.contains(&body) {
            return ToolCall::new("show_numbers").into();
        }
        if ctx.in_bar() {
            if let Some(n) = numbered_item(body).filter(|n| (1..=MAX_NUMBER).contains(n)) {
                return ToolCall::new("click_number").with("number", n).into();
            }
            if let Some(d) = direction(body) {
                return ToolCall::new("scroll_region").with("pane", "main").with("direction", d).into();
            }
            if let Some(d) = list_direction(body) {
                return ToolCall::new("scroll_region").with("pane", "left").with("direction", d).into();
            }
            if ctx.state == READING_SCREEN && FOCUS.contains(&body) {
                return ToolCall::new("focus_input").into();
            }
        }
        if let Some(t) = ctx.catalog.match_app_phrase(&said.raw) {
            return ToolCall::new("focus_app").with("app", t.id.as_str()).into();
        }
        if ctx.mentions(&said.norm, NOUNS) { Verdict::Unclear } else { Verdict::NotMine }
    }

    fn route(&self, call: &ToolCall, ctx: &ScreenContext, alone: bool) -> Route {
        let dir = call.text("direction");
        match call.tool.as_str() {
            "focus_app" => {
                let id = call.text("app");
                match ctx.catalog.target_by_id(id) {
                    None => Route::Hint("没有配置这个软件".to_string()),
                    Some(_) if alone => Route::Session(format!("{APP_CMD_PREFIX}{id}")),
                    Some(t) => Route::Desktop(DesktopStep { target: Some(t.clone()), ..DesktopStep::new("focus_app", id) }),
                }
            }
            "scroll_region" if alone && call.text("pane") == "main" && ctx.state != READING_SCREEN => {
                Route::Session(crate::session::control::scroll_command(dir).to_string())
            }
            "scroll_region" => Route::Desktop(DesktopStep {
                pane: call.text("pane").to_string(),
                ..DesktopStep::new("scroll_region", dir)
            }),
            "click_number" => {
                let n = call.number("number");
                match ctx.choices.get(n.wrapping_sub(1)) {
                    Some(choice) => Route::Desktop(DesktopStep::new("open_url", choice.url.as_str())),
                    None if !ctx.choices.is_empty() => Route::Hint(format!("列表里没有第 {n} 个")),
                    None => Route::Desktop(DesktopStep::new("click_number", n.to_string())),
                }
            }
            "window_size" => Route::Desktop(DesktopStep::new("window_size", call.text("to"))),
            other => Route::Desktop(DesktopStep::new(other, "")),
        }
    }

    fn state_after(&self, call: &ToolCall) -> Option<&'static str> {
        (call.tool == "focus_app").then(|| AppReadingMode::for_target(call.text("app")).map(AppReadingMode::state_str))?
    }

    fn describe(&self, call: &ToolCall) -> String {
        match call.tool.as_str() {
            "focus_app" => "切换软件".to_string(),
            "scroll_region" if call.text("pane") == "left" => format!("列表{}", direction_label(call.text("direction"))),
            "scroll_region" => direction_label(call.text("direction")).to_string(),
            "show_numbers" => "显示编号".to_string(),
            "show_page_numbers" => "给网页标号".to_string(),
            "window_size" if call.text("to") == "max" => "窗口最大化".to_string(),
            "window_size" => "还原窗口".to_string(),
            "hide_numbers" => "隐藏编号".to_string(),
            "click_number" => format!("打开第 {} 个", call.number("number")),
            _ => "聚焦输入框".to_string(),
        }
    }
}

const LIST_NOUNS: &[&str] = &[
    "左边人员列表", "左侧人员列表", "左边列表", "左侧列表", "人员列表", "会话列表", "聊天列表", "联系人列表", "列表", "人员", "联系人",
];

/// 「列表往下滚」 or 「往下滚列表」.
pub fn list_direction(body: &str) -> Option<&'static str> {
    let body = body.strip_prefix('把').unwrap_or(body);
    LIST_NOUNS
        .iter()
        .find_map(|n| body.strip_prefix(n).or_else(|| body.strip_suffix(n)))
        .and_then(|rest| direction(rest.strip_prefix('的').unwrap_or(rest)))
}
