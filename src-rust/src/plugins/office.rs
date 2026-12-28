//! Tools for the documents and sheets of WPS. They act on the program in front, which the UI checks.
use super::{has_question_or_negation, DesktopStep, ScreenContext, READING_SCREEN};
use crate::host::tool::{ArgKind, ArgSpec, RiskTier, ToolCall, ToolSpec};
use crate::host::{AppPlugin, Route, Said, Verdict};

const L0: RiskTier = RiskTier::L0Reversible;
const TO: ArgSpec = ArgSpec::new("to", "哪一个", ArgKind::Choice(&["next", "prev"]));

const TOOLS: &[ToolSpec] = &[
    ToolSpec::new("switch_document", "切到 WPS 的下一个或上一个文档", L0, &[TO], &[READING_SCREEN]),
    ToolSpec::new("switch_sheet", "切到表格的下一个或上一个工作表", L0, &[TO], &[READING_SCREEN]),
    // WPS itself asks about unsaved changes; nobody answers that for the user.
    ToolSpec::new("close_document", "关闭 WPS 当前文档", L0, &[], &[READING_SCREEN]).by_user_only(),
];

// In Cantonese 「表」 and 「标」 differ in tone only.
const NEXT_SHEET: &[&str] = &["下一个表", "下一个标", "下个表", "下一个sheet", "下个sheet", "右边表", "右边的表", "右边一个表", "下一个工作表", "下个工作表", "下一张表", "下一个表格", "下张表"];
const PREV_SHEET: &[&str] = &["上一个表", "上一个标", "上个表", "上一个sheet", "上个sheet", "左边表", "左边的表", "左边一个表", "上一个工作表", "上个工作表", "上一张表", "上一个表格", "上张表"];
const NEXT_DOC: &[&str] = &["下一个文档", "下个文档", "右边文档", "右边的文档", "下一份文档"];
const PREV_DOC: &[&str] = &["上一个文档", "上个文档", "左边文档", "左边的文档", "上一份文档"];
const CLOSE_DOC: &[&str] = &["关闭当前文档", "关掉当前文档", "关闭这个文档", "关掉这个文档"];

pub struct OfficePlugin;

impl AppPlugin for OfficePlugin {
    fn tools(&self) -> &'static [ToolSpec] {
        TOOLS
    }

    fn understand(&self, said: &Said, ctx: &ScreenContext, step: bool) -> Verdict {
        if ctx.state != READING_SCREEN || step || has_question_or_negation(&said.raw) {
            return Verdict::NotMine;
        }
        let body = ["切换到", "切到", "换到", "切", "看"].iter().find_map(|v| said.body.strip_prefix(v)).unwrap_or(&said.body);
        let to = |tool: &str, to: &str| ToolCall::new(tool).with("to", to).into();
        match body {
            b if NEXT_SHEET.contains(&b) => to("switch_sheet", "next"),
            b if PREV_SHEET.contains(&b) => to("switch_sheet", "prev"),
            b if NEXT_DOC.contains(&b) => to("switch_document", "next"),
            b if PREV_DOC.contains(&b) => to("switch_document", "prev"),
            _ if CLOSE_DOC.contains(&said.body.as_str()) => ToolCall::new("close_document").into(),
            _ => Verdict::NotMine,
        }
    }

    fn route(&self, call: &ToolCall, _ctx: &ScreenContext, _alone: bool) -> Route {
        Route::Desktop(DesktopStep::new(&call.tool, call.text("to")))
    }

    fn describe(&self, call: &ToolCall) -> String {
        match (call.tool.as_str(), call.text("to")) {
            ("switch_sheet", "next") => "下一个工作表",
            ("switch_sheet", _) => "上一个工作表",
            ("switch_document", "next") => "下一个文档",
            ("switch_document", _) => "上一个文档",
            _ => "关闭当前文档",
        }
        .to_string()
    }
}
