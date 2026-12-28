//! CE-V631-1..7 (docs/V631_BROWSER_TAB_AND_WECHAT_CONTROL_CONTRACT.md).
use super::support::Desk;
use crate::host::planner::Decision;
use crate::plugins::orca::cards::{is_command_allowed_in_state, parse_spoken_card_command};
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::session::control::{control_label, AppReadingMode};
use crate::config::AppConfig;
use crate::daemon::bg::describe_cmd_receipt;
use crate::eval::default_eval_bots;
use crate::llama::LlamaServerManager;
use crate::session::{SessionEffect, VoiceState, VoiceStateMachine};
use crate::plugins::wechat::contacts::ContactBook;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FOCUS_CMD: &str = "微信操作:focus";
const PALETTE: &str = "command_palette";
const ORCA: &str = "reading_orca_chat";
const PICKER: &str = "choosing_bot_to_open";
const WECHAT: &str = "reading_wechat";
const BROWSER: &str = "reading_browser";
const CONTROL_STATES: [&str; 4] = [PALETTE, ORCA, WECHAT, BROWSER];
const WECHAT_BAR: VoiceState = VoiceState::ReadingApp(AppReadingMode::WeChat);
const BROWSER_BAR: VoiceState = VoiceState::ReadingApp(AppReadingMode::Browser);

fn catalog() -> SwitchCatalog {
    let json = r#"{"contacts":{"张三":{"alias":"老张"}},"work_groups":["示例研发群"]}"#;
    SwitchCatalog {
        contacts: ContactBook::parse(json).expect("contacts"),
        ..SwitchCatalog::default()
    }
}

fn decide(text: &str, state: &str) -> Option<String> {
    Desk::new(catalog()).command(text, state)
}

fn machine(continuous_secs: u64) -> VoiceStateMachine {
    let cfg = AppConfig {
        continuous_listen_sec: continuous_secs,
        ..AppConfig::default()
    };
    let bots = default_eval_bots(&cfg);
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg, llama, bots);
    sm.set_switch_catalog(Arc::new(catalog()));
    sm
}

fn in_bar(mode: AppReadingMode, secs: u64) -> VoiceStateMachine {
    let mut sm = machine(secs);
    sm.wake_command_palette(5, false, "test");
    sm.enter_reading_app(mode, "test");
    sm
}

fn control(act: SessionEffect) -> (u64, String, String, bool) {
    match act {
        SessionEffect::AppControl(r) => (r.epoch, r.target.id, r.action, r.raise),
        other => panic!("not a control request: {other:?}"),
    }
}

#[test]
fn ce_v631_1_commands_in_their_states_only() {
    for (text, want) in [
        ("下一个标签", "标签:next"),
        ("下个标签", "标签:next"),
        ("右边标签", "标签:next"),
        ("切下个标签", "标签:next"),
        ("切到下一个标签页。", "标签:next"),
        ("上一个标签", "标签:prev"),
        ("上个标签", "标签:prev"),
        ("左边标签", "标签:prev"),
        ("切上个标签", "标签:prev"),
        ("最后一个标签", "标签:last"),
        ("第一个标签", "标签:1"),
        ("第八个标签", "标签:8"),
        ("第3个标签", "标签:3"),
        ("一号标签", "标签:1"),
        ("八号标签", "标签:8"),
        ("打开第六个标签", "标签:6"),
        ("微信输入框", FOCUS_CMD),
        ("聚焦微信输入框", FOCUS_CMD),
        ("微信往上滚", "微信操作:up"),
        ("微信往下滚。", "微信操作:down"),
        ("微信到底部", "微信操作:bottom"),
        ("微信到顶部", "微信操作:top"),
        ("切到微信往下滚", "微信操作:down"),
    ] {
        for state in CONTROL_STATES {
            assert_eq!(decide(text, state).as_deref(), Some(want), "{text} @ {state}");
        }
        for state in [
            "standby", "listening", "listening_needs_you_custom", "preview_confirm", "choosing_bot", PICKER,
            "reviewing_needs_you", "confirming_needs_you_reply", "switching_app", "toast",
        ] {
            assert_eq!(decide(text, state), None, "{text} @ {state}");
        }
    }
    // Without the app name the phrase means the window in front, which is not WeChat in the browser bar.
    for text in ["聚焦输入框", "点输入框"] {
        for state in [PALETTE, ORCA, WECHAT] {
            assert_eq!(decide(text, state).as_deref(), Some(FOCUS_CMD), "{text} @ {state}");
        }
        assert_eq!(decide(text, BROWSER), None, "{text}");
    }
    assert_eq!(decide("准备打字", WECHAT).as_deref(), Some(FOCUS_CMD));
    for state in [PALETTE, ORCA, BROWSER] {
        assert_eq!(decide("准备打字", state), None, "{state}");
    }
    for state in [WECHAT, BROWSER] {
        for (text, want) in [
            ("上", "往上滚"), ("下", "往下滚"), ("往上滚", "往上滚"), ("往下滚", "往下滚"),
            ("到底部", "滚到底部"), ("到顶部", "滚到顶部"), ("关闭", "关闭"),
            ("切浏览器", "软件:browser"), ("切欧卡", "软件:orca"), ("切文档", "软件:wps"),
            ("切微信", "软件:wechat"), ("微信找张三", "微信找:0"),
        ] {
            assert_eq!(decide(text, state).as_deref(), Some(want), "{text} @ {state}");
        }
        // Nothing of the bot cards is reachable from an app bar.
        for text in ["切换机器人", "换一个", "发送", "确认发送"] {
            assert_eq!(decide(text, state), None, "{text} @ {state}");
        }
        for kw in ["切换机器人", "回复", "确认发送", "发送"] {
            assert!(!is_command_allowed_in_state(kw, state), "{kw} @ {state}");
        }
    }
}

