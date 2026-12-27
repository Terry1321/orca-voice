//! CE-V631-1..7 (docs/V631_BROWSER_TAB_AND_WECHAT_CONTROL_CONTRACT.md).
use crate::app_control::{control_for_kws, mentions_control, AppReadingMode, FOCUS_CMD};
use crate::app_retry::{resolve_retry, worth_retry, AppRetry, FinishedRetry, RetryGate, QUIET_FRAMES};
use crate::app_switch::{arbitrate_switch, normalize_name, SwitchArbitration, SwitchCatalog};
use crate::card_arbitration::{
    arbitrate_card_final_command_v613_with_bots, CardArbitrationOutcome,
};
use crate::command_parser::{is_bot_name_command, is_command_allowed_in_state, parse_spoken_card_command};
use crate::config::AppConfig;
use crate::daemon_bg::describe_cmd_receipt;
use crate::e2e_harness::default_eval_bots;
use crate::llama::LlamaServerManager;
use crate::state_machine::{KwsDispatchAction, VoiceState, VoiceStateMachine};
use crate::state_machine_control::control_label;
use crate::wechat_contacts::ContactBook;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

fn run(text: &str, kws: Option<&str>, state: &str) -> SwitchArbitration {
    arbitrate_switch(text, kws, state, &catalog(), &default_eval_bots(&AppConfig::default()))
}

fn command(text: &str, state: &str) -> Option<String> {
    match run(text, None, state) {
        SwitchArbitration::Command(c, _) => Some(c),
        _ => None,
    }
}

/// The whole decision at the end of an utterance, as the audio pipeline makes it.
fn decide(text: &str, state: &str) -> Option<String> {
    match run(text, None, state) {
        SwitchArbitration::Command(c, _) => return Some(c),
        SwitchArbitration::Block | SwitchArbitration::Unclear => return None,
        SwitchArbitration::Pass => {}
    }
    let bots = default_eval_bots(&AppConfig::default());
    match arbitrate_card_final_command_v613_with_bots(
        text, &[], &[], None, None, None, None, None, state, &bots,
    ) {
        CardArbitrationOutcome::Command(c, _) => Some(c),
        _ => None,
    }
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

fn control(act: KwsDispatchAction) -> (u64, String, String, bool) {
    match act {
        KwsDispatchAction::AppControl(r) => (r.epoch, r.target.id, r.action, r.raise),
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
            assert_eq!(command(text, state).as_deref(), Some(want), "{text} @ {state}");
            assert!(is_command_allowed_in_state(want, state));
        }
        for state in [
            "standby", "listening", "listening_needs_you_custom", "preview_confirm", "choosing_bot", PICKER,
            "reviewing_needs_you", "confirming_needs_you_reply", "switching_app", "toast",
        ] {
            assert_eq!(command(text, state), None, "{text} @ {state}");
            assert!(!is_command_allowed_in_state(want, state), "{want} @ {state}");
        }
    }
    // Without the app name the phrase means the window in front, which is not WeChat in the browser bar.
    for text in ["聚焦输入框", "点输入框"] {
        for state in [PALETTE, ORCA, WECHAT] {
            assert_eq!(command(text, state).as_deref(), Some(FOCUS_CMD), "{text} @ {state}");
        }
        assert_eq!(decide(text, BROWSER), None, "{text}");
    }
    assert_eq!(command("准备打字", WECHAT).as_deref(), Some(FOCUS_CMD));
    for state in [PALETTE, ORCA, BROWSER] {
        assert_eq!(command("准备打字", state), None, "{state}");
    }
    for state in [WECHAT, BROWSER] {
        for (text, want) in [
            ("上", "往上滚"), ("下", "往下滚"), ("往上滚", "往上滚"), ("往下滚", "往下滚"),
            ("到底部", "滚到底部"), ("到顶部", "滚到顶部"), ("关闭", "关闭"),
            ("切浏览器", "软件:browser"), ("切欧卡", "软件:orca"), ("切文档", "软件:wps"),
            ("切微信", "软件:wechat"), ("微信找张三", "微信找:0"),
        ] {
            assert_eq!(decide(text, state).as_deref(), Some(want), "{text} @ {state}");
            assert!(is_command_allowed_in_state(want, state), "{want} @ {state}");
        }
        // Nothing of the bot cards is reachable from an app bar.
        for text in ["第一个", "第六个", "打开主助理", "切换机器人", "换一个", "回复", "发送", "确认发送", "说话"] {
            assert_eq!(decide(text, state), None, "{text} @ {state}");
        }
        for kw in ["第一个", "切换机器人", "回复", "确认发送", "发送"] {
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
            for kws in [None, Some("标签:next"), Some(FOCUS_CMD), Some("微信操作:down")] {
                let got = run(text, kws, state);
                assert!(!matches!(got, SwitchArbitration::Command(..)), "{text} {kws:?} @ {state}: {got:?}");
            }
            assert_eq!(decide(text, state), None, "{text} @ {state}");
            assert!(!worth_retry(text, state, 16000, &catalog()), "{text}");
        }
    }
    for text in [
        "标签", "切标签", "新标签", "关闭标签", "第九个标签", "第十个标签", "第十一个标签", "第二十三个标签",
        "九号标签", "给这个客户打上标签", "我刚才在看下一个标签的内容", "输入框", "输入框在哪", "这个输入框坏了",
        "微信上", "微信下", "微信滚", "又敢标签",
    ] {
        for state in [PALETTE, ORCA, BROWSER] {
            let got = decide(text, state);
            assert!(got.is_none() || got.as_deref() == Some("关闭"), "{text} @ {state}: {got:?}");
        }
    }
}

