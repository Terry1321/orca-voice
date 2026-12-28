//! Cantonese for the fixed commands. A whole sentence becomes the Mandarin one that means the same, and
//! the plugins then decide as usual. Never for a sentence that sends: 「确认发送」 is the same in both.

/// The words of Cantonese that refuse, take back or ask to wait. They stop whatever they stand in.
pub const REFUSALS: &[&str] = &["唔", "咪", "冇", "算啦", "等阵", "等等先", "慢住"];
/// The same as sentences of their own.
pub const LONE_REFUSALS: &[&str] = &[
    "唔好", "唔使", "唔发", "咪", "咪发", "算啦", "唔要", "唔", "唔得", "唔系", "唔对", "唔可以", "唔好发", "唔使发", "唔好郁", "唔好啦", "唔要啦",
    "唔使啦", "唔好住", "咪住", "咪搞", "咪郁", "咪发住", "咪发送", "唔发送", "唔好发送", "等阵", "等等先", "慢住",
];

/// 「咪」 in a pet name refuses nothing.
pub fn refuses(norm: &str) -> bool {
    let norm = norm.replace("猫咪", "").replace("咪咪", "");
    REFUSALS.iter().any(|w| norm.contains(w))
}

const WHOLE: &[(&str, &str)] = &[
    ("向下碌", "往下滚"), ("往下碌", "往下滚"), ("行下碌", "往下滚"), ("向下陆", "往下滚"), ("向下辘", "往下滚"), ("碌下", "往下滚"), ("碌落去", "往下滚"), ("落去", "往下滚"), ("往下拉", "往下滚"), ("向下拉", "往下滚"),
    ("拉落去", "往下滚"), ("向上碌", "往上滚"), ("往上碌", "往上滚"), ("行上碌", "往上滚"), ("向上陆", "往上滚"), ("向上辘", "往上滚"), ("碌上去", "往上滚"), ("上去", "往上滚"), ("往上拉", "往上滚"), ("向上拉", "往上滚"),
    ("返到最底", "滚到底部"), ("返去最底", "滚到底部"), ("返到最下面", "滚到底部"), ("去到最底", "滚到底部"), ("碌到最底", "滚到底部"),
    ("返去最顶", "滚到顶部"), ("返到最顶", "滚到顶部"), ("返去最上面", "滚到顶部"), ("去到最顶", "滚到顶部"), ("碌到最顶", "滚到顶部"),
    ("睇下有咩需要我", "有什么需要我的"), ("有咩需要我", "有什么需要我的"), ("有咩要做", "有什么需要我的"), ("有咩要我做", "有什么需要我的"),
    ("睇下有咩要做", "有什么需要我的"), ("睇下有咩需要我做", "有什么需要我的"), ("有咩需要我做", "有什么需要我的"), ("睇待办", "看待办"), ("睇下待办", "看待办"),
    ("返主页", "返回主页"), ("番主页", "返回主页"), ("翻主页", "返回主页"), ("返去主页", "返回主页"), ("返首页", "返回主页"), ("返去首页", "返回主页"), ("返主菜单", "返回主页"),
    ("换第个机器人", "换机器人"), ("转机器人", "换机器人"), ("换个机器人", "换机器人"),
    ("讲句嘢", "说话"), ("讲嘢", "说话"), ("继续讲", "继续说"), ("接住讲", "继续说"), ("再讲多句", "继续说"), ("讲多句", "继续说"), ("重讲", "重说"), ("讲过", "重说"),
    ("闩咗呢个标签", "关闭当前标签"), ("关咗呢个标签", "关闭当前标签"),
];

/// Verbs that differ, in front of something both languages name alike.
const HEADS: &[(&str, &str)] = &[("关咗第", "关闭第"), ("闩咗第", "关闭第"), ("閂咗第", "关闭第"), ("闩第", "关闭第"), ("关咗标签", "关闭标签"), ("闩咗标签", "关闭标签")];
const PARTICLES: &[char] = &['啦', '喇', '呀', '吖', '啊', '㗎', '喎'];

/// The Mandarin command, if `norm` is a Cantonese one. The words are changed as a whole or not at all.
pub fn to_mandarin(norm: &str) -> Option<String> {
    let body = norm.strip_suffix(PARTICLES).unwrap_or(norm);
    let body = ["唔该帮我", "唔该", "麻烦你", "帮我"].iter().find_map(|p| body.strip_prefix(p)).unwrap_or(body);
    if let Some((_, meant)) = WHOLE.iter().find(|(said, _)| *said == body) {
        return Some(meant.to_string());
    }
    HEADS.iter().find_map(|(said, meant)| body.strip_prefix(said).map(|rest| format!("{meant}{rest}")))
}