#[test]
fn ce_v631_2_negations_questions_and_half_heard_phrases_do_nothing() {
    for text in [
        "别切标签", "不要切标签", "别切下一个标签", "不要下一个标签", "不用切第三个标签", "下一个标签吗",
        "不要聚焦输入框", "别点输入框", "别聚焦微信输入框", "不要点微信输入框", "别滚", "不要滚", "不要往下滚",
        "别往上滚", "微信别往下滚", "不要微信往下滚", "微信不要到底部", "别到底部", "先别准备打字", "取消切标签",
    ] {
        for state in [PALETTE, ORCA, PICKER, WECHAT, BROWSER] {
            // Not even when it sounds like one of the user's own recordings.
            for template in [None, Some("往下滚"), Some("第一个"), Some("关闭")] {
                assert_eq!(Desk::new(catalog()).command_or(text, template, state), None, "{text} @ {state}");
            }
            let decision = Desk::new(catalog()).decide(text, None, state);
            assert!(!matches!(decision, Decision::Unknown { worth_asking: true }), "{text} would be sent away");
        }
    }
    for text in [
        "标签", "切标签", "关闭标签", "第九个标签", "第十个标签", "第十一个标签", "第二十三个标签",
        "九号标签", "给这个客户打上标签", "我刚才在看下一个标签的内容", "输入框", "输入框在哪", "这个输入框坏了",
        "微信上", "微信下", "微信滚",
    ] {
        for state in [PALETTE, ORCA, BROWSER] {
            let got = decide(text, state);
            assert!(got.is_none() || got.as_deref() == Some("关闭"), "{text} @ {state}: {got:?}");
        }
    }
}

/// What the recogniser writes for a clipped word is read as the word; other nonsense is not.
#[test]
fn ce_v631_2b_known_mishearings_only() {
    for (text, want) in [
        ("下一个标千", Some("标签:next")),
        ("又敢标签", Some("标签:next")),
        ("聚焦数入况", Some(FOCUS_CMD)),
        ("第敢标签", None),
        ("三敢标签", None),
        ("今天天气", None),
        ("关于标签的讨论", None),
        ("上一标牌", None),
    ] {
        assert_eq!(decide(text, PALETTE).as_deref(), want, "{text}");
    }
}

