//! v7.0.1, second part: Cantonese, one word to any place, more words for a draft, tabs, WPS, recordings.
//! (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §九)
use super::support::Desk;
use crate::asr::cloud::CloudAsr;
use crate::asr::language::{is_foreign, LanguageMode, Spoken};
use crate::asr::AsrRequest;
use crate::cmd_enrollment::{CmdTakeTemplate, CommandEnrollmentProfile, EnrolledCommandEntry};
use crate::config::AppConfig;
use crate::enrollment::extract_log_mel_cmvn;
use crate::eval::default_eval_bots;
use crate::eval_recordings::{clear, count, purge, read_note, store, Note, KEEP, MAX_SAMPLES};
use crate::host::hearing::{Doubt, Settled};
use crate::host::planner::{Decision, HostCore};
use crate::llama::LlamaServerManager;
use crate::plugins::orca::cards::is_clean_affirmative_confirm_send;
use crate::plugins::wechat::contacts::ContactBook;
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::plugins::{registry, DesktopStep};
use crate::session::append::join;
use crate::session::control::AppReadingMode;
use crate::session::{ListeningFastAction, SessionEffect, VoiceState, VoiceStateMachine, WetypeFinalOutcome};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const PALETTE: &str = "command_palette";
const WECHAT: &str = "reading_wechat";
const BROWSER: &str = "reading_browser";
const SCREEN: &str = "reading_screen";
const ORCA: &str = "reading_orca_chat";
const PICKER: &str = "choosing_bot_to_open";
const REVIEW: &str = "reviewing_needs_you";
const BROWSING: [&str; 6] = [ORCA, PICKER, WECHAT, BROWSER, SCREEN, REVIEW];
const SEND_CARDS: [&str; 3] = ["preview_wechat_draft", "preview_confirm", "confirming_needs_you_reply"];

