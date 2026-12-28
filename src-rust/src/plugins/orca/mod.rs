//! Tools for the Orca workspace: what needs the user, the six bots, their chat pages. The card grammar
//! of v6 (`cards`) reads the sentence; this plugin says which tool it means and with what risk.
pub mod cards;
pub mod cli;
pub mod names;
pub mod open;

use super::phrases::direction_label;
use super::windows_desktop::DIRECTIONS;
use super::{has_question_or_negation, ScreenContext, PALETTE, PICKER, READING_ORCA};
use crate::host::tool::{ArgKind, ArgSpec, RiskTier, ToolCall, ToolSpec};
use crate::host::{AppPlugin, Route, Said, Verdict};
use crate::session::control::{scroll_command, scroll_direction};
use cards::{is_command_allowed_in_state, ordinal_keyword_index, parse_spoken_card_command_with_bots};

const L0: RiskTier = RiskTier::L0Reversible;
const L2: RiskTier = RiskTier::L2ExternalSend;
/// Which bot gets the text that was already dictated.
const CHOOSING: &str = "choosing_bot";
const BOT: ArgSpec = ArgSpec::new("bot", "编号 1 到 6，或机器人名", ArgKind::Line { max: 64 });

const TOOLS: &[ToolSpec] = &[
    ToolSpec::new("check_needs_you", "查看有没有需要用户处理的任务", L0, &[], &[PALETTE, CHOOSING, "preview_confirm"]),
    ToolSpec::new("list_bots", "列出机器人，供用户选一个切过去看", L0, &[], &[PALETTE, READING_ORCA]),
    ToolSpec::new("talk_to_bot", "对一个机器人说话：先听写，再由用户确认发送", L0, &[BOT], &[PALETTE, CHOOSING]),
    ToolSpec::new("switch_orca_bot_inplace", "切到一个机器人的聊天页", L0, &[BOT], &[PALETTE, READING_ORCA, PICKER]),
    ToolSpec::new(
        "scroll_orca_chat",
        "滚动 Orca 聊天页",
        L0,
        &[ArgSpec::new("direction", "方向", DIRECTIONS)],
        &[PALETTE, READING_ORCA],
    ),
    ToolSpec::new("orca_send_draft", "把预览的正文发给选定的机器人", L2, &[], &["preview_confirm"]),
    ToolSpec::new("needs_you_send_reply", "把预览的批复发出去", L2, &[], &["confirming_needs_you_reply"]),
];

/// Answers to the open card. They select, step or close; none of them writes or sends.
const REPLIES: &[&str] = &[
    "关闭", "重说", "重选", "其他", "上一个", "下一个", "换机器人", "打开窗口", "回复", "往上滚", "往下滚", "往上翻", "往下翻",
    "滚到顶部", "滚到底部", "第一个", "第二个", "第三个", "第四个", "第五个", "第六个",
];

/// A command of the card grammar as a tool call, or as an answer to the card.
fn as_verdict(command: &str, state: &str) -> Verdict {
    if command == "查看待处理" {
        return ToolCall::new("check_needs_you").into();
    }
    if command == "确认发送" {
        let tool = if state == "preview_confirm" { "orca_send_draft" } else { "needs_you_send_reply" };
        return ToolCall::new(tool).into();
    }
    if command == "切换机器人" && matches!(state, PALETTE | READING_ORCA) {
        return ToolCall::new("list_bots").into();
    }
    if let Some(bot) = command.strip_prefix("打开:") {
        return ToolCall::new("switch_orca_bot_inplace").with("bot", bot).into();
    }
    if let Some(d) = scroll_direction(command).filter(|_| matches!(state, PALETTE | READING_ORCA)) {
        return ToolCall::new("scroll_orca_chat").with("direction", d).into();
    }
    let ordinal = ordinal_keyword_index(command).filter(|n| *n > 0);
    let bot = match ordinal {
        Some(n) => Some(n.to_string()),
        None if cards::is_bot_name_command(command) => Some(command.to_string()),
        None => None,
    };
    match (bot, state) {
        (Some(bot), PALETTE | CHOOSING) => ToolCall::new("talk_to_bot").with("bot", bot).into(),
        (Some(bot), PICKER) => ToolCall::new("switch_orca_bot_inplace").with("bot", bot).into(),
        _ => REPLIES.iter().find(|r| **r == command).map_or(Verdict::NotMine, |r| Verdict::Reply(r)),
    }
}

pub struct OrcaPlugin;

impl AppPlugin for OrcaPlugin {
    fn tools(&self) -> &'static [ToolSpec] {
        TOOLS
    }

    fn matches_loosely(&self) -> bool {
        true
    }

    fn understand(&self, said: &Said, ctx: &ScreenContext, step: bool) -> Verdict {
        if step {
            return Verdict::NotMine;
        }
        if ctx.in_bar() {
            let closes = cards::is_close_phrase(&said.norm);
            return if closes { Verdict::Reply("关闭") } else { Verdict::NotMine };
        }
        let command = parse_spoken_card_command_with_bots(&said.raw, ctx.state, ctx.bots);
        if let Some(command) = command.filter(|c| is_command_allowed_in_state(c, ctx.state)) {
            // 「打开第二个吗」 asks; only 「有没有什么需要我的吗」 is a question by nature.
            if command != "查看待处理" && said.norm.ends_with('吗') {
                return Verdict::Refused;
            }
            return as_verdict(&command, ctx.state);
        }
        match names::aliased_bot(&said.norm, ctx.catalog, ctx.bots).filter(|_| !has_question_or_negation(&said.raw)) {
            Some((bot, true)) if matches!(ctx.state, PALETTE | READING_ORCA | PICKER) => {
                ToolCall::new("switch_orca_bot_inplace").with("bot", bot).into()
            }
            Some((bot, false)) if matches!(ctx.state, PALETTE | CHOOSING) => ToolCall::new("talk_to_bot").with("bot", bot).into(),
            Some((bot, false)) if ctx.state == PICKER => ToolCall::new("switch_orca_bot_inplace").with("bot", bot).into(),
            _ => Verdict::NotMine,
        }
    }

    fn route(&self, call: &ToolCall, _ctx: &ScreenContext, _alone: bool) -> Route {
        let bot = call.text("bot");
        Route::Session(match call.tool.as_str() {
            "check_needs_you" => "查看待处理".to_string(),
            "list_bots" => "切换机器人".to_string(),
            "talk_to_bot" => bot.parse().ok().and_then(names::ordinal_keyword).unwrap_or(bot).to_string(),
            "switch_orca_bot_inplace" => format!("打开:{bot}"),
            "scroll_orca_chat" => scroll_command(call.text("direction")).to_string(),
            _ => "确认发送".to_string(),
        })
    }

    fn describe(&self, call: &ToolCall) -> String {
        match call.tool.as_str() {
            "check_needs_you" => "查看待处理任务".to_string(),
            "list_bots" => "列出机器人".to_string(),
            "talk_to_bot" => format!("对 {} 说话", call.text("bot")),
            "switch_orca_bot_inplace" => format!("切到 {}", call.text("bot")),
            "scroll_orca_chat" => direction_label(call.text("direction")).to_string(),
            _ => "发送".to_string(),
        }
    }
}