/// 「第一个」..「第六个」 stay with the bots, and a tab sentence never selects one.
#[test]
fn ce_v631_3_ordinals_belong_to_the_bots() {
    for (i, n) in ["一", "二", "三", "四", "五", "六"].iter().enumerate() {
        let (bot, tab, i) = (format!("第{n}个"), format!("第{n}个标签"), i + 1);
        assert_eq!(decide(&bot, PALETTE).as_deref(), Some(bot.as_str()));
        assert_eq!(decide(&bot, PICKER), Some(format!("打开:{i}")));
        assert_eq!(decide(&tab, PALETTE), Some(format!("标签:{i}")));
        assert_eq!(decide(&tab, PICKER), None, "a tab phrase must not pick bot {n}");
        assert_eq!(decide(&format!("第{n}个标千"), PICKER), None);
        // On a bar the number is the one on the screen (blueprint §八).
        assert_eq!(decide(&bot, WECHAT), Some(format!("wechat_open_visible_row:{i}")));
        assert_eq!(decide(&bot, BROWSER), Some(format!("click_number:{i}")));
    }
}

/// Bots whose names contain our words stay reachable, as in v6.3.0.
#[test]
fn ce_v631_3c_bots_named_with_our_words() {
    for name in ["微信翻译", "微信首页助手", "输入框测试", "标签助理", "微信输入框"] {
        let desk = Desk::new(catalog()).with_bot_named(name);
        for text in [format!("打开{name}"), format!("切到{name}"), format!("帮我打开{name}吧")] {
            for state in [PALETTE, ORCA, PICKER] {
                assert_eq!(desk.command(&text, state), Some(format!("打开:{name}")), "{text} @ {state}");
            }
        }
        assert_eq!(desk.command(name, PALETTE).as_deref(), Some(name));
        // Our own commands still work next to such a bot, and half of one does not select it.
        for (text, want) in [
            ("下一个标签", Some("标签:next")),
            ("打开第一个标签", Some("标签:1")),
            ("微信往下滚", Some("微信操作:down")),
            ("第九个标签", None),
            ("微信往上呃滚", None),
            ("别的输入框", None),
        ] {
            assert_eq!(desk.command(text, PALETTE).as_deref(), want, "{text} beside {name}");
        }
    }
}

/// The scroll and picker words of the existing cards, and the tasks card in particular.
#[test]
fn ce_v631_3b_existing_cards_are_unchanged() {
    for (text, state, want) in [
        ("上", ORCA, "往上滚"), ("下", ORCA, "往下滚"), ("到底部", ORCA, "滚到底部"), ("到顶部", ORCA, "滚到顶部"),
        ("切换机器人", ORCA, "切换机器人"), ("关闭", ORCA, "关闭"),
        ("上", "reviewing_needs_you", "往上滚"), ("下", "reviewing_needs_you", "往下滚"),
        ("到底部", "reviewing_needs_you", "滚到底部"), ("关闭", "reviewing_needs_you", "关闭"),
        ("往下滚", PALETTE, "往下滚"), ("切换机器人", PALETTE, "切换机器人"),
    ] {
        assert_eq!(decide(text, state).as_deref(), Some(want), "{text} @ {state}");
        assert_eq!(parse_spoken_card_command(text, state).as_deref(), Some(want), "{text} @ {state}");
    }
    let mut sm = machine(0);
    sm.enter_reading_orca_chat(3, None, "test");
    let (_, act) = sm.on_command("往下滚", 3);
    assert!(matches!(act, SessionEffect::ScrollOrcaChat(_, "down")), "{act:?}");
    sm.state = VoiceState::ReviewingNeedsYou;
    let (_, act) = sm.on_command("往下滚", 3);
    assert!(matches!(act, SessionEffect::ScrollNeedsYou("down")), "{act:?}");
}

