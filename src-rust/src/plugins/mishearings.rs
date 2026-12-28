//! What the recogniser writes for some phrases when they are clipped or spelled, measured on synthetic
//! voices. Tried only after the original words meant nothing, never for a command that sends.

/// The whole sentence, heard and meant.
const WHOLE: &[(&str, &str)] = &[
    ("到底不", "到底部"), ("到底步", "到底部"), ("到顶不", "到顶部"), ("到顶步", "到顶部"), ("道底部", "到底部"),
    ("网上", "往上"), ("网下", "往下"), ("大滚", "下滚"), ("网上管", "往上滚"), ("往上轨", "往上滚"), ("左单", "左边标签"), ("坐单标签", "左边标签"), ("微信到底不", "微信到底部"), ("填乳", "填入"), ("填住", "填入"), ("天入", "填入"), ("田入", "填入"), ("填路", "填入"),
    ("仅填住", "仅填入"), ("接微信", "切微信"), ("接浏览器", "切浏览器"), ("接文档", "切文档"), ("接文道", "切文档"),
    ("切文道", "切文档"), ("接欧卡", "切欧卡"), ("接wps", "切wps"), ("今填入", "仅填入"), ("金填入", "仅填入"), ("只填住", "只填入"),
];

/// Parts of a sentence, heard and meant.
const PARTS: &[(&str, &str)] = &[
    ("标前也", "标签页"), ("标前", "标签"), ("标千", "标签"), ("标钱", "标签"), ("表签", "标签"), ("标签业", "标签页"),
    ("下各", "下个"), ("上各", "上个"), ("上课标签", "上个标签"), ("天下个", "切下个"), ("三好标签", "三号标签"),
    ("坐干标签", "左边标签"), ("左干标签", "左边标签"), ("左干列表", "左边列表"), ("又感标签", "右边标签"), ("右感标签", "右边标签"), ("又敢标签", "右边标签"),
    ("数入况", "输入框"), ("书入况", "输入框"), ("输入况", "输入框"), ("输入款", "输入框"), ("收入款", "输入框"), ("书入框", "输入框"),
    ("数入框", "输入框"), ("据教", "聚焦"), ("据交", "聚焦"), ("剧交", "聚焦"), ("聚交", "聚焦"),
    ("网上滚", "往上滚"), ("网下滚", "往下滚"), ("往上关", "往上滚"), ("往下关", "往下滚"), ("列表网", "列表往"),
    ("绘画列表", "会话列表"), ("标好", "标号"), ("飚号", "标号"), ("彪号", "标号"), ("表号", "标号"), ("标耗", "标号"), ("边号", "编号"), ("变号", "编号"),
    ("鞭号", "编号"), ("编好", "编号"), ("收藏家", "收藏夹"), ("收藏价", "收藏夹"), ("收藏加", "收藏夹"), ("手藏夹", "收藏夹"),
    ("书千", "书签"), ("书前", "书签"), ("语音书入", "语音输入"), ("语音数入", "语音输入"), ("语音收入", "语音输入"),
    ("威信", "微信"), ("卫星找", "微信找"), ("流览器", "浏览器"), ("游览器", "浏览器"), ("流览气", "浏览器"),
    ("欧咖", "欧卡"), ("偶卡", "欧卡"), ("殴卡", "欧卡"), ("鸥卡", "欧卡"), ("呕卡", "欧卡"),
    ("文挡", "文档"), ("文当", "文档"), ("wups", "wps"), ("切rome", "切chrome"), ("接chrome", "切chrome"), ("切chme", "切chrome"),
];

/// Clipped openings that are ordinary words elsewhere; only the start of a sentence is looked at.
const HEADS: &[(&str, &str)] =
    &[("恢复他说", "回复他说"), ("恢复她说", "回复她说"), ("切换道", "切换到"), ("接到", "切到"), ("接回", "切回")];

/// The recogniser's slip inside free text, where no command word can show that something is wrong.
pub fn repair_query(text: &str) -> String {
    text.replace("天器", "天气")
}

pub fn repair(norm: &str, state: &str) -> Option<String> {
    if let Some((_, meant)) = WHOLE.iter().find(|(heard, _)| *heard == norm) {
        return Some(meant.to_string());
    }
    let mut out = norm.to_string();
    if state != super::PREVIEW_DRAFT {
        for (heard, meant) in HEADS {
            if let Some(rest) = out.strip_prefix(heard) {
                out = format!("{meant}{rest}");
            }
        }
        out = PARTS.iter().fold(out, |t, (heard, meant)| t.replace(heard, meant));
    }
    (out != norm).then_some(out)
}
