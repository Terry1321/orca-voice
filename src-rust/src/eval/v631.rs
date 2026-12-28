//! `--e2e-v631`: the tab, WeChat and bar phrases of v6.3.1.
use super::listener::{run_cases, Case, Listener};
use crate::config::AppConfig;
use crate::session::control::AppReadingMode;
use crate::session::VoiceState;

const PALETTE: VoiceState = VoiceState::CommandPalette;
const PICKER: VoiceState = VoiceState::ChoosingBotToOpen;
const PREVIEW: VoiceState = VoiceState::PreviewConfirm;
const WECHAT: VoiceState = VoiceState::ReadingApp(AppReadingMode::WeChat);
const BROWSER: VoiceState = VoiceState::ReadingApp(AppReadingMode::Browser);

const CASES: &[Case] = &[
    ("tab_next", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_next2", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_right", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_switch_next", &[PALETTE, BROWSER], Some("标签:next")),
    ("tab_prev", &[PALETTE, BROWSER], Some("标签:prev")),
    ("tab_prev2", &[PALETTE, BROWSER], Some("标签:prev")),
    ("tab_left", &[PALETTE, BROWSER], Some("标签:prev")),
    ("tab_1", &[PALETTE, BROWSER], Some("标签:1")),
    ("tab_2", &[PALETTE, BROWSER], Some("标签:2")),
    ("tab_3", &[PALETTE, BROWSER], Some("标签:3")),
    ("tab_4", &[PALETTE, BROWSER], Some("标签:4")),
    ("tab_5", &[PALETTE, BROWSER], Some("标签:5")),
    ("tab_6", &[PALETTE, BROWSER], Some("标签:6")),
    ("tab_7", &[PALETTE, BROWSER], Some("标签:7")),
    ("tab_8", &[PALETTE, BROWSER], Some("标签:8")),
    ("tab_no3", &[PALETTE, BROWSER], Some("标签:3")),
    ("tab_last", &[PALETTE, BROWSER], Some("标签:last")),
    ("wx_focus", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("wx_input", &[PALETTE, WECHAT, BROWSER], Some("微信操作:focus")),
    ("wx_focus_full", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("wx_click", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("wx_down", &[PALETTE, WECHAT], Some("微信操作:down")),
    ("wx_up", &[PALETTE, WECHAT], Some("微信操作:up")),
    ("wx_bottom", &[PALETTE, WECHAT], Some("微信操作:bottom")),
    ("wx_top", &[PALETTE, WECHAT], Some("微信操作:top")),
    ("bar_type", &[WECHAT], Some("微信操作:focus")),
    ("bar_down", &[WECHAT, BROWSER], Some("往下滚")),
    ("bar_up", &[WECHAT, BROWSER], Some("往上滚")),
    ("bar_bottom", &[WECHAT, BROWSER], Some("滚到底部")),
    ("bar_top", &[WECHAT, BROWSER], Some("滚到顶部")),
    ("bar_close", &[WECHAT, BROWSER], Some("关闭")),
    ("ord_1", &[PALETTE], Some("第一个")),
    ("ord_1", &[PICKER], Some("打开:1")),
    ("ord_3", &[PALETTE], Some("第三个")),
    ("ord_3", &[PICKER], Some("打开:3")),
    // Written after the grammar was fixed, to check it on phrases it was not tuned with.
    ("h_next", &[PALETTE, WECHAT], Some("标签:next")),
    ("h_next_p", &[PALETTE, BROWSER], Some("标签:next")),
    ("h_prev_p", &[PALETTE, BROWSER], Some("标签:prev")),
    ("h_2", &[PALETTE, BROWSER], Some("标签:2")),
    ("h_5", &[PALETTE, BROWSER], Some("标签:5")),
    ("h_last", &[PALETTE, BROWSER], Some("标签:last")),
    ("h_focus", &[PALETTE, WECHAT], Some("微信操作:focus")),
    ("h_down", &[PALETTE, WECHAT], Some("微信操作:down")),
    ("h_up", &[PALETTE, WECHAT], Some("微信操作:up")),
    ("h_bottom", &[PALETTE, BROWSER], Some("微信操作:bottom")),
    ("hn_1", &[PALETTE, PICKER, BROWSER], None),
    ("hn_2", &[PALETTE, WECHAT], None),
    ("hn_3", &[PALETTE, PICKER, BROWSER], None),
    ("hn_4", &[PALETTE, BROWSER], None),
    ("hn_5", &[PALETTE, WECHAT], None),
    ("hn_6", &[PALETTE, BROWSER], None),
    ("hn_7", &[PALETTE, PICKER, BROWSER], None),
    ("hn_8", &[PALETTE, WECHAT], None),
    ("hn_9", &[PALETTE, PICKER, BROWSER], None),
    // Forbidden or ambiguous places.
    ("wx_focus", &[BROWSER, PICKER, PREVIEW], None),
    ("tab_next", &[PICKER, PREVIEW], None),
    ("tab_1", &[PICKER, PREVIEW], None),
    ("tab_3", &[PICKER, PREVIEW], None),
    ("tab_last", &[PICKER, PREVIEW], None),
    ("wx_down", &[PICKER, PREVIEW], None),
    ("bar_type", &[BROWSER], None),
    // On a bar a number means what is on the screen (blueprint §八).
    ("ord_1", &[WECHAT], Some("wechat_open_visible_row:1")),
    ("ord_3", &[WECHAT], Some("wechat_open_visible_row:3")),
    ("ord_1", &[BROWSER], Some("click_number:1")),
    ("ord_3", &[BROWSER], Some("click_number:3")),
    ("neg_tab", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_tab_next", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_tab_3", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_focus", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_click", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_scroll", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_wx_down", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_chat_tab", &[PALETTE, PICKER, WECHAT, BROWSER], None),
    ("neg_chat_input", &[PALETTE, WECHAT, BROWSER], None),
];

/// Reads `test_audio/v631/<stem>_{normal,fast}.wav`.
pub fn run(cfg: &AppConfig) -> Result<(), String> {
    run_cases(&mut Listener::new(cfg)?, &AppConfig::test_audio_dir().join("v631"), CASES, "V631")
}