#[test]
fn ce_v631_4_commands_open_their_bar_and_stay_there() {
    for (kw, start, want_bar, target, action) in [
        ("标签:next", VoiceState::CommandPalette, BROWSER_BAR, "browser", "next"),
        ("标签:3", VoiceState::ReadingOrcaChat, BROWSER_BAR, "browser", "3"),
        ("标签:last", WECHAT_BAR, BROWSER_BAR, "browser", "last"),
        (FOCUS_CMD, VoiceState::CommandPalette, WECHAT_BAR, "wechat", "focus"),
        ("微信操作:down", BROWSER_BAR, WECHAT_BAR, "wechat", "down"),
    ] {
        // Operating commands open the bar also when continuous listening is off.
        for secs in [0, 15] {
            let mut sm = machine(secs);
            sm.wake_command_palette(1, false, "test");
            sm.state = start;
            let (changed, act) = sm.on_command(kw, 2);
            assert!(changed);
            assert_eq!(control(act), (2, target.to_string(), action.to_string(), true), "{kw}");
            assert_eq!((sm.state, sm.epoch), (VoiceState::SwitchingApp, 2));
            assert!(describe_cmd_receipt(kw, &sm).0.starts_with("正在"));
            // A result of another request or another epoch does not complete it.
            for (ep, name) in [(1, "app_control"), (2, "switch_app"), (2, "wechat_contact")] {
                assert!(!sm.on_orca_action_result(ep, name, true, "ok", "", "").0);
                assert_eq!(sm.state, VoiceState::SwitchingApp);
            }
            let (changed, receipt, warn) = sm.on_orca_action_result(2, "app_control", true, "ok", "", "第 3 / 5 个标签");
            assert_eq!((changed, receipt.as_str(), warn), (true, "第 3 / 5 个标签", false));
            assert_eq!((sm.state, sm.epoch), (want_bar, 2));
        }
    }
    // Inside the bar: same epoch, same state, and only named commands may raise the window.
    for (mode, kw, target, action, raise) in [
        (AppReadingMode::WeChat, "往下滚", "wechat", "down", false),
        (AppReadingMode::WeChat, "滚到底部", "wechat", "bottom", false),
        (AppReadingMode::WeChat, FOCUS_CMD, "wechat", "focus", true),
        (AppReadingMode::Browser, "往上滚", "browser", "up", false),
        (AppReadingMode::Browser, "滚到顶部", "browser", "top", false),
        (AppReadingMode::Browser, "标签:prev", "browser", "prev", true),
    ] {
        let mut sm = in_bar(mode, 0);
        let before = sm.state;
        let (changed, act) = sm.on_command(kw, sm.epoch);
        assert_eq!((changed, sm.state, sm.epoch), (false, before, 5));
        assert_eq!(control(act), (5, target.to_string(), action.to_string(), raise));
        assert_eq!(describe_cmd_receipt(kw, &sm).0, control_label(mode, action));
        // Failures and ends of the page are shown but keep the bar.
        for (ok, status, warn) in [(true, "ok", false), (true, "at_boundary", true), (false, "not_front", true)] {
            assert_eq!(sm.on_orca_action_result(5, "app_control", ok, status, "", "说明"), (false, "说明".to_string(), warn));
            assert_eq!(sm.state, before);
        }
    }
    // From the app bars to another app, and close.
    let mut sm = in_bar(AppReadingMode::WeChat, 15);
    assert!(matches!(sm.on_command("软件:orca", 6).1, SessionEffect::SwitchApp(6, _)));
    let mut sm = in_bar(AppReadingMode::Browser, 15);
    assert!(matches!(sm.on_command("微信找:0", 6).1, SessionEffect::OpenWechatContact(6, _, _)));
    let mut sm = in_bar(AppReadingMode::WeChat, 15);
    sm.on_command("关闭", 6);
    assert_eq!(sm.state, VoiceState::Standby);
}