fn desk() -> Desk {
    let contacts = ContactBook::parse(r#"{"contacts":{"张三":{}}}"#).expect("contacts");
    Desk::new(SwitchCatalog { contacts, ..SwitchCatalog::default() })
}

fn sends(desk: &Desk, text: &str, state: &str) -> bool {
    HostCore::new(registry()).sends(&desk.decide(text, Some("确认发送"), state))
}

const REFUSED_CANTONESE: [&str; 25] = [
    "唔好", "唔使", "唔发", "咪", "咪发", "算啦", "唔要", "停", "唔好发送", "唔使发送", "咪发送", "唔好确认发送", "唔好确定发送", "咪确认发送",
    "唔使确认发送", "唔确认发送", "确认发送唔好", "唔要确认发送", "算啦确认发送", "确认发送算啦", "冇确认发送", "唔好发住", "咪住", "等阵确认发送", "停确认发送",
];

#[test]
fn both_words_for_sending_and_nothing_else() {
    let desk = desk();
    for state in SEND_CARDS {
        for text in ["确认发送", "确定发送", "确定发送。", "好的，确定发送", "嗯确定发送", "请确定发送"] {
            assert!(sends(&desk, text, state), "{text} @ {state}");
            assert_eq!(desk.command(text, state).as_deref(), Some("确认发送"), "{text} @ {state}");
        }
        for text in [
            "发送", "发出去", "确认发", "确定发", "可以发送", "确定发送吗", "确定发送？", "确定发送吧", "确定发送了", "确定", "确定确定发送", "定发送",
            "确定发送确定发送", "确认确定发送", "不确定发送", "不要确定发送", "别确定发送", "先别确定发送", "谁确定发送", "稍后确定发送", "确定发送之前改一下",
            "确定发送但是等一下", "确定不发送", "确定要发送吗", "确定发送给谁",
        ] {
            assert!(!sends(&desk, text, state), "{text} @ {state}");
        }
        for text in REFUSED_CANTONESE {
            assert!(!sends(&desk, text, state), "{text} @ {state}");
        }
    }
    for state in [PALETTE, WECHAT, BROWSER, SCREEN, ORCA, PICKER, REVIEW, "listening", "standby"] {
        assert!(!sends(&desk, "确定发送", state), "{state}");
    }
}

/// After 「唔好」 the next 「确认发送」 is held back, exactly as after 「不要」.
#[test]
fn a_cantonese_refusal_counts_like_a_mandarin_one() {
    let desk = desk();
    let start = Instant::now();
    let at = |secs: f32| start + Duration::from_secs_f32(secs);
    for state in SEND_CARDS {
        let ctx = desk.ctx(state);
        for word in ["唔好", "唔使", "唔发", "咪", "咪发", "算啦", "唔要", "停", "唔好啦。", "不要"] {
            for confirm in ["确认发送", "确定发送"] {
                let mut host = HostCore::new(registry());
                let mut say = |text: &str, from: f32| {
                    let decision = host.decide(text, at(from), at(from + 0.8), &ctx, || None);
                    host.sends(&decision)
                };
                assert!(!say(word, 0.0) && !say(confirm, 1.0), "{word}, {confirm} @ {state}");
                assert!(say(confirm, 4.0), "asked for twice after {word}, {confirm} @ {state}");
            }
        }
    }
    // It stops a movement too, and a pet name does not.
    let after = |word: &str| {
        let ctx = desk.ctx(WECHAT);
        let mut host = HostCore::new(registry());
        host.decide(word, at(0.0), at(0.3), &ctx, || None);
        host.decide("往下滚", at(0.6), at(1.2), &ctx, || None)
    };
    for word in ["唔好", "咪", "唔要"] {
        assert!(matches!(after(word), Decision::Refused(_)), "{word}");
    }
    assert!(matches!(after("猫咪"), Decision::Run { .. }));
    for text in ["唔好开微信", "唔好向下碌", "咪返主页", "唔使睇下有咩需要我", "唔好关咗第三个", "唔好下一个表", "唔好全屏"] {
        for state in [BROWSER, SCREEN, WECHAT, ORCA] {
            assert_eq!(desk.command(text, state), None, "{text} @ {state}");
        }
    }
}

/// One sound, two readings. Sending needs both of them.
#[test]
fn a_second_reading_can_stop_a_message_but_never_start_a_doubtful_one() {
    let desk = desk();
    let host = HostCore::new(registry());
    for state in SEND_CARDS {
        let ctx = desk.ctx(state);
        let settled = |first: &str, second: Result<&str, &str>| {
            let doubt = host.doubt(first, &ctx, true)?;
            Some(host.settle(doubt, first, second, &ctx))
        };
        let words = |w: &str| Some(Settled::Words(w.to_string()));
        // Also for somebody who speaks only Mandarin.
        for both in [false, true] {
            assert_eq!(host.doubt("好，确认发送", &ctx, both), Some(Doubt::Sends), "{state}");
        }
        assert_eq!(settled("确认发送", Ok("确认发送")), words("确认发送"));
        assert_eq!(settled("好的确定发送", Ok("好嘅，确认发送")), words("好的确定发送"));
        for second in ["唔好确认发送", "唔确认发送", "咪确认发送", "唔使确认发送", "不确认发送", "", "今天天气"] {
            assert_eq!(settled("好确认发送", Ok(second)), Some(Settled::DoNotSend), "{second} @ {state}");
            assert_eq!(settled("嗯，确认发送", Ok(second)), Some(Settled::DoNotSend), "{second} @ {state}");
        }
        assert_eq!(settled("确认发送", Err("unread")), Some(Settled::DoNotSend));
        assert_eq!(settled("确认发送", Ok("唔认发送")), Some(Settled::DoNotSend));
        // Whatever the second reading makes of it, no refusal turns into a message.
        for (first, second) in [("不确认发送", "确认发送"), ("唔好发送", "确认发送"), ("先别确认发送", "确认发送"), ("好像确认发送的", "确认发送")] {
            let words = match settled(first, Ok(second)) {
                Some(Settled::Words(w)) => w,
                _ => first.to_string(),
            };
            assert!(!sends(&desk, &words, state), "{first} / {second} @ {state}");
        }
        assert_eq!(settled("嗯嗯", Ok("唔好")), words("唔好"), "the refusal is the better reading");
    }
    let ctx = desk.ctx(WECHAT);
    assert_eq!(host.doubt("往下滚", &ctx, true), None, "understood at once: read once");
    assert_eq!(host.doubt("不要", &ctx, true), None);
    assert_eq!((host.doubt("相下路", &ctx, true), host.doubt("相下路", &ctx, false)), (Some(Doubt::Meaningless), None));
    assert_eq!(host.settle(Doubt::Meaningless, "相下路", Ok("向下碌"), &ctx), Settled::Words("向下碌".to_string()));
    assert_eq!(host.settle(Doubt::Meaningless, "相下路", Ok("香港"), &ctx), Settled::Words("相下路".to_string()));
    assert!(is_clean_affirmative_confirm_send("确定发送") && !is_clean_affirmative_confirm_send("唔好确定发送"));
}

#[test]
fn cantonese_commands_do_what_the_mandarin_ones_do() {
    let desk = desk();
    let same = |cantonese: &str, mandarin: &str, states: &[&str]| {
        for state in states {
            let want = desk.command(mandarin, state);
            assert!(want.is_some(), "{mandarin} @ {state}");
            assert_eq!(desk.command(cantonese, state), want, "{cantonese} = {mandarin} @ {state}");
        }
    };
    let bars = [WECHAT, BROWSER, SCREEN, ORCA];
    for text in ["向下碌", "落去", "往下拉", "向下碌啦", "唔该向下碌"] {
        same(text, "往下滚", &bars);
    }
    for text in ["向上碌", "上去"] {
        same(text, "往上滚", &bars);
    }
    same("返到最底", "滚到底部", &bars);
    same("返去最顶", "滚到顶部", &bars);
    for text in ["睇下有咩需要我", "有咩需要我", "有咩要做"] {
        same(text, "有什么需要我的", &[PALETTE, ORCA, PICKER, WECHAT, BROWSER, SCREEN, REVIEW]);
    }
    for (cantonese, mandarin) in [("开微信", "打开微信"), ("开浏览器", "打开浏览器"), ("开欧卡", "打开欧卡"), ("开文档", "打开文档"), ("返主页", "返回主页")] {
        same(cantonese, mandarin, &BROWSING);
    }
    same("换机器人", "切换机器人", &[ORCA]);
    same("讲句嘢", "说话", &[ORCA]);
    same("关咗第三个", "关闭第三个", &[BROWSER]);
    same("闩咗第三个", "关闭第三个", &[BROWSER]);
    same("下一个表", "下一个工作表", &[SCREEN]);
    same("上一个表", "上一个工作表", &[SCREEN]);
    for text in ["继续讲", "接住讲"] {
        same(text, "继续说", &SEND_CARDS);
    }
    same("重讲", "重说", &SEND_CARDS);
    same("番主页", "返回主页", &BROWSING);
    same("下一个标", "下一个工作表", &[SCREEN]);
    // 「向上碌」 is sometimes heard like this; it must not close the card.
    for state in BROWSING.iter().chain(&SEND_CARDS) {
        for text in ["盘算了", "看算了", "打算了", "计算了"] {
            assert_eq!(desk.command(text, state), None, "{text} @ {state}");
        }
        for text in ["算了", "算啦", "还是算了", "那算了", "先算了"] {
            assert_eq!(desk.command(text, state).as_deref(), Some("关闭"), "{text} @ {state}");
        }
    }
    // Not while something is dictated, and not as part of a longer sentence.
    for text in ["向下碌", "返主页", "开微信", "有咩要做", "讲句嘢"] {
        assert_eq!(desk.command(text, "listening"), None, "{text}");
        assert_eq!(desk.command(&format!("佢话{text}先得"), WECHAT), None, "{text}");
    }
}

#[test]
fn any_browsing_card_leads_anywhere_and_no_other_card_does() {
    let desk = desk();
    let places = [
        ("查看待处理", vec!["有什么需要我的", "我有什么需要做的", "查待处理", "看待办", "睇下有咩需要我", "有什么需要我的吗"]),
        ("回主菜单", vec!["返回主页", "主菜单", "回首页", "返主页"]),
        ("软件:wechat", vec!["打开微信", "切微信"]),
        ("软件:browser", vec!["切浏览器"]),
        ("软件:orca", vec!["切欧卡"]),
        ("软件:wps", vec!["切文档"]),
        ("软件:desktop", vec!["显示桌面"]),
    ];
    let closed = [
        "listening", "listening_needs_you_custom", "preview_wechat_draft", "confirming_needs_you_reply", "confirming_send", "preview_confirm",
        "switching_app", "sending", "toast",
    ];
    for (want, phrases) in &places {
        for text in phrases {
            for state in BROWSING {
                assert_eq!(desk.command(text, state).as_deref(), Some(*want), "{text} @ {state}");
                assert_eq!(desk.command(&format!("不要{text}"), state), None, "{text} @ {state}");
            }
            for state in closed {
                assert_eq!(desk.command(text, state), None, "{text} @ {state}");
            }
        }
    }
}

fn machine() -> VoiceStateMachine {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    VoiceStateMachine::new(cfg.clone(), Arc::new(LlamaServerManager::new(cfg)), bots)
}

#[test]
fn the_jumps_are_carried_out() {
    for state in [
        VoiceState::ReadingOrcaChat, VoiceState::ChoosingBotToOpen, VoiceState::ReviewingNeedsYou, VoiceState::ReadingApp(AppReadingMode::WeChat),
        VoiceState::ReadingApp(AppReadingMode::Browser), VoiceState::ReadingApp(AppReadingMode::Screen),
    ] {
        let on = || {
            let mut sm = machine();
            sm.wake_command_palette(1, false, "test");
            sm.state = state;
            sm
        };
        let mut sm = on();
        assert!(matches!(sm.on_command("查看待处理", 9).1, SessionEffect::FetchNeedsYou(9)), "{state:?}");
        assert_eq!(sm.state, VoiceState::LoadingNeedsYou);
        let mut sm = on();
        sm.on_command("回主菜单", 9);
        assert_eq!(sm.state, VoiceState::CommandPalette, "{state:?}");
        let mut sm = on();
        sm.on_command("软件:wechat", 9);
        assert_eq!(sm.state, VoiceState::SwitchingApp, "{state:?}");
    }
    for state in [
        VoiceState::Listening, VoiceState::ListeningNeedsYouCustom, VoiceState::PreviewConfirm, VoiceState::PreviewWeChatDraft,
        VoiceState::ConfirmingNeedsYouReply,
    ] {
        for command in ["查看待处理", "回主菜单", "软件:wechat"] {
            let mut sm = machine();
            sm.wake_command_palette(1, false, "test");
            sm.state = state;
            let (_, effect) = sm.on_command(command, 9);
            assert!(matches!(effect, SessionEffect::None) && sm.state == state, "{command} @ {state:?}");
        }
    }
}

/// A card and how to read the text on it.
type Draft = (VoiceStateMachine, fn(&VoiceStateMachine) -> String);

/// Every card with a text on it, holding `text`.
fn drafts(text: &str) -> Vec<Draft> {
    let mut wechat = machine();
    wechat.wake_command_palette(1, false, "test");
    wechat.enter_reading_app(AppReadingMode::WeChat, "test");
    wechat.on_command(&format!("微信写:{text}"), 2);
    wechat.on_compose_result(2, true, "ok", "示例研发群", "");

    let mut bot = machine();
    bot.wake_command_palette(1, false, "test");
    let first = bot.bots[0].clone();
    bot.wake_with_preselected_bot(2, first.clone(), "test");
    bot.on_wetype_final(text, 2);
    assert_eq!(bot.state, VoiceState::PreviewConfirm);

    let mut reply = machine();
    reply.wake_command_palette(1, false, "test");
    reply.needs_you_items = vec![super::v701::item(7, "e1")];
    reply.state = VoiceState::ReviewingNeedsYou;
    assert!(reply.start_needs_you_custom_reply(2));
    reply.on_wetype_final(text, 2);
    assert_eq!(reply.state, VoiceState::ConfirmingNeedsYouReply);
    vec![
        (wechat, |sm| sm.pending_prompt.clone()),
        (bot, |sm| sm.pending_prompt.clone()),
        (reply, |sm| sm.needs_you_reply_text.clone()),
    ]
}

#[test]
fn more_words_are_added_and_nothing_is_ever_lost() {
    const OLD: &str = "今天下午三点开会";
    for (n, (start, text)) in drafts(OLD).into_iter().enumerate() {
        let card = start.state;
        let again = |sm: &mut VoiceStateMachine| {
            let before = sm.epoch;
            let (changed, effect) = sm.on_command("继续说", before + 1);
            assert!(changed && matches!(effect, SessionEffect::None), "{card:?}");
            assert!(matches!(sm.state, VoiceState::Listening | VoiceState::ListeningNeedsYouCustom), "{card:?}");
            assert_eq!((sm.epoch, sm.text_before()), (before + 1, OLD), "a new dictation: {card:?}");
        };
        // Said, and said once more.
        let mut sm = drafts(OLD).remove(n).0;
        again(&mut sm);
        assert_eq!(sm.on_wetype_final("记得带电脑", sm.epoch), WetypeFinalOutcome::None);
        assert_eq!((sm.state, text(&sm).as_str()), (card, "今天下午三点开会记得带电脑"));
        assert_eq!(sm.text_before(), "");
        sm.on_command("继续说", sm.epoch + 1);
        sm.on_wetype_final("谢谢", sm.epoch);
        assert_eq!((sm.state, text(&sm).as_str()), (card, "今天下午三点开会记得带电脑谢谢"));

        // Words that would lead away or choose a bot are only words here.
        for more in ["有什么需要我的", "打开微信", "确认发送", "发给质检助手"] {
            let mut sm = drafts(OLD).remove(n).0;
            again(&mut sm);
            assert_eq!(sm.on_wetype_final(more, sm.epoch), WetypeFinalOutcome::None, "{more} @ {card:?}");
            assert_eq!((sm.state, text(&sm)), (card, format!("{OLD}{more}")));
        }
        // Silence, taking it back, a recogniser that fails, and no answer at all.
        for nothing in ["", "  ", "取消", "重说"] {
            let mut sm = drafts(OLD).remove(n).0;
            again(&mut sm);
            sm.on_wetype_final(nothing, sm.epoch);
            assert_eq!((sm.state, text(&sm).as_str()), (card, OLD), "{nothing:?} @ {card:?}");
        }
        let mut sm = drafts(OLD).remove(n).0;
        again(&mut sm);
        sm.on_fallback_asr_failed(sm.epoch, "broken");
        assert_eq!((sm.state, text(&sm).as_str()), (card, OLD), "failed @ {card:?}");
        let mut sm = drafts(OLD).remove(n).0;
        again(&mut sm);
        sm.tick_at(Instant::now() + Duration::from_secs(600), false);
        sm.tick_at(Instant::now() + Duration::from_secs(1200), false);
        assert_eq!((sm.state, text(&sm).as_str()), (card, OLD), "timed out @ {card:?}");
        let mut sm = drafts(OLD).remove(n).0;
        again(&mut sm);
        assert_eq!(sm.on_listening_command("取消操作", sm.epoch + 1), ListeningFastAction::CancelStandby);
        assert_eq!((sm.state, text(&sm).as_str()), (card, OLD), "stopped @ {card:?}");

        // 「重说」 begins with nothing, as before.
        let mut sm = drafts(OLD).remove(n).0;
        sm.on_command("重说", sm.epoch + 1);
        assert_eq!(sm.text_before(), "", "{card:?}");
        sm.on_wetype_final("换个说法", sm.epoch);
        assert_eq!((sm.state, text(&sm).as_str()), (card, "换个说法"));
        // Closing for good forgets the text.
        let mut sm = drafts(OLD).remove(n).0;
        again(&mut sm);
        sm.cancel_to_standby(sm.epoch + 1, "test");
        assert_eq!((sm.state, sm.text_before()), (VoiceState::Standby, ""));
    }
    assert_eq!((join("好的", "谢谢"), join("ok ", " thanks")), ("好的谢谢".to_string(), "ok thanks".to_string()));
}

/// What goes out is the whole text, to the same person, and only after a new confirmation.
#[test]
fn a_continued_message_is_sent_whole() {
    let mut sm = drafts("今天下午三点开会").remove(0).0;
    sm.on_command("继续说", 3);
    sm.on_wetype_final("记得带电脑", 3);
    assert!(matches!(sm.on_command("确认发送", 4).1, SessionEffect::None), "the card has only just appeared");
    sm.state_entered_at -= Duration::from_millis(900);
    let SessionEffect::Compose(request) = sm.on_command("确认发送", 4).1 else { panic!("not sent") };
    assert_eq!((request.mode, request.recipient.as_str(), request.text.as_str()), ("send", "示例研发群", "今天下午三点开会记得带电脑"));
}

#[test]
fn every_way_to_say_go_on() {
    let desk = desk();
    for state in SEND_CARDS {
        for text in ["继续说", "继续录入", "接着说", "补充", "补一句", "加上去", "继续讲", "接住讲", "继续说。"] {
            assert_eq!(desk.command(text, state).as_deref(), Some("继续说"), "{text} @ {state}");
        }
        for text in ["不要继续说", "别补充", "唔好继续讲", "补充协议", "继续说什么"] {
            assert_ne!(desk.command(text, state).as_deref(), Some("继续说"), "{text} @ {state}");
        }
    }
}

#[test]
fn tabs_are_closed_by_number_and_brought_back() {
    let desk = desk();
    for text in [
        "关闭窗口3", "关闭窗口三", "关闭第三个", "关闭标签3", "关掉第三个", "关第三个", "关咗第三个", "闩咗第三个", "关闭第3个。", "关掉第三个标签", "关闭3号",
    ] {
        assert_eq!(desk.command(text, BROWSER).as_deref(), Some("close_tab:3"), "{text}");
        for state in [PALETTE, WECHAT, SCREEN, ORCA, PICKER, REVIEW] {
            let got = desk.command(text, state);
            assert!(got.as_deref().is_none_or(|c| !c.contains("close")), "{text} @ {state}: {got:?}");
        }
    }
    for text in ["关闭当前标签", "关掉这个标签", "关闭当前页"] {
        assert_eq!(desk.command(text, BROWSER).as_deref(), Some("close_tab"), "{text}");
    }
    for text in ["恢复标签", "撤销关闭"] {
        assert_eq!(desk.command(text, BROWSER).as_deref(), Some("restore_tab"), "{text}");
    }
    for text in ["不要关闭第三个", "别关第三个", "关闭第三个吗", "关一个", "关闭第几个", "关闭三", "关闭所有标签", "关闭其他标签", "关闭第九十个"] {
        assert_ne!(desk.command(text, BROWSER).as_deref().map(|c| c.starts_with("close_tab")), Some(true), "{text}");
    }
    // The bare word is for the voice card, everywhere.
    for state in [PALETTE, WECHAT, BROWSER, SCREEN, ORCA, PICKER, REVIEW] {
        assert_eq!(desk.command("关闭", state).as_deref(), Some("关闭"), "{state}");
    }
    // Numbers in the page are asked for by name.
    for text in ["网页标号", "页面标号"] {
        assert_eq!(desk.command(text, BROWSER).as_deref(), Some("show_page_numbers"), "{text}");
    }
    assert_eq!(desk.command("标号", BROWSER).as_deref(), Some("show_numbers"));
}

#[test]
fn a_window_grows_and_shrinks() {
    let desk = desk();
    for state in [SCREEN, BROWSER, WECHAT, ORCA] {
        for text in ["全屏", "最大化", "放大窗口", "全屏。", "全屏？"] {
            // Even when it sounds like the user's old recording of 「关闭」.
            assert_eq!(desk.command_or(text, Some("关闭"), state).as_deref(), Some("window_size:max"), "{text} @ {state}");
        }
        for text in ["还原窗口", "取消全屏", "退出全屏", "恢复窗口"] {
            assert_eq!(desk.command_or(text, Some("关闭"), state).as_deref(), Some("window_size:restore"), "{text} @ {state}");
        }
    }
    let mut sm = machine();
    sm.wake_command_palette(1, false, "test");
    sm.state = VoiceState::ReadingOrcaChat;
    let steps = vec![DesktopStep::new("window_size", "max")];
    let SessionEffect::RunPlan(request) = sm.begin_plan(steps, "窗口最大化".to_string(), None, 9).1 else { panic!("no plan") };
    assert_eq!((request.app, request.epoch, sm.state), ("orca", sm.epoch, VoiceState::ReadingOrcaChat));
    assert!(sm.on_plan_result(request.epoch, true, "ok", "窗口已最大化", "orca").1.contains("最大化"));
    assert_eq!(sm.state, VoiceState::ReadingOrcaChat);
}

/// 28 December: 「全屏」 was compared with the user's recording of 「关闭」, 0.336 of 0.420, and closed the card.
#[test]
fn a_recording_of_closing_never_closes() {
    let sound: Vec<f32> = (0..8000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 16000.0).sin() * 0.12).collect();
    let take = CmdTakeTemplate { wav_file: "close_1.wav".to_string(), duration_sec: 0.5, raw_rms: 0.08, frames: extract_log_mel_cmvn(&sound) };
    let entry = |slug: &str, words: &str| EnrolledCommandEntry {
        slug: slug.to_string(),
        label: words.to_string(),
        canonical_cmd: words.to_string(),
        takes: vec![take.clone()],
        threshold: 0.42,
    };
    let recorded = |entry| CommandEnrollmentProfile { version: 1, updated_at: String::new(), commands: vec![entry] };
    for state in [PALETTE, WECHAT, BROWSER, SCREEN, ORCA, PICKER, REVIEW, "preview_confirm"] {
        let hit = recorded(entry("close", "关闭")).match_utterance(&sound, state, "全屏", false);
        assert!(!hit.accepted && hit.best_cmd.is_none(), "{state}");
    }
    let hit = recorded(entry("scroll_bottom", "滚到底部")).match_utterance(&sound, ORCA, "", false);
    assert!(hit.accepted, "the same sound still counts for a command that may be recorded");
}

