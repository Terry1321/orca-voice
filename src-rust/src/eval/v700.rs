//! `--e2e-v700`: lists, numbers, bookmarks, search, and writing to WeChat with a spoken confirmation.
use super::listener::{run_cases, Case, Listener};
use crate::config::AppConfig;
use crate::session::control::AppReadingMode;
use crate::session::VoiceState;

const PALETTE: VoiceState = VoiceState::CommandPalette;
const PICKER: VoiceState = VoiceState::ChoosingBotToOpen;
const WECHAT: VoiceState = VoiceState::ReadingApp(AppReadingMode::WeChat);
const BROWSER: VoiceState = VoiceState::ReadingApp(AppReadingMode::Browser);
const SCREEN: VoiceState = VoiceState::ReadingApp(AppReadingMode::Screen);
const DRAFT: VoiceState = VoiceState::PreviewWeChatDraft;
const BOT_DRAFT: VoiceState = VoiceState::PreviewConfirm;
const DESK: &[VoiceState] = &[PALETTE, WECHAT, BROWSER, SCREEN];

const CASES: &[Case] = &[
    ("list_up", &[PALETTE, WECHAT], Some("wechat_list_scroll:up")),
    ("list_down", &[PALETTE, WECHAT], Some("wechat_list_scroll:down")),
    ("list_scroll_down", &[PALETTE, WECHAT], Some("wechat_list_scroll:down")),
    ("list_scroll_up", &[PALETTE, WECHAT], Some("wechat_list_scroll:up")),
    ("people_down", &[WECHAT], Some("wechat_list_scroll:down")),
    ("list_top", &[WECHAT], Some("wechat_list_scroll:top")),
    ("list_bottom", &[WECHAT], Some("wechat_list_scroll:bottom")),
    ("list_down", &[SCREEN], Some("scroll_region:down@left")),
    ("open_1", &[WECHAT], Some("wechat_open_visible_row:1")),
    ("open_2", &[WECHAT], Some("wechat_open_visible_row:2")),
    ("open_5", &[WECHAT], Some("wechat_open_visible_row:5")),
    ("open_12", &[WECHAT], Some("wechat_open_visible_row:12")),
    ("click_3", &[WECHAT], Some("wechat_open_visible_row:3")),
    ("click_3ge", &[WECHAT], Some("wechat_open_visible_row:3")),
    ("pick_5", &[WECHAT], Some("wechat_open_visible_row:5")),
    ("open_2", &[BROWSER, SCREEN], Some("click_number:2")),
    ("click_3", &[BROWSER, SCREEN], Some("click_number:3")),
    ("click_18", &[BROWSER, SCREEN], Some("click_number:18")),
    ("num_show", DESK, Some("show_numbers")),
    ("num_show2", DESK, Some("show_numbers")),
    ("num_show3", DESK, Some("show_numbers")),
    ("num_hide", DESK, Some("hide_numbers")),
    ("new_tab", DESK, Some("new_tab")),
    ("new_tab2", DESK, Some("new_tab")),
    ("search_weather", &[PALETTE, BROWSER], Some("search_web:天气")),
    ("search_holiday", &[PALETTE, BROWSER], Some("search_web:元旦放假")),
    ("search_train", &[PALETTE, BROWSER], Some("search_web:高铁时刻表")),
    ("search_baidu", DESK, Some("search_web:天气预报")),
    ("search_browser", DESK, Some("search_web:天气")),
    // What is said to WeChat may be meant for a person.
    ("search_weather", &[DRAFT], None),
    ("url_zhihu", &[PALETTE, BROWSER], Some("open_url:https://www.zhihu.com/")),
    ("url_github", &[PALETTE, BROWSER], Some("open_url:https://github.com/")),
    ("app_wps", &[PALETTE, WECHAT], Some("软件:wps")),
    ("app_chrome", &[PALETTE, WECHAT], Some("软件:browser")),
    ("app_orca", &[PALETTE, BROWSER], Some("软件:orca")),
    ("app_desktop", &[PALETTE, BROWSER], Some("软件:desktop")),
    ("dictate", &[WECHAT], Some("微信写:")),
    ("dictate2", &[WECHAT], Some("微信写:")),
    ("dictate3", &[WECHAT], Some("微信写:")),
    ("reply", &[WECHAT], Some("微信写:")),
    ("speak", &[WECHAT], Some("微信写:")),
    ("reply_text", &[WECHAT], Some("微信写:我晚点到")),
    ("reply_text", &[BROWSER], None),
    ("fill", &[DRAFT], Some("填入")),
    ("fill2", &[DRAFT], Some("填入")),
    ("send", &[DRAFT, BOT_DRAFT], Some("确认发送")),
    ("send", DESK, None),
    ("again", &[DRAFT, BOT_DRAFT], Some("重说")),
    ("voice_search", &[PALETTE, BROWSER], Some("语音搜索")),
    ("search_bare", &[BROWSER], Some("语音搜索")),
    ("two_step", &[PALETTE, WECHAT], Some("wechat_list_scroll:down+wechat_open_visible_row:2")),
    ("needs_you", &[PALETTE], Some("查看待处理")),
    ("scroll_up", &[WECHAT, BROWSER], Some("往上滚")),
    ("scroll_down", &[WECHAT, BROWSER], Some("往下滚")),
    ("scroll_down", &[SCREEN], Some("scroll_region:down")),
    ("one_up", &[WECHAT, BROWSER], Some("往上滚")),
    ("one_down", &[WECHAT, BROWSER], Some("往下滚")),
    ("to_bottom", &[WECHAT, BROWSER], Some("滚到底部")),
    ("to_top", &[WECHAT, BROWSER], Some("滚到顶部")),
    ("close", &[PALETTE, WECHAT, BROWSER, SCREEN, DRAFT], Some("关闭")),
    ("switch_bot", &[PALETTE], Some("切换机器人")),
    ("ord_1", &[PALETTE], Some("第一个")),
    ("ord_2", &[PALETTE], Some("第二个")),
    ("ord_3", &[PALETTE], Some("第三个")),
    ("ord_4", &[PALETTE], Some("第四个")),
    ("ord_5", &[PALETTE], Some("第五个")),
    ("ord_6", &[PALETTE], Some("第六个")),
    ("ord_2", &[PICKER], Some("打开:2")),
    ("ord_6", &[WECHAT], Some("wechat_open_visible_row:6")),
    ("neg_send", &[DRAFT, BOT_DRAFT], None),
    ("neg_send_q", &[DRAFT, BOT_DRAFT], None),
    ("neg_send_bare", &[DRAFT, BOT_DRAFT], None),
    ("neg_send_check", &[DRAFT, BOT_DRAFT], None),
    ("neg_click", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_open", &[PALETTE, WECHAT, BROWSER], None),
    ("neg_search", &[PALETTE, BROWSER], None),
    ("neg_num", DESK, None),
    ("neg_list", &[PALETTE, WECHAT, SCREEN], None),
    ("neg_dictate", &[WECHAT], None),
    ("neg_fill", &[DRAFT], None),
    ("neg_search_talk", &[PALETTE, BROWSER], None),
    ("neg_num_talk", DESK, None),
    ("neg_reply_talk", &[WECHAT, PALETTE], None),
    ("neg_bm_talk", &[PALETTE, BROWSER], None),
    ("neg_chat", &[PALETTE, WECHAT, BROWSER, SCREEN, DRAFT], None),
    ("neg_chat2", &[PALETTE, WECHAT, BROWSER, SCREEN, DRAFT], None),
];

/// Reads `test_audio/v700/<stem>_{normal,fast}.wav`.
pub fn run(cfg: &AppConfig) -> Result<(), String> {
    run_cases(&mut Listener::new(cfg)?, &AppConfig::test_audio_dir().join("v700"), CASES, "V700")
}
