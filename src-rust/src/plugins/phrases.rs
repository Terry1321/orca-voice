//! Words several plugins share: directions, numbers, and a command head followed by free text.
use crate::host::{normalize, strip_particle};

/// 「往下滚」 and its everyday variants, as `up`, `down`, `top` or `bottom`.
pub fn direction(body: &str) -> Option<&'static str> {
    let body = body.strip_prefix('把').unwrap_or(body);
    let body = ["一下", "一点", "一些", "一页"].iter().find_map(|s| body.strip_suffix(s)).unwrap_or(body);
    Some(match body {
        "上" | "往上" | "向上" | "网上" | "上滚" | "上翻" | "上页" | "上一页" | "上滑" | "上滚动" | "往上滚" | "往上翻"
        | "往上看" | "往上滑" | "往上滚动" | "往上翻页" | "向上滚" | "向上翻" | "向上滑" | "向上滚动" | "向上翻页" | "网上滚"
        | "网上翻" => "up",
        "下" | "往下" | "向下" | "下滚" | "下翻" | "下页" | "下一页" | "下滑" | "下滚动" | "翻页" | "往下滚" | "往下翻"
        | "往下看" | "往下滑" | "往下滚动" | "往下翻页" | "向下滚" | "向下翻" | "向下滑" | "向下滚动" | "向下翻页" => "down",
        "到顶" | "到顶部" | "滚到顶" | "滚到顶部" | "回到顶部" | "回顶部" | "最顶部" | "最上面" | "顶部" | "滚到最上面" | "翻到最上面"
        | "回到最上面" | "到最上面" | "翻到顶" | "翻到顶部" | "回到顶" | "滚到最顶部" | "翻到最顶部" => "top",
        "到底" | "到底部" | "滚到底" | "滚到底部" | "回到底部" | "回底部" | "最底部" | "最下面" | "底部" | "滚到最下面" | "翻到最下面"
        | "回到最下面" | "到最下面" | "翻到底" | "翻到底部" | "滚到最底部" | "翻到最底部" => "bottom",
        _ => return None,
    })
}

pub fn direction_label(direction: &str) -> &'static str {
    match direction {
        "up" => "向上翻页",
        "down" => "向下翻页",
        "top" => "滚到顶部",
        _ => "滚到底部",
    }
}

/// 1 to 99, in digits or characters.
pub fn number(s: &str) -> Option<usize> {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
        return s.parse().ok().filter(|n| (1..=99).contains(n));
    }
    let digit = |c: char| "一二三四五六七八九".chars().position(|d| d == c).map(|p| p + 1);
    match s.chars().collect::<Vec<_>>().as_slice() {
        ['两'] => Some(2),
        ['十'] => Some(10),
        [d] => digit(*d),
        ['十', d] => digit(*d).map(|d| 10 + d),
        [t, '十'] => digit(*t).map(|t| t * 10),
        [t, '十', d] => Some(digit(*t)? * 10 + digit(*d)?),
        _ => None,
    }
}

const CLICK_VERBS: &[&str] = &["点击", "点一下", "点开", "点", "打开", "选择", "选中", "选", "进入", "切换到", "切到", "切"];

/// 「第三个」, 「打开第三个」, 「点 3」, 「三号」. A bare number is not a command.
pub fn numbered_item(body: &str) -> Option<usize> {
    let verb = CLICK_VERBS.iter().find_map(|v| body.strip_prefix(v));
    let rest = verb.unwrap_or(body);
    let rest = ["的聊天", "聊天", "会话", "绘画", "的人", "人"].iter().find_map(|s| rest.strip_suffix(s)).unwrap_or(rest);
    let nth = rest.strip_prefix('第');
    let core = nth.unwrap_or(rest);
    let counted = core.strip_suffix(['个', '号', '行', '条', '位']);
    if (verb.is_none() || verb == Some("切")) && nth.is_none() && !core.ends_with('号') {
        return None;
    }
    number(counted.unwrap_or(core))
}

/// `numbered_item` as it is written when the word was clipped or misheard: 「第六格」, 「嗯第六个」, 「地六个」, 「6个」.
/// Only for lists where a wrong row can simply be left again. 「一个」 and 「两个」 are ordinary words.
pub fn loose_number(body: &str) -> Option<usize> {
    const COUNTERS: [char; 9] = ['个', '格', '课', '各', '歌', '哥', '号', '行', '条'];
    let body = body.strip_prefix(['嗯', '啊', '呃', '额', '哦', '那', '就', '其', '个', '点']).unwrap_or(body);
    let core = body.strip_suffix(COUNTERS)?;
    if let Some(n) = core.strip_prefix(['第', '地', '弟', '递', '帝']) {
        let alike = "溜刘留流柳伍午武拾".chars().zip([6, 6, 6, 6, 6, 5, 5, 5, 10]).find(|(c, _)| n == c.to_string());
        return number(n).or(alike.map(|(_, n)| n));
    }
    number(core).filter(|_| body.ends_with('个') && !matches!(core, "一" | "两" | "1"))
}

/// What follows `head` in the original text. Spaces and punctuation inside the head do not matter.
fn after_head<'a>(raw: &'a str, head: &str) -> Option<&'a str> {
    let mut want = head.chars();
    let mut next = want.next();
    for (i, c) in raw.char_indices() {
        let Some(w) = next else {
            return Some(raw[i..].trim_matches(|c: char| !c.is_alphanumeric() && !"（）()《》「」“”?？!！".contains(c)));
        };
        if !c.is_alphanumeric() {
            continue;
        }
        if c.to_lowercase().next() != Some(w) {
            return None;
        }
        next = want.next();
    }
    next.is_none().then_some("")
}

/// Free text after the first matching head. Polite openings belong to the command, not to the text.
pub fn after_any<'a>(raw: &'a str, heads: &[&str]) -> Option<&'a str> {
    let body = ["请帮我", "帮我", "给我", "请"].iter().find_map(|f| after_head(raw, f)).unwrap_or(raw);
    heads.iter().find_map(|h| after_head(body, h))
}

/// The text was really the rest of a remark (「搜索不了」), or the speaker took it back.
pub fn is_remark(text: &str) -> bool {
    const STARTS: &[&str] = &[
        "不", "没", "过", "框", "栏", "引擎", "结果", "功能", "里", "怎么没", "太", "满", "记录", "是", "了",
    ];
    const ENDS: &[&str] = &["吗", "算了", "取消", "不用了", "别搜了", "别打开", "等一下", "没有"];
    let t = normalize(text);
    let t = strip_particle(&t);
    STARTS.iter().any(|s| t.starts_with(s)) || ENDS.iter().any(|e| t.ends_with(e)) || text.contains(['?', '？'])
}
