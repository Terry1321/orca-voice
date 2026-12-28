//! What can be said on the bot cards of v6: the grammar, and which command each card accepts.
use super::cli::BotEntry;
use crate::llama::{is_check_needs_you_intent, strip_punct_and_space};
use crate::plugins::{cantonese, BARS, PREVIEW_DRAFT};
use crate::session::control::{is_app_reading_state, is_desktop_command};

/// Shared negation / modification / ambiguity blockers (v6.0.1).
pub fn has_negation_or_edit_intent(text: &str) -> bool {
    let norm = strip_punct_and_space(text);
    // v6.1.3: Isolated single char ("不"/"别") from ASR mishearing NEVER counts as a negation sentence!
    if norm.chars().count() <= 1 {
        return false;
    }
    const BLOCKERS: &[&str] = &[
        "之前", "先别", "不要", "别发", "不发", "改一下", "改改", "修改", "等一下", "等会",
        "等等", "慢点", "先看", "确认一下", "检查一下", "不是", "不对", "取消", "算了", "重新",
        "重说", "换一个", "再改", "再看", "还是", "或者", "别选", "不选", "别打", "不开",
        "别开", "别看", "别切", "不打", "不看", "不切", "不用开", "不用打", "别进", "不进",
        "别查", "不查", "别跳", "不跳", "别往", "别向", "别翻", "别滚", "不往", "不向",
        "不翻", "不滚", "别回", "不回", "不用回", "不上", "不下", "别上", "别下", "不要上",
        "不要下", "不到", "别到", "不用滚", "别换", "不换", "不用换", "不用切",
        "别确认", "不确认", "不用确认", "别确定", "不确定", "不用确定", "先不", "暂不",
        "不用发", "没确认", "还没", "是否", "要不要", "能不能", "可以吗", "好吗",
    ];
    BLOCKERS.iter().any(|w| norm.contains(w)) || cantonese::refuses(&norm)
}

/// How 「切换机器人」 is written when it was clipped or misheard. It only opens the list to choose from.
const SWITCH_BOT_ALIKE: &[&str] = &[
    "切换机器", "切换机器仁", "切换机器认", "切换机器任", "切换机器忍", "切换机械人", "切换激器人", "切换及其人", "切换极其人", "切换鸡器人",
    "切换机企人", "切换机七人", "切换基器人", "切换几个人", "且换机器人", "切换的机器人", "切花机器人", "切换了机器人", "机器人", "换机器", "切机器",
];

/// 「有什么需要我的」 with a syllable lost or misheard. Only on the palette, where nothing is dictated.
const NEEDS_YOU_ALIKE: &[&str] = &[
    "有什么需要的", "有什么需要", "有什么需要吗", "有什么需要做的", "有什么需要您的", "有什么须要我", "有什么须要我的", "有什么要我的", "有什么要我做的",
    "有什么需我的", "有什么需要握", "有什么需要握的", "有什么需要窝的", "有啥需要的", "有啥需要", "有啥要我的", "有没有需要的", "有没有什么需要的",
    "看看有什么需要的", "看看有什么需要", "看有什么需要的", "什么需要的", "又什么需要的",
];

/// The two sentences that send. Nothing shorter does, and nothing that merely contains them.
const SEND_PHRASES: &[&str] = &["确认发送", "确定发送"];

/// All that may stand before them. Refusals, questions and delays cannot be listed completely, and
/// one misheard syllable (「何时」 as 「核实」) gets past any such list, so everything else does not send.
const SEND_OPENERS: &[&str] = &["", "好", "好的", "嗯", "行", "请", "那", "直接"];

/// The only sentences that send anything: one of `SEND_PHRASES`, alone or right after one of `SEND_OPENERS`.
pub fn is_clean_affirmative_confirm_send(raw_text: &str) -> bool {
    let norm = strip_punct_and_space(raw_text);
    let before = SEND_PHRASES.iter().find_map(|p| norm.strip_suffix(p));
    !raw_text.contains(['?', '？']) && before.is_some_and(|b| SEND_OPENERS.contains(&b))
}

/// Extract all distinct digits `0..=6` mentioned in a normalized Chinese utterance.
pub fn extract_mentioned_digits(norm: &str) -> Vec<usize> {
    let mut digits = Vec::new();
    for ch in norm.chars() {
        let d = match ch {
            '零' | '0' => Some(0),
            '一' | '1' => Some(1),
            '二' | '两' | '2' => Some(2),
            '三' | '3' => Some(3),
            '四' | '4' => Some(4),
            '五' | '5' => Some(5),
            '六' | '6' => Some(6),
            _ => None,
        };
        if let Some(v) = d {
            if !digits.contains(&v) {
                digits.push(v);
            }
        }
    }
    digits
}

