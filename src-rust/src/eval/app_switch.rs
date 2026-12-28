//! `--e2e-app-switch`: 「切到微信」 and the like, and that nothing of it works where a message is confirmed.
use super::listener::{run_cases, Case, Listener};
use crate::config::AppConfig;
use crate::plugins::wechat::contacts::ContactBook;
use crate::session::VoiceState;

const CONTACTS: &str =
    r#"{"contacts":[{"wechat_name":"张三","aliases":["三哥"]}],"groups":["示例研发群"]}"#;
const P: &[VoiceState] = &[VoiceState::CommandPalette];
/// Cards on which something is about to be sent.
const CONFIRM: &[VoiceState] = &[VoiceState::PreviewConfirm, VoiceState::PreviewWeChatDraft];
const BOTH: &[VoiceState] = &[VoiceState::CommandPalette, VoiceState::PreviewConfirm, VoiceState::PreviewWeChatDraft];

const CASES: &[Case] = &[
    ("open_wechat", P, Some("软件:wechat")),
    ("open_wechat", CONFIRM, None),
    ("switch_wechat", P, Some("软件:wechat")),
    ("switch_wechat", CONFIRM, None),
    ("goto_wechat", P, Some("软件:wechat")),
    ("goto_wechat", CONFIRM, None),
    ("open_browser", P, Some("软件:browser")),
    ("open_browser", CONFIRM, None),
    ("switch_browser", P, Some("软件:browser")),
    ("switch_browser", CONFIRM, None),
    ("open_orca", P, Some("软件:orca")),
    ("open_orca", CONFIRM, None),
    ("switch_orca", P, Some("软件:orca")),
    ("switch_orca", CONFIRM, None),
    ("back_orca", P, Some("软件:orca")),
    ("back_orca", CONFIRM, None),
    ("open_doc", P, Some("软件:wps")),
    ("open_doc", CONFIRM, None),
    ("switch_doc", P, Some("软件:wps")),
    ("switch_doc", CONFIRM, None),
    ("open_wps", P, Some("软件:wps")),
    ("open_wps", CONFIRM, None),
    ("back_desktop", P, Some("软件:desktop")),
    ("back_desktop", CONFIRM, None),
    ("show_desktop", P, Some("软件:desktop")),
    ("show_desktop", CONFIRM, None),
    ("find_zhangsan", P, Some("微信找:0")),
    ("find_zhangsan", CONFIRM, None),
    ("open_find_zhangsan", P, Some("微信找:0")),
    ("open_find_zhangsan", CONFIRM, None),
    ("chat_zhangsan", P, Some("微信找:0")),
    ("chat_zhangsan", CONFIRM, None),
    ("neg_dont_open_wechat", BOTH, None),
    ("neg_dont_switch_browser", BOTH, None),
    ("neg_wechat_file", BOTH, None),
    ("neg_browser_broken", BOTH, None),
    ("neg_dont_find", BOTH, None),
    ("neg_open_wechat_file", BOTH, None),
];

/// Reads `test_audio/app_switch/<stem>_{normal,fast}.wav`.
pub fn run(cfg: &AppConfig) -> Result<(), String> {
    let mut who = Listener::new(cfg)?;
    who.catalog.contacts = ContactBook::parse(CONTACTS)?;
    run_cases(&mut who, &AppConfig::test_audio_dir().join("app_switch"), CASES, "AppSwitch")
}