#[test]
fn documents_and_sheets_only_where_they_are() {
    let desk = desk();
    for (want, phrases) in [
        ("switch_document:next", vec!["下一个文档"]),
        ("switch_document:prev", vec!["上一个文档"]),
        ("switch_sheet:next", vec!["下一个表", "下一个sheet", "右边表", "下一个工作表", "下一个 Sheet"]),
        ("switch_sheet:prev", vec!["上一个表", "上一个sheet", "左边表", "上一个工作表"]),
        ("close_document", vec!["关闭当前文档"]),
        ("click_number:2", vec!["第二个", "切第二个", "打开第二个"]),
    ] {
        for text in phrases {
            assert_eq!(desk.command(text, SCREEN).as_deref(), Some(want), "{text}");
            assert_eq!(desk.command(&format!("别{text}"), SCREEN), None, "{text}");
        }
    }
    for text in ["下一个文档", "下一个表", "关闭当前文档"] {
        for state in [WECHAT, BROWSER, "preview_wechat_draft", "listening"] {
            let got = desk.command(text, state);
            assert!(got.as_deref().is_none_or(|c| !c.contains("document") && !c.contains("sheet")), "{text} @ {state}: {got:?}");
        }
    }
    for text in ["关闭文档", "关文档", "关闭所有文档"] {
        assert_ne!(desk.command(text, SCREEN).as_deref(), Some("close_document"), "{text}");
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("orcavoice_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn recordings_are_off_hold_no_words_and_last_a_day() {
    assert!(!AppConfig::default().eval_recording, "off unless the user asks for it");
    let old: AppConfig = serde_json::from_str("{}").expect("settings of an older version");
    assert!(!old.eval_recording);

    let dir = temp_dir("recordings");
    std::fs::create_dir_all(&dir).expect("dir");
    let note = |at: &str| Note { at: at.to_string(), state: WECHAT.to_string(), since_card_ms: 1200, engine: "local".to_string() };
    store(&dir, &vec![0.1; 16000], &note("2026-12-28T10:00:00.001")).expect("stored");
    store(&dir, &vec![0.1; 16000], &note("2026-12-28T10:00:00.002")).expect("stored");
    store(&dir, &vec![0.1; MAX_SAMPLES + 1], &note("2026-12-28T10:00:00.003")).expect("too long to be a command");
    std::fs::write(dir.join("my own.wav"), b"x").expect("a file of the user");
    assert_eq!(count(&dir), 2);
    let wav = dir.join("cmd_20261228100000001_reading_wechat.wav");
    assert_eq!(read_note(&wav), Some(note("2026-12-28T10:00:00.001")));
    let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(wav.with_extension("json")).expect("note")).expect("json");
    let mut keys: Vec<_> = written.as_object().expect("object").keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["at", "engine", "since_card_ms", "state"], "nothing else is written down");

    assert_eq!(KEEP, Duration::from_secs(86_400), "one day, as the switch says");
    let now = SystemTime::now();
    assert_eq!(purge(&dir, now + KEEP - Duration::from_secs(60)), 0);
    assert_eq!(purge(&dir, now + KEEP + Duration::from_secs(60)), 4);
    store(&dir, &vec![0.1; 16000], &note("2026-12-28T10:00:00.004")).expect("stored");
    assert_eq!((clear(&dir), count(&dir)), (2, 0));
    assert!(dir.join("my own.wav").exists(), "only our own files");
    let _ = std::fs::remove_dir_all(&dir);

    // One place in the program writes them, behind the switch, and never with the words.
    let source = |path: &str| std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src").join(path)).expect(path);
    let voice = source("daemon/voice.rs");
    assert_eq!(voice.matches("store_later(").count(), 1);
    assert!(voice.contains("if self.cfg.eval_recording && on_card && !heard.dictation && !self.host.holds_free_text("));
    let host = HostCore::new(registry());
    let desk = desk();
    for (text, state, private) in [
        ("微信找张三", PALETTE, true), ("回复 我晚点到", WECHAT, true), ("搜索天气预报", BROWSER, true), ("往下滚", WECHAT, false), ("第二个", BROWSER, false),
    ] {
        assert_eq!(host.holds_free_text(text, &desk.ctx(state)), private, "{text}");
    }
}