/// Map an ordinal keyword to its canonical index `0..=6`.
pub fn ordinal_keyword_index(kw: &str) -> Option<usize> {
    match kw {
        "第零个" | "第零" | "选零" | "零号" => Some(0),
        "第一" | "第一个" | "选一" | "一号" => Some(1),
        "第二" | "第二个" | "选二" | "二号" => Some(2),
        "第三" | "第三个" | "选三" | "三号" => Some(3),
        "第四" | "第四个" | "选四" | "四号" => Some(4),
        "第五" | "第五个" | "选五" | "五号" => Some(5),
        "第六" | "第六个" | "选六" | "六号" => Some(6),
        _ => None,
    }
}

/// Tolerant ordinal extraction for short utterances (`<= 7` chars) with leading/trailing ASR bleed
/// (e.g. `个第一个`, `其第一个`, `嗯第一个`, `要第一个`, `啊第二个`, `一号`~`六号`).
/// Strictly rejects negation/edit phrases and dual-number conflicts (e.g. `第一个还是第二个`).
fn extract_unique_ordinal(norm: &str) -> Option<usize> {
    // 「别点那个第二个」: the word that stops it may stand far from the verb.
    if norm.chars().count() > 7 || has_negation_or_edit_intent(norm) || norm.contains(['别', '不', '没', '勿', '唔', '咪', '冇']) {
        return None;
    }
    const PATTERNS: &[(usize, &[&str])] = &[
        (0, &["第零个", "第零", "第0个", "第0", "选零", "选0", "零号", "0号"]),
        (1, &["第一个", "第一", "第1个", "第1", "选一", "选1", "一号", "1号"]),
        (2, &["第二个", "第二", "第2个", "第2", "选二", "选2", "选两", "二号", "2号", "两号"]),
        (3, &["第三个", "第三", "第3个", "第3", "选三", "选3", "三号", "3号"]),
        (4, &["第四个", "第四", "第4个", "第4", "选四", "选4", "四号", "4号"]),
        (5, &["第五个", "第五", "第5个", "第5", "选五", "选5", "五号", "5号"]),
        (6, &["第六个", "第六", "第6个", "第6", "选六", "选6", "六号", "6号"]),
    ];
    let mut matched_idx: Option<usize> = None;
    for &(idx, pats) in PATTERNS {
        if pats.iter().any(|p| norm.contains(p)) {
            if let Some(prev) = matched_idx {
                if prev != idx {
                    return None;
                }
            }
            matched_idx = Some(idx);
        }
    }
    let idx = matched_idx?;
    // Reject if ANY conflicting digit also appears in the utterance
    let digits = extract_mentioned_digits(norm);
    if digits.iter().any(|&d| d != idx) {
        return None;
    }
    Some(idx)
}

/// True for v6.1 open-bot-window commands (`打开:1`..`打开:6`, `打开:<bot>`, `打开窗口`).
pub fn is_open_bot_command(kw: &str) -> bool {
    kw == "打开窗口" || (kw.starts_with("打开:") && kw.len() > "打开:".len())
}

/// Built-in non-bot UI/control keywords (used to distinguish dynamic KWS bot keywords).
fn is_builtin_non_bot_command(kw: &str) -> bool {
    matches!(
        kw,
        "关闭"
            | "取消"
            | "退出"
            | "算了"
            | "关闭窗口"
            | "取消发送"
            | "取消操作"
            | "退出小冰"
            | "退出小卡"
            | "查看待处理"
            | "第零个"
            | "往下翻"
            | "往上翻"
            | "往下滚"
            | "往上滚"
            | "滚到底部"
            | "滚到顶部"
            | "回复"
            | "下一个"
            | "上一个"
            | "重选"
            | "重说"
            | "发送"
            | "发出去"
            | "确认发送"
            | "说完了"
            | "换机器人"
            | "切换机器人"
            | "打开窗口"
            | "其他"
            | "第一"
            | "第一个"
            | "选一"
            | "第二"
            | "第二个"
            | "选二"
            | "第三"
            | "第三个"
            | "选三"
            | "第四"
            | "第四个"
            | "选四"
            | "第五"
            | "第五个"
            | "选五"
            | "第六"
            | "第六个"
            | "选六"
    )
}

/// True for v6.1.1 page-scroll keywords (deferred to tail_flushed in CommandPalette / ReadingOrcaChat
/// so negated phrases like `"别往下滚"` / `"不要往上滚"` NEVER misfire mid-sentence!).
pub fn is_scroll_command(kw: &str) -> bool {
    matches!(
        kw,
        "往下滚" | "往上滚" | "往下翻" | "往上翻" | "滚到底部" | "滚到顶部"
    )
}