/// A keyword hit alone never acts. It only confirms a text that is one known mishearing away.
#[test]
fn ce_v631_2b_keyword_hits_only_confirm() {
    let next = Some("标签:next");
    for text in ["", "今天天气", "打开主助理", "第一个", "关于标签的讨论", "上一标牌"] {
        let got = run(text, next, PALETTE);
        assert!(!matches!(got, SwitchArbitration::Command(..)), "{text}: {got:?}");
    }
    for (text, kws, want) in [
        ("下一个标千", next, Some("标签:next")),
        ("又敢标签", next, Some("标签:next")),
        ("上个标签", next, Some("标签:prev")),
        ("左敢标签", next, None),
        ("第敢标签", next, None),
        ("三敢标签", next, None),
        ("又敢标签", Some("标签:3"), None),
        ("聚焦数入况", Some(FOCUS_CMD), Some(FOCUS_CMD)),
        ("微信到底部", Some("微信操作:top"), Some("微信操作:top")),
        ("微信往下滚", Some("微信操作:up"), Some("微信操作:down")),
    ] {
        let got = match run(text, kws, PALETTE) {
            SwitchArbitration::Command(c, _) => Some(c),
            _ => None,
        };
        assert_eq!(got.as_deref(), want, "{text} {kws:?}");
    }
    assert_eq!(run("又敢标签", None, PALETTE), SwitchArbitration::Unclear);
}

/// 「第一个」..「第六个」 stay with the bots, and a tab sentence never selects one.
#[test]
fn ce_v631_3_ordinals_belong_to_the_bots() {
    let numbers = ["一", "二", "三", "四", "五", "六"];
    for (i, n) in numbers.iter().enumerate() {
        let (bot, tab) = (format!("第{n}个"), format!("第{n}个标签"));
        for state in [PALETTE, PICKER] {
            assert_eq!(run(&bot, None, state), SwitchArbitration::Pass, "{bot} @ {state}");
            assert_eq!(decide(&bot, state).as_deref(), Some(bot.as_str()), "{bot} @ {state}");
            // Even when the spotter also heard the longer phrase.
            let with_hit = run(&bot, Some(&format!("标签:{}", i + 1)), state);
            assert!(!matches!(with_hit, SwitchArbitration::Command(..)), "{bot} @ {state}");
        }
        assert_eq!(decide(&tab, PALETTE), Some(format!("标签:{}", i + 1)));
        assert_eq!(decide(&tab, PICKER), None, "a tab phrase must not pick bot {n}");
        assert_eq!(decide(&format!("第{n}个标千"), PICKER), None);
    }
    // A bot may have the word in its name.
    let mut bots = default_eval_bots(&AppConfig::default());
    bots[0].name = "标签助理".to_string();
    assert_eq!(arbitrate_switch("打开标签助理", None, PALETTE, &catalog(), &bots), SwitchArbitration::Pass);
    assert!(!mentions_control("打开标签助理", &bots) && mentions_control("打开标签", &bots));
}