#[test]
fn the_language_is_a_setting() {
    let cfg = AppConfig::default();
    assert_eq!(LanguageMode::parse(&cfg.asr_language_mode), LanguageMode::Both);
    assert_eq!(LanguageMode::parse("zh"), LanguageMode::Mandarin);
    assert_eq!((Spoken::Mandarin.code(), Spoken::Cantonese.code()), ("zh", "yue"));
    for text in ["はい", "カード", "네", "向下のろ"] {
        assert!(is_foreign(text), "{text}");
    }
    for text in ["向下碌", "打开 Chrome", "唔好", ""] {
        assert!(!is_foreign(text), "{text}");
    }
    let sent = |mode: &str, language: &str| {
        let cloud = CloudAsr::new("https://api.example.com/v1", "m", None).expect("cloud").speaking(mode, language);
        let request = AsrRequest { pcm_16k: &[0.0; 160], hotwords: &["主助理".to_string()], context_hint: "口令", language: Spoken::Mandarin };
        String::from_utf8_lossy(&cloud.prepare(&request).body).to_string()
    };
    let language = "name=\"language\"\r\n\r\n";
    let both = sent("zh_yue", "");
    assert!(!both.contains(language), "the service finds out by itself");
    for word in ["普通话", "粤语", "向下碌", "唔好", "主助理"] {
        assert!(both.contains(word), "{word}");
    }
    let mandarin = sent("zh", "");
    assert!(mandarin.contains(&format!("{language}zh\r\n")) && !mandarin.contains("向下碌"));
    assert!(sent("zh_yue", "yue").contains(&format!("{language}yue\r\n")));
}