/// True for direct bot-name selection keywords (deferred to tail_flushed in CommandPalette
/// so `"打开开发助手"` never prematurely fires `@开发助手` mid-sentence!).
pub fn is_bot_name_command(kw: &str) -> bool {
    if kw.is_empty()
        || is_open_bot_command(kw)
        || is_builtin_non_bot_command(kw)
        || is_desktop_command(kw)
    {
        return false;
    }
    kw.starts_with("机器人:")
        || matches!(
            kw,
            "本机" | "主助理" | "开发助手" | "运维助手" | "研究助手" | "助理"
        )
        || !kw.trim().is_empty()
}

/// Generic example aliases used when a user has no names of their own, and in unit tests.
fn generic_example_aliases() -> &'static [(&'static str, &'static [&'static str])] {
    &[
        ("主助理", &["主助理", "assistantbot", "assistant"]),
        ("开发助手", &["开发助手", "devbot", "研发助手"]),
        ("运维助手", &["运维助手", "opsbot"]),
        ("研究助手", &["研究助手", "researchbot"]),
        ("助理", &["助理"]),
        ("本机", &["本机", "本机机器人", "笔记本"]),
    ]
}

/// Match a unique bot target inside `text` against dynamic `orca bot list` entries first,
/// falling back to generic example aliases when `bots` is empty.
/// Longer bot names take priority and are stripped before matching shorter names (so `"主助理"`
/// never falsely collides with `"助理"`), while genuine dual-bot ambiguity returns `None`.
fn match_unique_bot_target(text: &str, bots: &[BotEntry]) -> Option<String> {
    let norm = strip_punct_and_space(text).to_lowercase();
    if norm.is_empty() {
        return None;
    }

    let mut matched: Vec<String> = Vec::new();
    let mut remaining = norm.clone();

    if !bots.is_empty() {
        // Sort bots by normalized name length descending so longer names claim substrings first
        let mut sorted: Vec<&BotEntry> = bots.iter().collect();
        sorted.sort_by(|a, b| {
            strip_punct_and_space(&b.name)
                .chars()
                .count()
                .cmp(&strip_punct_and_space(&a.name).chars().count())
        });

        // Pass 1: Exact bot.name matches ALWAYS take precedence over generic aliases!
        for bot in &sorted {
            let b_norm = strip_punct_and_space(&bot.name).to_lowercase();
            if !b_norm.is_empty() && remaining.contains(&b_norm) {
                remaining = remaining.replace(&b_norm, "");
                if !matched.contains(&bot.name) {
                    matched.push(bot.name.clone());
                }
            }
        }

        // Pass 2: Generic bilingual alias fallback on remaining unmatched text
        for bot in &sorted {
            if matched.contains(&bot.name) {
                continue;
            }
            let b_norm = strip_punct_and_space(&bot.name).to_lowercase();
            for &(canon, aliases) in generic_example_aliases() {
                if canon == "本机" {
                    continue;
                }
                let bot_is_family = bot.name.eq_ignore_ascii_case(canon)
                    || aliases.iter().any(|a| b_norm == *a);
                if bot_is_family {
                    let mut hit = false;
                    for &alias in aliases {
                        if !alias.is_empty() && remaining.contains(alias) {
                            remaining = remaining.replace(alias, "");
                            hit = true;
                            break;
                        }
                    }
                    if hit {
                        matched.push(bot.name.clone());
                        break;
                    }
                }
            }
        }

        // Pass 3: Local-machine alias ("本机" / "笔记本") maps to the local bot if not already matched
        if remaining.contains("本机") || remaining.contains("笔记本") {
            if let Some(local_bot) = bots.iter().find(|b| b.server_on.is_none()) {
                if !matched.contains(&local_bot.name) {
                    matched.push(local_bot.name.clone());
                }
            } else if !matched.iter().any(|m| m == "本机") {
                matched.push("本机".to_string());
            }
        }
    } else {
        for &(canon, aliases) in generic_example_aliases() {
            let mut hit = false;
            for &alias in aliases {
                if !alias.is_empty() && remaining.contains(alias) {
                    remaining = remaining.replace(alias, "");
                    hit = true;
                    break;
                }
            }
            if hit && !matched.iter().any(|m| m == canon) {
                matched.push(canon.to_string());
            }
        }
    }

    if matched.len() == 1 {
        matched.into_iter().next()
    } else {
        None
    }
}