/// Bots whose names contain our words stay reachable, as in v6.3.0.
#[test]
fn ce_v631_3c_bots_named_with_our_words() {
    let kws = [None, Some("微信操作:down"), Some(FOCUS_CMD), Some("标签:next")];
    for name in ["微信翻译", "微信首页助手", "输入框测试", "标签助理", "微信输入框"] {
        let mut bots = default_eval_bots(&AppConfig::default());
        bots[0].name = name.to_string();
        for text in [format!("打开{name}"), format!("切到{name}"), format!("帮我打开{name}吧"), name.to_string()] {
            for state in [PALETTE, ORCA, PICKER] {
                for hit in kws {
                    let got = arbitrate_switch(&text, hit, state, &catalog(), &bots);
                    assert_eq!(got, SwitchArbitration::Pass, "{text} {hit:?} @ {state}");
                }
            }
        }
        let opened = arbitrate_card_final_command_v613_with_bots(
            &format!("打开{name}"), &[], &[], None, None, None, None, None, PALETTE, &bots,
        );
        assert!(matches!(&opened, CardArbitrationOutcome::Command(c, _) if *c == format!("打开:{name}")), "{opened:?}");
        // The app bars know no bots, and our own commands still work next to such a bot.
        let run = |text: &str, state| arbitrate_switch(text, None, state, &catalog(), &bots);
        for (text, want) in [("下一个标签", "标签:next"), ("打开第一个标签", "标签:1"), ("微信往下滚", "微信操作:down")] {
            assert!(matches!(run(text, PALETTE), SwitchArbitration::Command(c, _) if c == want), "{text} beside {name}");
        }
        for text in ["第九个标签", "第一个标千", "微信往上呃滚", "别的输入框"] {
            let got = run(text, PALETTE);
            assert!(matches!(got, SwitchArbitration::Unclear | SwitchArbitration::Block), "{text} beside {name}: {got:?}");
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
    let (_, act) = sm.on_kws_command("往下滚", 3);
    assert!(matches!(act, KwsDispatchAction::ScrollOrcaChat(_, "down")), "{act:?}");
    sm.state = VoiceState::ReviewingNeedsYou;
    let (_, act) = sm.on_kws_command("往下滚", 3);
    assert!(matches!(act, KwsDispatchAction::ScrollNeedsYou("down")), "{act:?}");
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
            assert!(sm.control_leaves_card(kw));
            let (changed, act) = sm.on_kws_command(kw, 2);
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
        assert!(!sm.control_leaves_card(kw));
        let before = sm.state;
        let (changed, act) = sm.on_kws_command(kw, sm.epoch);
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
    assert!(matches!(sm.on_kws_command("软件:orca", 6).1, KwsDispatchAction::SwitchApp(6, _)));
    let mut sm = in_bar(AppReadingMode::Browser, 15);
    assert!(matches!(sm.on_kws_command("微信找:0", 6).1, KwsDispatchAction::OpenWechatContact(6, _, _)));
    let mut sm = in_bar(AppReadingMode::WeChat, 15);
    sm.on_kws_command("关闭", 6);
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
        sm.on_kws_command("往下滚", 5);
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
    sm.on_kws_command(FOCUS_CMD, 2);
    let hint = "当前微信未打开聊天输入框";
    assert!(sm.on_orca_action_result(2, "app_control", false, "no_input_box", "", hint).0);
    assert_eq!((sm.state, sm.toast_ok, sm.toast_text.as_str()), (VoiceState::Toast, false, hint));
    let mut sm = machine(15);
    sm.wake_command_palette(1, false, "test");
    sm.on_kws_command("标签:next", 2);
    sm.tick_at(Instant::now() + Duration::from_millis(6500), false);
    assert_eq!((sm.state, sm.toast_ok), (VoiceState::Toast, false));
    assert!(!sm.on_orca_action_result(2, "app_control", true, "ok", "", "").0);
    assert!(!sm.toast_ok);
    // Not while dictating or confirming.
    for state in [VoiceState::Listening, VoiceState::PreviewConfirm, VoiceState::ReviewingNeedsYou, VoiceState::ChoosingBotToOpen] {
        for kw in ["标签:next", FOCUS_CMD, "微信操作:down"] {
            let mut sm = machine(15);
            sm.state = state;
            let (changed, act) = sm.on_kws_command(kw, 9);
            assert!(!changed && matches!(act, KwsDispatchAction::None) && sm.state == state, "{kw} @ {state:?}");
        }
    }
}

#[test]
fn ce_v631_5_second_transcription_and_new_speech() {
    let bots = default_eval_bots(&AppConfig::default());
    let retry = |heard: &str, kws: Option<&str>, state| AppRetry {
        seq: 1,
        state,
        heard: heard.to_string(),
        kws: kws.map(str::to_string),
        samples: vec![0.0; 16000],
    };
    let ask = |heard: &str, kws, state, text: &str| resolve_retry(text, &retry(heard, kws, state), &catalog(), &bots);
    let palette = VoiceState::CommandPalette;
    assert!(worth_retry("又敢标签", PALETTE, 16000, &catalog()));
    assert!(worth_retry("据教书输入框啊啊", PALETTE, 16000, &catalog()), "names our noun");
    assert_eq!(ask("又敢标签", None, palette, "右边标签。").as_deref(), Some("标签:next"));
    assert_eq!(ask("网上", None, WECHAT_BAR, "聚焦输入框").as_deref(), Some(FOCUS_CMD));
    // One mishearing alone is not enough; two sources that agree are.
    assert_eq!(ask("鱼", None, palette, "下一个标前"), None);
    assert_eq!(ask("鱼", Some("标签:next"), palette, "下一个标前").as_deref(), Some("标签:next"));
    assert_eq!(ask("鱼", Some("标签:prev"), palette, "下一个标前"), None);
    // Either transcript can veto; other states and other commands stay out.
    assert_eq!(ask("别切标签", None, palette, "切下个标签"), None);
    assert_eq!(ask("鱼", None, palette, "别切下个标签"), None);
    for state in [VoiceState::ChoosingBotToOpen, VoiceState::Listening, VoiceState::PreviewConfirm, VoiceState::ReviewingNeedsYou] {
        assert_eq!(ask("鱼", None, state, "下一个标签"), None, "{state:?}");
        assert_eq!(ask("鱼", Some("标签:next"), state, "下一个标前"), None, "{state:?}");
    }
    for text in ["往下滚", "关闭", "第一个", "确认发送", "微信找张三"] {
        assert_eq!(ask("鱼", None, WECHAT_BAR, text), None, "{text}");
    }

    // The result is void once the user speaks again, whatever the command is.
    for speaks_again in [false, true] {
        let t0 = Instant::now();
        let mut gate = RetryGate::default();
        gate.on_frame(true, 0.01);
        gate.begin_sentence(t0);
        gate.end_sentence("又敢标签", t0);
        let mut pending = retry("又敢标签", None, palette);
        pending.seq = gate.seq();
        if speaks_again {
            gate.on_frame(false, 0.0001);
            gate.on_frame(true, 0.01);
        }
        gate.park(FinishedRetry { epoch: 1, retry: pending, text: "右边标签".to_string(), started: t0 });
        let delivered = (0..QUIET_FRAMES + 5).any(|_| {
            gate.on_frame(false, 0.0001);
            gate.take_ready(false).is_some()
        });
        assert_eq!(delivered, !speaks_again);
    }
}

#[test]
fn ce_v631_6_shipped_keywords_name_our_commands() {
    let table = include_str!("../../config/keywords_cmd.example.txt");
    let cat = catalog();
    let mut seen = BTreeMap::new();
    for label in table.lines().filter_map(|l| l.split('@').nth(1)).map(str::trim) {
        if let Some(cmd) = control_for_kws(label) {
            assert_eq!(cat.command_for_kws(label).as_deref(), Some(cmd.as_str()));
            assert!(!is_bot_name_command(label), "{label}");
            seen.insert(label.to_string(), cmd);
        } else {
            assert!(!label.contains("标签") && !label.contains("输入框"), "{label} leads nowhere");
        }
    }
    // Gate B: only corroboration, and still not looser than this.
    for row in table.lines().filter(|l| l.split('@').nth(1).is_some_and(|k| control_for_kws(k.trim()).is_some())) {
        let threshold = row.split('#').nth(1).and_then(|t| t.split(' ').next()).and_then(|t| t.parse::<f32>().ok());
        assert!(threshold.is_some_and(|t| t >= 0.20), "{row}");
    }
    let commands: std::collections::BTreeSet<&str> = seen.values().map(String::as_str).collect();
    let mut want: Vec<String> = ["next", "prev", "last"].iter().map(|a| format!("标签:{a}")).collect();
    want.extend((1..=8).map(|n| format!("标签:{n}")));
    want.extend(["focus", "up", "down", "top", "bottom"].iter().map(|a| format!("微信操作:{a}")));
    want.sort();
    assert_eq!(commands.into_iter().collect::<Vec<_>>(), want);
    for ordinal in ["第一个", "第六个", "往上滚", "关闭"] {
        assert_eq!(control_for_kws(ordinal), None, "{ordinal}");
        assert!(table.lines().any(|l| l.ends_with(&format!("@{ordinal}"))), "{ordinal} is still in the table");
    }
    assert_eq!(normalize_name("下一个标签。"), "下一个标签");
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
