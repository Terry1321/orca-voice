//! The two places every browsing card leads to: what needs the user, and the main menu. Asked first and
//! only for whole sentences, so nothing that is dictated, searched or said to a person can lead away.
use super::{cantonese, ScreenContext, PALETTE, PICKER, READING_BROWSER, READING_ORCA, READING_SCREEN, READING_WECHAT, REVIEWING};
use crate::host::tool::{RiskTier, ToolCall, ToolSpec};
use crate::host::{AppPlugin, Route, Said, Verdict};
use crate::session::control::HOME_CMD;

const L0: RiskTier = RiskTier::L0Reversible;
/// Which bot gets the text that was already dictated.
const CHOOSING: &str = "choosing_bot";
const TOOLS: &[ToolSpec] = &[
    ToolSpec::new(
        "check_needs_you",
        "查看有没有需要用户处理的任务",
        L0,
        &[],
        &[PALETTE, CHOOSING, READING_ORCA, READING_WECHAT, READING_BROWSER, READING_SCREEN, PICKER, REVIEWING],
    )
    .only_looks(),
    ToolSpec::new(
        "go_home",
        "回到小冰的主菜单",
        L0,
        &[],
        &[PALETTE, READING_ORCA, READING_WECHAT, READING_BROWSER, READING_SCREEN, PICKER, REVIEWING],
    )
    .only_looks(),
];

const NEEDS_YOU: &[&str] = &[
    "有什么需要我的", "有什么需要我", "有什么需要我做的", "有什么需要我做", "有什么需要我处理的", "有什么需要我处理", "有什么需要我确认的",
    "有没有什么需要我的", "有没有什么需要我", "有没有需要我的", "有没有需要我处理的", "有没有什么需要我处理的", "有啥需要我的", "有啥需要我",
    "看看有什么需要我的", "看有什么需要我的", "看一下有什么需要我的", "什么需要我的", "需要我的",
    "我有什么需要做的", "我有什么需要做", "我有什么要做的", "我有什么要做", "我有什么需要处理的", "有什么要我处理的", "有什么要我做的", "有什么要做的",
    "查待处理", "查看待处理", "看待处理", "看看待处理", "待处理", "待处理任务", "查看待处理任务", "看待办", "看看待办", "查待办", "查看待办", "待办", "待办任务",
];
const HOME: &[&str] = &[
    "返回主页", "回主页", "回到主页", "返回首页", "回首页", "回到首页", "主页", "首页", "主菜单", "回主菜单", "返回主菜单", "回到主菜单", "打开主菜单",
    "切到主页", "切到主菜单", "切换到主菜单", "显示主菜单",
];

pub struct HomePlugin;

impl AppPlugin for HomePlugin {
    fn tools(&self) -> &'static [ToolSpec] {
        TOOLS
    }

    fn understand(&self, said: &Said, ctx: &ScreenContext, step: bool) -> Verdict {
        if step || cantonese::refuses(&said.norm) {
            return Verdict::NotMine;
        }
        // 「有什么需要我的吗」 is a question by nature.
        let asked = said.body.strip_suffix(['吗', '么', '呢']).unwrap_or(&said.body);
        let tool = if NEEDS_YOU.contains(&asked) {
            "check_needs_you"
        } else if HOME.contains(&said.body.as_str()) {
            "go_home"
        } else {
            return Verdict::NotMine;
        };
        let here = TOOLS.iter().any(|t| t.name == tool && t.states.contains(&ctx.state));
        if here { ToolCall::new(tool).into() } else { Verdict::NotMine }
    }

    fn route(&self, call: &ToolCall, _ctx: &ScreenContext, _alone: bool) -> Route {
        Route::Session(if call.tool == "go_home" { HOME_CMD } else { "查看待处理" }.to_string())
    }

    fn describe(&self, call: &ToolCall) -> String {
        if call.tool == "go_home" { "回到主菜单" } else { "查看待处理任务" }.to_string()
    }
}