pub(super) const OPEN_VERBS: &[&str] = &[
    "切换到", "切换道", "跳转到", "打开", "查看", "切到", "跳到", "换到", "换成", "看看", "进入",
];

/// Map an open-bot action prefix + target (e.g. `打开开发助手的主聊天窗口`, `打开第一个`, `看看研究助手`)
/// to a canonical `打开:<target>` command. Strictly rejects bare `打开`, negation, and ambiguous dual targets!
pub fn parse_open_bot_command_with_bots(norm: &str, bots: &[BotEntry]) -> Option<String> {
    if norm.is_empty() || norm.chars().count() > 24 || has_negation_or_edit_intent(norm) {
        return None;
    }
    // Strip optional polite leading filler ("帮我", "请", "给我", "我要", "我想", "去", "我")
    let mut s = norm;
    for filler in &["帮我", "给我", "我要", "我想", "请你", "请", "去", "我"] {
        if let Some(rest) = s.strip_prefix(filler) {
            s = rest;
            break;
        }
    }
    // Require explicit open/view/switch action verb prefix (v6.1.2 adds 换到/换成/切换道)
    let mut after_verb: Option<&str> = None;
    for verb in OPEN_VERBS {
        if let Some(rest) = s.strip_prefix(verb) {
            after_verb = Some(rest);
            break;
        }
    }
    let rest = after_verb?.trim();
    if rest.is_empty() {
        return None;
    }
    // Bare "打开窗口" / "打开主聊天窗" has no bot target in CommandPalette -> refuse!
    if matches!(
        rest,
        "窗口" | "聊天窗" | "聊天窗口" | "主聊天窗" | "主聊天窗口" | "主窗口" | "列表" | "一下"
    ) {
        return None;
    }

    // Strip optional trailing window nouns ("的主聊天窗口", "聊天窗", "窗口") before matching
    let mut target_part = rest;
    for suf in &[
        "的主聊天窗口",
        "的主聊天窗",
        "主聊天窗口",
        "主聊天窗",
        "的聊天窗口",
        "的聊天窗",
        "聊天窗口",
        "聊天窗",
        "的窗口",
        "窗口",
        "的",
    ] {
        if let Some(p) = target_part.strip_suffix(suf) {
            target_part = p;
            break;
        }
    }
    if target_part.is_empty() {
        return None;
    }

    // 1) Match explicit bot name/alias dynamically from `orca bot list` (or generic examples)
    if let Some(bot_key) = match_unique_bot_target(target_part, bots) {
        return Some(format!("打开:{}", bot_key));
    }

    // 2) Match unique ordinal 1..=6 (e.g. "打开第一个", "打开一号", "看看第三个", "打开6号")
    if let Some(idx) = extract_unique_ordinal(target_part) {
        return match idx {
            1 => Some("打开:1".to_string()),
            2 => Some("打开:2".to_string()),
            3 => Some("打开:3".to_string()),
            4 => Some("打开:4".to_string()),
            5 => Some("打开:5".to_string()),
            6 => Some("打开:6".to_string()),
            _ => None, // Never open #0 (Needs-You) as a bot window!
        };
    }
    match target_part {
        "1" => Some("打开:1".to_string()),
        "2" => Some("打开:2".to_string()),
        "3" => Some("打开:3".to_string()),
        "4" => Some("打开:4".to_string()),
        "5" => Some("打开:5".to_string()),
        "6" => Some("打开:6".to_string()),
        _ => None,
    }
}

/// Check whether non-empty `StreamingAsr` text contains an explicit open-window action prefix.
pub fn has_open_window_prefix(text: &str) -> bool {
    let norm = strip_punct_and_space(text);
    if norm.is_empty() || has_negation_or_edit_intent(&norm) {
        return false;
    }
    let mut s = norm.as_str();
    for filler in &["帮我", "给我", "我要", "我想", "请你", "请", "去", "我"] {
        if let Some(rest) = s.strip_prefix(filler) {
            s = rest;
            break;
        }
    }
    OPEN_VERBS.iter().any(|v| s.starts_with(v))
}