#[test]
fn ce_v631_4b_idle_time_failure_and_late_results() {
    for (secs, idle) in [(0, 30), (15, 15), (30, 30)] {
        let mut sm = in_bar(AppReadingMode::WeChat, secs);
        let soon = Duration::from_secs(idle) - Duration::from_millis(500);
        sm.last_activity_at = Instant::now() - soon;
        sm.tick_at(Instant::now(), false);
        assert_eq!(sm.state, WECHAT_BAR, "{secs}");
        // Every action starts the time again.
        sm.on_command("往下滚", 5);
        sm.tick_at(Instant::now() + soon, false);
        assert_eq!(sm.state, WECHAT_BAR, "{secs}");
        sm.tick_at(Instant::now() + Duration::from_secs(idle + 1), false);
        assert_eq!(sm.state, VoiceState::Standby, "{secs}");
        assert!(sm.epoch > 5);
        // A result that arrives after the bar closed changes nothing.
        assert!(!sm.on_orca_action_result(5, "app_control", true, "ok", "", "迟到").0);
        assert_eq!(sm.state, VoiceState::Standby);
    }
    let mut sm = machine(15);
    sm.wake_command_palette(1, false, "test");
    sm.on_command(FOCUS_CMD, 2);
    let hint = "当前微信未打开聊天输入框";
    assert!(sm.on_orca_action_result(2, "app_control", false, "no_input_box", "", hint).0);
    assert_eq!((sm.state, sm.toast_ok, sm.toast_text.as_str()), (VoiceState::Toast, false, hint));
    let mut sm = machine(15);
    sm.wake_command_palette(1, false, "test");
    sm.on_command("标签:next", 2);
    sm.tick_at(Instant::now() + Duration::from_millis(6500), false);
    assert_eq!((sm.state, sm.toast_ok), (VoiceState::Toast, false));
    assert!(!sm.on_orca_action_result(2, "app_control", true, "ok", "", "").0);
    assert!(!sm.toast_ok);
    // Not while dictating or confirming.
    for state in [VoiceState::Listening, VoiceState::PreviewConfirm, VoiceState::ReviewingNeedsYou, VoiceState::ChoosingBotToOpen] {
        for kw in ["标签:next", FOCUS_CMD, "微信操作:down"] {
            let mut sm = machine(15);
            sm.state = state;
            let (changed, act) = sm.on_command(kw, 9);
            assert!(!changed && matches!(act, SessionEffect::None) && sm.state == state, "{kw} @ {state:?}");
        }
    }
}

/// C# source without line comments.
fn code_of(src: &str) -> String {
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every WeChat file, including ones added later: no confirm key, no text, no way to send.
/// The behaviour itself is covered by `OrcaVoice.exe --selftest-wechat`.
#[test]
fn ce_v631_7_wechat_code_cannot_send() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src-ui");
    let mut sources = BTreeMap::new();
    for entry in std::fs::read_dir(dir).expect("src-ui").flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".cs") {
            sources.insert(name, code_of(&std::fs::read_to_string(entry.path()).expect("read")));
        }
    }
    let wechat: Vec<_> = sources.iter().filter(|(n, _)| n.starts_with("WeChat")).collect();
    assert!(wechat.len() >= 8, "{}", wechat.len());
    for (name, code) in &wechat {
        let lower = code.to_lowercase();
        for banned in ["vk_return", "0x0d", "0x1c", "\\r", "sendkeys", "keybd_event", "keyeventf_unicode", "invokepattern", "postmessage", "sendmessage", "wm_key", "wm_char"] {
            // The self-test may name what it forbids.
            assert!(!lower.contains(banned) || (*name == "WeChatSelfTest.cs" && !banned.contains("0x") && banned != "vk_return"), "{banned} in {name}");
        }
    }
    // The new WeChat code has no keyboard and no clipboard at all.
    for name in ["WeChatChatActions.cs", "WeChatChatLayout.cs"] {
        for banned in ["VK_", "NativeInput.Chord", "SendInput", "Clipboard", "Paste", "SetFocus", "ValuePattern"] {
            assert!(!sources[name].contains(banned), "{banned} in {name}");
        }
    }
    // One click exists, and it goes to the checked point.
    let actions = &sources["WeChatChatActions.cs"];
    assert_eq!(actions.matches("chat.Click(").count(), 1);
    assert!(actions.contains("chat.Click(layout.Focus)"));
    // Shared input code: no Enter in any form, and the only posted message is the wheel.
    for name in ["NativeInput.cs", "WheelScroll.cs", "BrowserTabBridge.cs", "AppWindowBridge.cs"] {
        let lower = sources[name].to_lowercase();
        for banned in ["vk_return", "0x0d", "0x1c", "sendkeys", "keyeventf_unicode", "wm_key", "wm_char"] {
            assert!(!lower.contains(banned), "{banned} in {name}");
        }
        assert!(name == "WheelScroll.cs" || !sources[name].contains("PostMessage"), "{name}");
    }
    let wheel = &sources["WheelScroll.cs"];
    assert_eq!(wheel.matches("PostMessage(").count(), 2, "declaration and one call");
    assert!(wheel.contains("PostMessage(Window, WM_MOUSEWHEEL,"));
    assert_eq!(wheel.matches("WM_MOUSEWHEEL = 0x020A").count(), 1);
}