/// State-scoped command whitelist (P0-2 + v6.2.0):
/// - Ensures out-of-state keywords are strictly ignored BEFORE consuming cooldown or resetting streams.
/// - In `listening` / `listening_needs_you_custom`, ONLY explicit 4-char emergency escape phrases
///   (`取消操作 / 关闭窗口 / 退出小冰 / 退出小卡`) are allowed — ZERO mid-speech finish/switch/needs_you!
/// - In `preview_confirm` / `confirming_needs_you_reply`, ONLY full 4-char `确认发送` is allowed for voice send!
pub fn is_command_allowed_in_state(kw: &str, state: &str) -> bool {
    // Desktop commands are checked against `ToolSpec::states`, never here.
    if is_desktop_command(kw) {
        return false;
    }
    if matches!(kw, "关闭窗口" | "取消操作" | "退出小冰" | "退出小卡") {
        return matches!(
            state,
            "command_palette"
                | "listening"
                | "listening_needs_you_custom"
                | "choosing_bot"
                | "choosing_bot_to_open"
                | "preview_confirm"
                | "reviewing_needs_you"
                | "confirming_needs_you_reply"
                | "reading_orca_chat"
                | "toast"
        ) || BARS.contains(&state)
            || state == PREVIEW_DRAFT;
    }
    if matches!(kw, "取消发送" | "关闭" | "取消" | "退出" | "算了") {
        return matches!(
            state,
            "command_palette"
                | "choosing_bot"
                | "choosing_bot_to_open"
                | "preview_confirm"
                | "reviewing_needs_you"
                | "confirming_needs_you_reply"
                | "reading_orca_chat"
                | "toast"
        ) || BARS.contains(&state)
            || state == PREVIEW_DRAFT;
    }
    if BARS.contains(&state) {
        // 第N个 is the N-th thing on the screen there.
        return is_scroll_command(kw) || ordinal_keyword_index(kw).is_some_and(|n| n > 0);
    }
    match state {
        "command_palette" => {
            is_open_bot_command(kw)
                || is_bot_name_command(kw)
                || is_scroll_command(kw)
                || matches!(
                    kw,
                    "查看待处理"
                        | "第零个"
                        | "其他"
                        | "切换机器人"
                        | "换机器人"
                        | "第一"
                        | "第一个"
                        | "选一"
                        | "第二"
                        | "第二个"
                        | "选二"
                        | "第三"
                        | "第三个"
                        | "选三"
                        | "第四"
                        | "第四个"
                        | "选四"
                        | "第五"
                        | "第五个"
                        | "选五"
                        | "第六"
                        | "第六个"
                        | "选六"
                )
        }
        "reading_orca_chat" => {
            is_open_bot_command(kw)
                || is_scroll_command(kw)
                || matches!(kw, "回复" | "切换机器人" | "换机器人")
        }
        "choosing_bot_to_open" => {
            is_open_bot_command(kw)
                || is_bot_name_command(kw)
                || matches!(
                    kw,
                    "第一"
                        | "第一个"
                        | "选一"
                        | "第二"
                        | "第二个"
                        | "选二"
                        | "第三"
                        | "第三个"
                        | "选三"
                        | "第四"
                        | "第四个"
                        | "选四"
                        | "第五"
                        | "第五个"
                        | "选五"
                        | "第六"
                        | "第六个"
                        | "选六"
                )
        }
        "choosing_bot" => {
            is_bot_name_command(kw)
                || matches!(
                    kw,
                    "查看待处理"
                        | "第零个"
                        | "重说"
                        | "其他"
                        | "第一"
                        | "第一个"
                        | "选一"
                        | "第二"
                        | "第二个"
                        | "选二"
                        | "第三"
                        | "第三个"
                        | "选三"
                        | "第四"
                        | "第四个"
                        | "选四"
                        | "第五"
                        | "第五个"
                        | "选五"
                        | "第六"
                        | "第六个"
                        | "选六"
                )
        }
        "preview_confirm" => matches!(
            kw,
            "确认发送" | "换机器人" | "切换机器人" | "重选" | "重说" | "继续说" | "打开窗口"
        ),
        "toast" => matches!(kw, "打开窗口" | "关闭" | "关闭窗口" | "退出小冰" | "退出小卡"),
        "reviewing_needs_you" => matches!(
            kw,
            "下一个"
                | "上一个"
                | "往下翻"
                | "往上翻"
                | "往下滚"
                | "往上滚"
                | "滚到底部"
                | "滚到顶部"
                | "其他"
                | "第一"
                | "第一个"
                | "选一"
                | "第二"
                | "第二个"
                | "选二"
                | "第三"
                | "第三个"
                | "选三"
                | "第四"
                | "第四个"
                | "选四"
                | "第五"
                | "第五个"
                | "选五"
                | "第六"
                | "第六个"
                | "选六"
        ),
        "confirming_needs_you_reply" => matches!(
            kw,
            "确认发送" | "重选" | "上一个" | "换机器人" | "切换机器人" | "重说" | "继续说"
        ),
        // v6.2.0: Listening & ListeningNeedsYouCustom ONLY allow the 4 explicit escape phrases handled above!
        "listening" | "listening_needs_you_custom" => false,
        _ => false,
    }
}

/// 「关闭」 and its variants, with at most a few words before it and never 「别关闭」.
pub fn is_close_phrase(norm: &str) -> bool {
    const CLOSE: &[&str] = &[
        "关闭窗口", "取消操作", "退出小冰", "退出小卡", "不用了", "关了吧", "关掉吧", "退出来", "退出吧", "关闭", "关掉", "退出",
        "取消", "算了", "算啦", "隐藏", "收起",
    ];
    // 「向上碌」 is heard as 「盘算了」. Only what people say in front of 「算了」 may stand there.
    const BEFORE_FORGET_IT: &[&str] = &["还是", "那", "就", "先", "好", "吧", "要不", "哎", "唉", "嗯", "哦", "呃", "啊", "我看"];
    if norm.chars().count() > 8 {
        return false;
    }
    if let Some(b) = norm.strip_suffix("算了").or_else(|| norm.strip_suffix("算啦")) {
        if !b.is_empty() && !BEFORE_FORGET_IT.iter().any(|lead| b.ends_with(lead)) {
            return false;
        }
    }
    let before = CLOSE.iter().find_map(|w| norm.strip_suffix(w));
    before.is_some_and(|b| !b.contains(['别', '不', '没', '甭', '勿', '唔', '咪', '冇', '未', '撤']))
}

/// 「继续说」: more words for the text on the card, which stays as it is.
pub fn is_continue_phrase(body: &str) -> bool {
    const CONTINUE: &[&str] = &[
        "继续说", "继续录入", "继续录", "继续讲", "接着说", "接着讲", "接住讲", "接着录", "补充", "补充一下", "补充一句", "再补充一句", "补一句",
        "再补一句", "再说一句", "加上去", "再加一句", "继续输入",
    ];
    CONTINUE.contains(&body)
}

/// The sentence is about opening one of the bots.
pub fn opens_a_bot(norm: &str, bots: &[BotEntry]) -> bool {
    parse_open_bot_command_with_bots(norm, bots).is_some()
}

/// v6.0 Natural Spoken Command Parser for interactive card states.
/// MUST ONLY be invoked on finalized utterances (`is_ep || tail_flushed`), NEVER on unstable partials
/// (prevents "确认一下" premature send; bare "确认" is explicitly disallowed as "发送"!).
pub fn parse_spoken_card_command(text: &str, state: &str) -> Option<String> {
    parse_spoken_card_command_with_bots(text, state, &[])
}

pub fn parse_spoken_card_command_with_bots(
    text: &str,
    state: &str,
    bots: &[BotEntry],
) -> Option<String> {
    let norm = strip_punct_and_space(text);
    let max_len = if matches!(state, "command_palette" | "reading_orca_chat") {
        24
    } else {
        16
    };
    if norm.is_empty() || norm.chars().count() > max_len {
        return None;
    }

    // 0) Open-bot-window, two-step switch picker, minimal 上/下 & top/bottom scroll (v6.1.2):
    // - Single-char "上" / "下" strictly scoped to `reading_orca_chat` and `reviewing_needs_you` ONLY!
    // - "上一个" / "下一个" in `reviewing_needs_you` preserved intact for task navigation.
    if (matches!(state, "reading_orca_chat" | "reviewing_needs_you") || is_app_reading_state(state))
        && !has_negation_or_edit_intent(&norm)
    {
        if norm.chars().count() <= 5 {
            if matches!(
                norm.as_str(),
                "到底部" | "滚到底部" | "回底部" | "最底部" | "最下面" | "到底" | "底部"
            ) {
                return Some("滚到底部".to_string());
            }
            if matches!(
                norm.as_str(),
                "到顶部" | "滚到顶部" | "回顶部" | "最顶部" | "最上面" | "到顶" | "顶部"
            ) {
                return Some("滚到顶部".to_string());
            }
        }
        if matches!(
            norm.as_str(),
            "下" | "下页"
                | "向下"
                | "往下"
                | "下翻"
                | "下滚"
                | "往下滚"
                | "向下滚"
                | "往下滚动"
                | "向下滚动"
                | "往下翻"
                | "向下翻"
                | "下一页"
                | "翻页"
                | "往下看"
                | "往下滑"
                | "向下滑"
        ) {
            return Some("往下滚".to_string());
        }
        if matches!(
            norm.as_str(),
            "上" | "上页"
                | "向上"
                | "往上"
                | "上翻"
                | "上滚"
                | "往上滚"
                | "向上滚"
                | "网上滚"
                | "往上滚动"
                | "向上滚动"
                | "往上翻"
                | "向上翻"
                | "网上翻"
                | "上一页"
                | "往上看"
                | "往上滑"
                | "向上滑"
        ) {
            return Some("往上滚".to_string());
        }
    }

    if matches!(
        state,
        "command_palette" | "reading_orca_chat" | "choosing_bot_to_open"
    ) {
        // Two-step switch-bot picker entry (CommandPalette / ReadingOrcaChat)
        if state == "reading_orca_chat" && (norm == "换一个" || SWITCH_BOT_ALIKE.contains(&norm.as_str())) {
            return Some("切换机器人".to_string());
        }
        if matches!(state, "command_palette" | "reading_orca_chat")
            && (!has_negation_or_edit_intent(&norm) || norm == "换一个机器人")
            && matches!(
                crate::host::strip_filler(&norm),
                "切换机器人"
                    | "换个机器人"
                    | "换一个机器人"
                    | "切个机器人"
                    | "换机器人"
                    | "切机器人"
                    | "切换页面"
                    | "切换聊天页"
                    | "换聊天页"
                    | "看聊天"
                    | "切聊天"
            )
        {
            return Some("切换机器人".to_string());
        }
        if has_negation_or_edit_intent(&norm)
            && (norm.contains("滚")
                || norm.contains("翻")
                || norm.contains("页")
                || norm.contains("打开")
                || norm.contains("看看")
                || norm.contains("查看")
                || norm.contains("切到")
                || norm.contains("切换到")
                || norm.contains("换到")
                || norm.contains("跳到")
                || norm.contains("跳转到")
                || norm.contains("进入"))
        {
            return None;
        }
        if state == "command_palette" && !has_negation_or_edit_intent(&norm) {
            if matches!(
                norm.as_str(),
                "下" | "往下滚"
                    | "向下滚"
                    | "往下滚动"
                    | "向下滚动"
                    | "往下翻"
                    | "向下翻"
                    | "下一页"
                    | "下翻"
                    | "翻页"
                    | "往下"
                    | "向下"
                    | "下页"
                    | "下滚"
                    | "往下看"
                    | "往下滑"
                    | "向下滑"
            ) {
                return Some("往下滚".to_string());
            }
            if matches!(
                norm.as_str(),
                "上" | "往上滚"
                    | "向上滚"
                    | "网上滚"
                    | "往上滚动"
                    | "向上滚动"
                    | "往上翻"
                    | "向上翻"
                    | "网上翻"
                    | "上一页"
                    | "上翻"
                    | "往上"
                    | "向上"
                    | "上页"
                    | "上滚"
                    | "往上看"
                    | "往上滑"
                    | "向上滑"
            ) {
                return Some("往上滚".to_string());
            }
            if norm.chars().count() <= 5 {
                if matches!(norm.as_str(), "到底部" | "滚到底部" | "回底部" | "到底" | "底部") {
                    return Some("滚到底部".to_string());
                }
                if matches!(norm.as_str(), "到顶部" | "滚到顶部" | "回顶部" | "到顶" | "顶部") {
                    return Some("滚到顶部".to_string());
                }
            }
        }
        if state == "reading_orca_chat"
            && !has_negation_or_edit_intent(&norm)
            && matches!(
                norm.as_str(),
                "回复" | "说话" | "发消息" | "开始说话" | "给他发消息" | "发语音"
            )
        {
            return Some("回复".to_string());
        }
        if !is_check_needs_you_intent(&norm) {
            if has_open_window_prefix(&norm) {
                return parse_open_bot_command_with_bots(&norm, bots);
            }
            if let Some(open_cmd) = parse_open_bot_command_with_bots(&norm, bots) {
                return Some(open_cmd);
            }
        }
    }
    if matches!(state, "preview_confirm" | "toast")
        && !has_negation_or_edit_intent(&norm)
        && matches!(
            norm.as_str(),
            "打开窗口"
                | "打开聊天窗"
                | "打开聊天窗口"
                | "打开主聊天窗"
                | "打开主聊天窗口"
                | "打开主窗口"
                | "打开对话"
                | "去看回复"
                | "看回复"
                | "去看看"
        )
    {
        return Some("打开窗口".to_string());
    }

    // 1) Close / Cancel / Exit (any interactive card)
    if is_close_phrase(&norm) {
        return is_command_allowed_in_state("关闭", state).then(|| "关闭".to_string());
    }

    if state == "command_palette" && NEEDS_YOU_ALIKE.contains(&norm.as_str()) {
        return Some("查看待处理".to_string());
    }

    // 2) Needs-You check. Never on a card that can send: nothing leads away from there but its own words.
    if matches!(state, "command_palette" | "choosing_bot")
        && (is_check_needs_you_intent(&norm)
            || matches!(
                norm.as_str(),
                "第零" | "第零个" | "选零" | "选0" | "零" | "0"
            ))
    {
        return Some("查看待处理".to_string());
    }

    // 3) ReviewingNeedsYou navigation & scroll
    if state == "reviewing_needs_you" {
        if matches!(
            norm.as_str(),
            "下一个"
                | "下一条"
                | "看下一个"
                | "看下一条"
                | "换下一个"
                | "换下一条"
                | "下个"
                | "下条"
                | "下一个任务"
        ) {
            return Some("下一个".to_string());
        }
        if matches!(
            norm.as_str(),
            "上一个"
                | "上一条"
                | "看上一个"
                | "看上一条"
                | "回上一个"
                | "回上一条"
                | "上个"
                | "上条"
                | "上一个任务"
        ) {
            return Some("上一个".to_string());
        }
        if matches!(
            norm.as_str(),
            "往下翻" | "向下翻" | "往下滚" | "向下滚动" | "往下滚动" | "翻页" | "下一页" | "往下看"
        ) {
            return Some("往下翻".to_string());
        }
        if matches!(
            norm.as_str(),
            "往上翻" | "向上翻" | "往上滚" | "向上滚动" | "往上滚动" | "上一页" | "往上看"
        ) {
            return Some("往上翻".to_string());
        }
    }

    // 4) ConfirmingNeedsYouReply / PreviewConfirm actions (v6.2.0 STRICT: ALL bots require full 4-char 「确认发送」!)
    if matches!(state, "confirming_needs_you_reply" | "preview_confirm") {
        if is_clean_affirmative_confirm_send(text) {
            return Some("确认发送".to_string());
        }
        if matches!(
            norm.as_str(),
            "重选" | "重新选" | "换一个" | "返回选项" | "上一个"
        ) {
            return Some("重选".to_string());
        }
        if matches!(norm.as_str(), "换机器人" | "切换机器人" | "选机器人") {
            return Some("换机器人".to_string());
        }
        if matches!(norm.as_str(), "重说" | "重新说" | "重录") {
            return Some("重说".to_string());
        }
        if is_continue_phrase(crate::host::strip_particle(&norm)) {
            return Some("继续说".to_string());
        }
    }

    // 5) Option / Bot index selection (CommandPalette / ChoosingBot / ChoosingBotToOpen / ReviewingNeedsYou)
    // Tolerant against 1-2 leading/trailing noise chars (e.g. "个第一个", "其第一个", "嗯第一个", "啊第二个")
    // while strictly rejecting dual-number conflicts ("第一个还是第二个") and negation ("别选第一个").
    if matches!(
        state,
        "command_palette" | "choosing_bot" | "choosing_bot_to_open" | "reviewing_needs_you"
    ) {
        if state != "choosing_bot_to_open"
            && matches!(
                norm.as_str(),
                "其他" | "其它" | "选其他" | "自己说" | "手动输入" | "自定义"
            )
        {
            return Some("其他".to_string());
        }
        if let Some(idx) = extract_unique_ordinal(&norm) {
            return match idx {
                0 if matches!(state, "command_palette" | "choosing_bot") => {
                    Some("查看待处理".to_string())
                }
                1 => Some("第一个".to_string()),
                2 => Some("第二个".to_string()),
                3 => Some("第三个".to_string()),
                4 => Some("第四个".to_string()),
                5 => Some("第五个".to_string()),
                6 => Some("第六个".to_string()),
                _ => None,
            };
        }
        match norm.as_str() {
            "1" => return Some("第一个".to_string()),
            "2" => return Some("第二个".to_string()),
            "3" => return Some("第三个".to_string()),
            "4" => return Some("第四个".to_string()),
            "5" => return Some("第五个".to_string()),
            "6" => return Some("第六个".to_string()),
            _ => {}
        }
    }

    // 6) Direct bot name selection in CommandPalette / ChoosingBot / ChoosingBotToOpen (P1-2: strict negation & dual-bot conflict guard)
    if matches!(
        state,
        "command_palette" | "choosing_bot" | "choosing_bot_to_open"
    ) {
        if matches!(norm.as_str(), "重说" | "重新说" | "重录") && state == "choosing_bot" {
            return Some("重说".to_string());
        }
        if has_negation_or_edit_intent(&norm) {
            return None;
        }
        if let Some(bot_key) = match_unique_bot_target(&norm, bots) {
            return Some(bot_key);
        }
    }

    None
}
