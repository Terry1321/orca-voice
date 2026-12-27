//! CE-V63-1..6 (docs/V63_APP_SWITCH_CONTRACT.md §四).
use crate::app_control::AppReadingMode;
use crate::app_retry::{
    resolve_retry, worth_retry, AppRetry, FinishedRetry, RetryGate, QUIET_FRAMES,
};
use crate::app_switch::{
    arbitrate_switch, builtin_targets, merge_app_targets, SwitchArbitration, SwitchCatalog,
    CONTACT_REJECTED_CMD, CONTACT_REJECTED_HINT,
};
use crate::command_parser::{is_bot_name_command, is_command_allowed_in_state};
use crate::config::AppConfig;
use crate::daemon_bg::describe_cmd_receipt;
use crate::e2e_harness::default_eval_bots;
use crate::llama::LlamaServerManager;
use crate::orca_cli::BotEntry;
use crate::state_machine::{KwsDispatchAction, VoiceState, VoiceStateMachine};
use crate::wechat_contacts::{ContactBook, ContactMatch};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CONTACTS_JSON: &str = r#"{
  "contacts": {
    "张三": { "alias": "三哥（张小三）/老张", "role": "示例" },
    "李四-示例公司": { "alias": "李四" },
    "王五A": { "alias": "小王" },
    "王五B": { "alias": "小王" }
  },
  "work_groups": ["示例研发群", "示例 Demo 群"]
}"#;

const SWITCH_STATES: [&str; 3] = [
    "command_palette",
    "reading_orca_chat",
    "choosing_bot_to_open",
];
const OTHER_STATES: [&str; 9] = [
    "standby",
    "listening",
    "listening_needs_you_custom",
    "preview_confirm",
    "choosing_bot",
    "reviewing_needs_you",
    "confirming_needs_you_reply",
    "switching_app",
    "toast",
];

fn catalog() -> SwitchCatalog {
    SwitchCatalog {
        contacts: ContactBook::parse(CONTACTS_JSON).unwrap_or_default(),
        ..SwitchCatalog::default()
    }
}

fn run(text: &str, kws: Option<&str>, state: &str) -> SwitchArbitration {
    let bots = default_eval_bots(&AppConfig::default());
    arbitrate_switch(text, kws, state, &catalog(), &bots)
}

fn command(text: &str, state: &str) -> Option<String> {
    match run(text, None, state) {
        SwitchArbitration::Command(c, _) => Some(c),
        _ => None,
    }
}

fn contact_name(text: &str, state: &str) -> Option<String> {
    let cmd = command(text, state)?;
    let idx = cmd.strip_prefix("微信找:")?.parse::<usize>().ok()?;
    catalog().contacts.get(idx).map(|c| c.wechat_name.clone())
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

#[test]
fn ce_v63_1_app_switch_positives_only_in_allowed_states() {
    let cases = [
        ("打开微信", "软件:wechat"),
        ("切微信。", "软件:wechat"),
        ("切到微信", "软件:wechat"),
        ("切换到微信", "软件:wechat"),
        ("帮我打开微信吧", "软件:wechat"),
        ("切浏览器", "软件:browser"),
        ("打开浏览器", "软件:browser"),
        ("切换到浏览器", "软件:browser"),
        ("打开Chrome", "软件:browser"),
        ("切回欧卡", "软件:orca"),
        ("打开 Orca", "软件:orca"),
        ("打开WPS", "软件:wps"),
        ("切文档", "软件:wps"),
        ("切到 wps", "软件:wps"),
        ("回到桌面", "软件:desktop"),
        ("切桌面", "软件:desktop"),
        ("切到桌面", "软件:desktop"),
        ("显示桌面", "软件:desktop"),
    ];
    for (text, want) in cases {
        for state in SWITCH_STATES {
            assert_eq!(command(text, state).as_deref(), Some(want), "{text} @ {state}");
            assert!(is_command_allowed_in_state(want, state));
        }
        for state in OTHER_STATES {
            assert_eq!(command(text, state), None, "{text} @ {state}");
            assert!(!is_command_allowed_in_state(want, state), "{want} @ {state}");
        }
        assert!(!is_bot_name_command(want));
    }
}

#[test]
fn ce_v63_2_negatives_and_kws_never_fire_alone() {
    let negatives = [
        "不要打开微信",
        "别切浏览器",
        "不用回桌面",
        "不用回到桌面",
        "微信发给我的文件",
        "微信发给我的文件在哪",
        "浏览器打不开了",
        "浏览器刚才打开报错了",
        "打开微信文件",
        "打开微信？",
        "微信",
        "桌面",
        "浏览器",
        "",
    ];
    let hits = [
        None,
        Some("软件:wechat"),
        Some("软件:browser"),
        Some("软件:desktop"),
    ];
    for text in negatives {
        for state in SWITCH_STATES {
            for kws in hits {
                let got = run(text, kws, state);
                assert!(
                    !matches!(got, SwitchArbitration::Command(..)),
                    "{text} kws={kws:?} @ {state} -> {got:?}"
                );
            }
        }
    }
    // A near-homophone needs a KWS hit on the same target.
    assert_eq!(command("打开威信", "command_palette"), None);
    assert!(matches!(
        run("打开威信", Some("软件:wechat"), "command_palette"),
        SwitchArbitration::Command(ref c, _) if c == "软件:wechat"
    ));
    assert_eq!(
        run("打开威信", Some("软件:browser"), "command_palette"),
        SwitchArbitration::Pass
    );
    // Mishearings measured on synthetic audio: accepted with the KWS hit, refused without it.
    for (heard, cmd) in [
        ("接浏览器", "软件:browser"),
        ("打开鸥卡", "软件:orca"),
        ("打开文的", "软件:wps"),
        ("切闻道", "软件:wps"),
        ("切殴", "软件:orca"),
        ("切换到欧", "软件:orca"),
        ("切换道欧卡", "软件:orca"),
        ("接回殴", "软件:orca"),
    ] {
        assert_eq!(command(heard, "command_palette"), None, "{heard}");
        assert!(
            matches!(
                run(heard, Some(cmd), "command_palette"),
                SwitchArbitration::Command(ref c, _) if c == cmd
            ),
            "{heard}"
        );
    }
}

#[test]
fn ce_v63_2b_shipped_kws_labels_map_to_targets_and_no_bare_nouns() {
    let table = include_str!("../../config/keywords_cmd.example.txt");
    let labels: Vec<&str> = table
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.trim_end().rsplit_once('@').map(|(_, label)| label))
        .collect();
    for label in [
        "打开微信",
        "切微信",
        "打开浏览器",
        "切浏览器",
        "打开欧卡",
        "切欧卡",
        "切回欧卡",
        "切到欧卡",
        "切换到欧卡",
        "打开文档",
        "切文档",
        "切到文档",
        "回到桌面",
        "显示桌面",
    ] {
        assert!(labels.contains(&label), "{label} missing from the table");
        assert!(catalog().command_for_kws(label).is_some(), "{label}");
    }
    for bare in ["微信", "桌面", "浏览器", "欧卡", "文档"] {
        assert!(!labels.contains(&bare), "bare {bare} must not be a keyword");
    }
}

fn retry(heard: &str, kws: Option<&str>, state: VoiceState) -> AppRetry {
    AppRetry {
        seq: 1,
        state,
        heard: heard.to_string(),
        kws: kws.map(str::to_string),
        samples: vec![0.0; 16000],
    }
}

/// CE-V63-7: the second transcription can only produce an app switch, and either model can veto.
#[test]
fn ce_v63_7_second_opinion_only_switches_apps() {
    let bots = default_eval_bots(&AppConfig::default());
    let ask = |heard: &str, kws: Option<&str>, state, text: &str| {
        resolve_retry(text, &retry(heard, kws, state), &catalog(), &bots)
    };
    let palette = VoiceState::CommandPalette;
    // (streaming text, second text) pairs measured on synthetic audio.
    for (heard, text, want) in [
        ("欧", "切欧卡。", "软件:orca"),
        ("高卡", "切欧卡。", "软件:orca"),
        ("回殴", "切回欧卡。", "软件:orca"),
        ("文档", "切文档。", "软件:wps"),
        ("打开张宝", "打开WUPS。", "软件:wps"),
        ("鱼", "打开WPS。", "软件:wps"),
        ("桌面", "显示桌面。", "软件:desktop"),
        ("浏览器", "切浏览器。", "软件:browser"),
    ] {
        for state in [palette, VoiceState::ReadingOrcaChat, VoiceState::ChoosingBotToOpen] {
            assert_eq!(ask(heard, None, state, text).as_deref(), Some(want), "{heard}");
        }
        for state in [
            VoiceState::PreviewConfirm,
            VoiceState::Listening,
            VoiceState::ConfirmingNeedsYouReply,
            VoiceState::ReviewingNeedsYou,
            VoiceState::Standby,
        ] {
            assert_eq!(ask(heard, None, state, text), None, "{heard} @ {state:?}");
        }
    }
    // A known mishearing needs the app verb from both models or the KWS hit.
    assert_eq!(ask("鱼", None, palette, "打开WUPS"), None);
    // Vetoes, bare nouns, and everything that is not an app switch.
    for (heard, text) in [
        ("别切浏览器", "切浏览器"),
        ("切流览", "别切浏览器"),
        ("切流览", "切浏览器？"),
        ("桌面", "桌面"),
        ("浏览器", "浏览器"),
        ("找张三", "微信找张三"),
        ("找张三", "打开和张三的聊天"),
        ("发", "确认发送"),
        ("关", "关闭"),
        ("一", "第一个"),
        ("打开", "打开主助理"),
        ("打开微信文", "打开微信文件"),
        ("", "打开微信"),
    ] {
        assert_eq!(ask(heard, Some("软件:browser"), palette, text), None, "{heard} / {text}");
    }
    let worth = |heard: &str, samples| worth_retry(heard, "command_palette", samples, &catalog());
    assert!(worth("切文", 16000));
    assert!(!worth("切文", 16000 * 3), "clipped recording");
    assert!(!worth("今天下午的会议改到几点", 16000));
}

/// CE-V63-9: a negation heard by either model stops the switch, whatever the rest was garbled into.
#[test]
fn ce_v63_9_any_negation_vetoes_app_switch() {
    let bots = default_eval_bots(&AppConfig::default());
    for negated in [
        "别现事桌面", "别牵哦卡", "别接恩卡", "别接闻道", "别先是桌面", "别", "不用", "甭切",
        "不要切欧卡", "不用打开微信", "不用开微信", "不用接闻", "别切文档", "不想切文档", "不去桌面",
        "先别切欧卡", "不是切欧卡", "取消切欧卡", "算了切欧卡", "没切欧卡", "切欧卡吗", "切欧卡呢",
    ] {
        for state in SWITCH_STATES {
            assert!(!worth_retry(negated, state, 16000, &catalog()), "dispatch {negated}");
            for kws in [None, Some("软件:desktop"), Some("软件:orca"), Some("软件:wps")] {
                let got = run(negated, kws, state);
                assert!(!matches!(got, SwitchArbitration::Command(..)), "{negated}: {got:?}");
            }
        }
        let palette = VoiceState::CommandPalette;
        for kws in [None, Some("软件:desktop"), Some("软件:orca")] {
            let by_streaming = retry(negated, kws, palette);
            assert_eq!(resolve_retry("显示桌面", &by_streaming, &catalog(), &bots), None, "{negated}");
            let by_second = retry("切现事", kws, palette);
            assert_eq!(resolve_retry(negated, &by_second, &catalog(), &bots), None, "{negated}");
        }
    }
    for text in ["不要微信找张三", "不用微信找张三", "别微信找张三", "不想打开和张三的聊天", "别大开和张三的聊天"] {
        let got = run(text, Some("软件:wechat"), "command_palette");
        assert!(!matches!(got, SwitchArbitration::Command(..)), "{text}: {got:?}");
    }
    // A configured alias may itself contain such a character.
    let json = r#"{"targets":[{"id":"words","aliases":["不背单词"],"processes":["words-app"]}]}"#;
    let cat = SwitchCatalog {
        targets: merge_app_targets(builtin_targets(), json).expect("merge"),
        ..SwitchCatalog::default()
    };
    assert!(!cat.is_vetoed("打开不背单词") && cat.is_vetoed("别打开不背单词"));
}

fn finished(seq: u64) -> FinishedRetry {
    let mut retry = retry("桌面", None, VoiceState::CommandPalette);
    retry.seq = seq;
    FinishedRetry {
        epoch: 1,
        retry,
        text: "显示桌面".to_string(),
        started: Instant::now(),
    }
}

const ROOM: f32 = 0.0001;
const VOICE: f32 = 0.01;

/// CE-V63-8: a result is void from the moment the user starts to speak again.
#[test]
fn ce_v63_8_new_speech_voids_a_pending_second_opinion() {
    let t0 = Instant::now();
    let asked = || {
        let mut gate = RetryGate::default();
        gate.on_frame(false, ROOM);
        gate.on_frame(true, VOICE);
        gate.begin_sentence(t0);
        gate.end_sentence("桌面", t0);
        let seq = gate.seq();
        (gate, seq)
    };
    let quiet = |gate: &mut RetryGate, frames: u32| {
        (0..frames).find_map(|_| {
            gate.on_frame(false, ROOM);
            gate.take_ready(false)
        })
    };

    // Silence: delivered exactly once, after the quiet period.
    let (mut gate, seq) = asked();
    gate.park(finished(seq));
    // The detector still reports the end of the same sentence: wait, do not drop.
    gate.on_frame(true, VOICE);
    assert!(gate.take_ready(false).is_none());
    assert!(quiet(&mut gate, QUIET_FRAMES - 1).is_none());
    assert!(quiet(&mut gate, 1).is_some());
    assert!(quiet(&mut gate, 50).is_none());

    // New speech before the result arrives, noticed by the detector or by the recogniser.
    let (mut gate, seq) = asked();
    gate.on_frame(false, ROOM);
    gate.on_frame(true, VOICE);
    gate.park(finished(seq));
    assert!(quiet(&mut gate, 50).is_none());
    let (mut gate, seq) = asked();
    gate.begin_sentence(t0);
    gate.park(finished(seq));
    assert!(quiet(&mut gate, 50).is_none());

    // New speech inside the quiet period, at every possible frame.
    for frames in 0..QUIET_FRAMES {
        let (mut gate, seq) = asked();
        gate.on_frame(false, ROOM);
        gate.park(finished(seq));
        assert!(quiet(&mut gate, frames).is_none());
        gate.on_frame(true, VOICE);
        assert!(gate.take_ready(false).is_none());
        assert!(quiet(&mut gate, 50).is_none(), "spoke after {frames} frames");
    }

    // The voice is audible for some frames before the detector notices it.
    for frames in 0..QUIET_FRAMES {
        for unnoticed in 1..=20 {
            let (mut gate, seq) = asked();
            gate.on_frame(false, ROOM);
            gate.park(finished(seq));
            assert!(quiet(&mut gate, frames).is_none());
            for _ in 0..unnoticed {
                gate.on_frame(false, VOICE);
                assert!(gate.take_ready(false).is_none(), "{frames} quiet, {unnoticed} unnoticed");
            }
            gate.on_frame(true, VOICE);
            assert!(quiet(&mut gate, 50).is_none());
        }
    }
    // A room that became ten times louder delays the result but does not block it.
    let (mut gate, seq) = asked();
    gate.park(finished(seq));
    let released = (0..60).position(|_| {
        gate.on_frame(false, ROOM * 10.0);
        gate.take_ready(false).is_some()
    });
    assert!(released.is_some_and(|n| n > QUIET_FRAMES as usize), "{released:?}");

    // An open sentence or unfinished text, and a card change.
    let (mut gate, seq) = asked();
    gate.park(finished(seq));
    gate.on_frame(false, ROOM);
    assert!(gate.take_ready(true).is_none());
    assert!(quiet(&mut gate, 50).is_none());
    let (mut gate, seq) = asked();
    gate.park(finished(seq));
    gate.invalidate();
    assert!(quiet(&mut gate, 50).is_none());
}

/// 「别」 … 「切浏览器」: one sentence split by a pause.
#[test]
fn ce_v63_8b_lone_negation_holds_the_next_sentence() {
    let t0 = Instant::now();
    let held = |first: &str, gap_ms: u64| {
        let mut gate = RetryGate::default();
        gate.begin_sentence(t0);
        gate.end_sentence(first, t0);
        gate.begin_sentence(t0 + Duration::from_millis(gap_ms));
        let next = gate.is_held();
        gate.end_sentence("切浏览器", t0 + Duration::from_millis(gap_ms + 900));
        gate.begin_sentence(t0 + Duration::from_millis(gap_ms + 1000));
        assert!(!gate.is_held(), "only the next sentence");
        next
    };
    for first in ["别", "不要", "不用。", "先别"] {
        assert!(held(first, 0) && held(first, 1500) && !held(first, 1501), "{first}");
    }
    for first in ["", "微信", "不要打开微信"] {
        assert!(!held(first, 100), "{first}");
    }
}

#[test]
fn ce_v63_2c_exact_bot_name_keeps_priority() {
    let mut bot: BotEntry = default_eval_bots(&AppConfig::default())[0].clone();
    bot.name = "浏览器".to_string();
    let got = arbitrate_switch("打开浏览器", None, "command_palette", &catalog(), &[bot]);
    assert_eq!(got, SwitchArbitration::Pass);
}

#[test]
fn ce_v63_3_whitelist_parsing() {
    let book = ContactBook::parse(CONTACTS_JSON).expect("compat format");
    let name = |s: &str| match book.lookup(s) {
        ContactMatch::Unique(i) => book.get(i).map(|c| c.wechat_name.clone()),
        _ => None,
    };
    for alias in ["张三", "三哥", "张小三", "老张"] {
        assert_eq!(name(alias).as_deref(), Some("张三"), "{alias}");
    }
    assert_eq!(name("李四示例公司").as_deref(), Some("李四-示例公司"));
    assert_eq!(name("示例demo群").as_deref(), Some("示例 Demo 群"));
    assert_eq!(book.lookup("小王"), ContactMatch::Ambiguous);
    assert_eq!(book.lookup("张"), ContactMatch::NotFound);
    assert_eq!(book.lookup("陌生人"), ContactMatch::NotFound);
    assert_eq!(book.lookup(""), ContactMatch::NotFound);

    let own = ContactBook::parse(include_str!("../../config/wechat_contacts.example.json"))
        .expect("shipped example");
    assert!(matches!(own.lookup("张三"), ContactMatch::Unique(_)));
    assert!(matches!(own.lookup("示例研发群"), ContactMatch::Unique(_)));

    let list = ContactBook::parse(
        r#"{"contacts":[{"wechat_name":"张三","aliases":["三哥"]},{"wechat_name":"坏\n名"}],
            "groups":["示例研发群"]}"#,
    )
    .expect("array format");
    assert_eq!(list.entries.len(), 2);
    assert!(matches!(list.lookup("三哥"), ContactMatch::Unique(_)));

    // Remarks that differ only by punctuation or emoji cannot be told apart by voice.
    let twins = ContactBook::parse(r#"{"contacts":{"张三":{},"张三★":{}}}"#).expect("twins");
    assert_eq!(twins.lookup("张三"), ContactMatch::Ambiguous);

    assert!(ContactBook::parse("{not json").is_err());
    assert!(ContactBook::parse("{}").expect("empty").entries.is_empty());
}

#[test]
fn ce_v63_3b_loader_priority_missing_and_malformed() {
    let root = std::env::temp_dir().join(format!("orcavoice_v63_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("temp dir");
    let primary = root.join("a.json");
    let compat = root.join("c.json");
    let own = [primary.clone(), root.join("b.json")];
    assert!(ContactBook::load_from(&own, &compat).entries.is_empty());

    std::fs::write(&compat, format!("\u{feff}{CONTACTS_JSON}")).expect("write compat");
    assert_eq!(ContactBook::load_from(&own, &compat).entries.len(), 6);

    std::fs::write(&primary, r#"{"contacts":{"张三":{}}}"#).expect("write primary");
    assert_eq!(ContactBook::load_from(&own, &compat).entries.len(), 1);

    // Merging is opt-in; one person stays one entry, one alias for two people is refused.
    let merged = r#"{"merge_daily_activity":true,"contacts":{"张三":{"alias":"阿三"},"钱七":{"alias":"李四"}}}"#;
    std::fs::write(&primary, merged).expect("write merging");
    let book = ContactBook::load_from(&own, &compat);
    assert_eq!(book.entries.len(), 7);
    for alias in ["阿三", "老张"] {
        assert!(matches!(book.lookup(alias), ContactMatch::Unique(0)), "{alias}");
    }
    assert_eq!(book.lookup("李四"), ContactMatch::Ambiguous);
    std::fs::write(&compat, "{broken").expect("break compat");
    assert_eq!(ContactBook::load_from(&own, &compat).entries.len(), 2);
    std::fs::write(&compat, CONTACTS_JSON).expect("restore compat");

    // A broken own list must not silently widen to the compat list.
    std::fs::write(&primary, "{broken").expect("write broken");
    assert!(ContactBook::load_from(&own, &compat).entries.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn ce_v63_4_contact_grammar() {
    for state in ["command_palette", "reading_orca_chat"] {
        for text in [
            "打开微信找张三",
            "切微信找三哥",
            "微信找张小三",
            "微信找老张吧",
            "打开和张三的聊天",
            "切到和 张三 的聊天。",
            "信找张三",
            "开和张三的聊天",
        ] {
            let got = contact_name(text, state);
            assert_eq!(got.as_deref(), Some("张三"), "{text} @ {state}");
        }
        assert_eq!(
            contact_name("微信找示例研发群", state).as_deref(),
            Some("示例研发群")
        );
        for text in ["打开微信找陌生人", "微信找小王", "微信找张三的文件", "微信找"] {
            assert_eq!(
                command(text, state).as_deref(),
                Some(CONTACT_REJECTED_CMD),
                "{text} @ {state}"
            );
        }
        // Refused outright: must not fall through to bots, KWS or DTW rescue.
        for text in [
            "不要微信找张三",
            "别打开微信找张三",
            "微信找张三？",
            "微信找不到了",
            "刚才让你微信找主助理",
            "打开微信找张三把昨天那份示例文件再发我一遍",
        ] {
            let got = run(text, Some("软件:wechat"), state);
            assert_eq!(got, SwitchArbitration::Block, "{text}");
        }
        // A bot named in the chat phrase keeps v6.1 behaviour.
        for text in ["打开和主助理的聊天", "不要打开和张三的聊天"] {
            assert_eq!(run(text, None, state), SwitchArbitration::Pass, "{text}");
        }
    }
    assert_eq!(
        run("微信找张三", None, "choosing_bot_to_open"),
        SwitchArbitration::Block
    );
    for state in OTHER_STATES {
        assert_eq!(run("微信找张三", None, state), SwitchArbitration::Pass, "{state}");
    }
}

#[test]
fn ce_v63_5_switch_flow_returns_to_continuous_or_standby_without_reading_leak() {
    // v6.3.1: with continuous listening on, WeChat opens its own bar instead of toast and palette.
    for secs in [15, 0] {
        for contact in [false, true] {
            let mut sm = machine(secs);
            let bot = sm.bots[0].clone();
            sm.enter_reading_orca_chat(3, Some(bot.clone()), "test");
            sm.return_to_reading_bot = Some(bot);
            let (kw, action, other) = if contact {
                let kw = command("微信找张三", "reading_orca_chat").expect("cmd");
                (kw, "wechat_contact", "switch_app")
            } else {
                ("软件:wechat".to_string(), "switch_app", "wechat_contact")
            };
            let (changed, act) = sm.on_kws_command(&kw, 4);
            assert!(changed);
            assert_eq!((sm.state, sm.epoch), (VoiceState::SwitchingApp, 4));
            match act {
                KwsDispatchAction::SwitchApp(4, t) if !contact => assert_eq!(t.id, "wechat"),
                KwsDispatchAction::OpenWechatContact(4, n, t) if contact => {
                    assert_eq!((n.as_str(), t.id.as_str()), ("张三", "wechat"));
                }
                unexpected => panic!("unexpected dispatch {unexpected:?}"),
            }
            assert!(sm.return_to_reading_bot.is_none() && sm.reading_bot.is_none());

            // Wrong epoch or wrong action never completes the request.
            for (ep, act) in [(3, action), (4, "switch_bot"), (4, other)] {
                assert!(!sm.on_orca_action_result(ep, act, true, "ok", "", "").0);
                assert_eq!(sm.state, VoiceState::SwitchingApp);
            }

            let (changed, receipt, warn) = sm.on_orca_action_result(4, action, true, "ok", "", "");
            assert!(changed && !warn);
            let toast = if contact { "已切到微信 · 张三" } else { "已切换到 微信" };
            if secs > 0 {
                assert_eq!((sm.state, receipt.as_str()), (VoiceState::ReadingApp(AppReadingMode::WeChat), toast));
                assert!(sm.return_to_reading_bot.is_none() && sm.reading_bot.is_none());
                continue;
            }
            assert_eq!(sm.state, VoiceState::Toast);
            assert!(sm.toast_ok && !sm.snapshot().toast_can_open_bot);
            assert_eq!(sm.toast_text, toast);
            sm.tick_at(Instant::now() + Duration::from_secs(3), false);
            assert_eq!(sm.state, VoiceState::Standby);
            assert!(!sm.continuous_mode && sm.return_to_reading_bot.is_none());
        }
    }
    // An app without a bar keeps the v6.3.0 way: toast, then the palette.
    let mut sm = machine(15);
    sm.wake_command_palette(1, false, "test");
    sm.on_kws_command("软件:orca", 2);
    assert!(sm.on_orca_action_result(2, "switch_app", true, "ok", "", "").0);
    assert_eq!((sm.state, sm.toast_text.as_str()), (VoiceState::Toast, "已切换到 欧卡"));
    sm.tick_at(Instant::now() + Duration::from_secs(3), false);
    assert_eq!((sm.state, sm.continuous_mode), (VoiceState::CommandPalette, true));
}

#[test]
fn ce_v63_5b_failure_timeout_and_late_result() {
    let mut sm = machine(15);
    sm.wake_command_palette(1, false, "test");
    sm.on_kws_command("软件:wechat", 2);
    let r = sm.on_orca_action_result(2, "switch_app", false, "not_running", "", "微信未打开");
    assert!(r.0);
    assert_eq!((sm.state, sm.toast_ok), (VoiceState::Toast, false));
    assert_eq!(sm.toast_text, "微信未打开");
    sm.tick_at(Instant::now() + Duration::from_secs(4), false);
    assert_eq!(sm.state, VoiceState::Standby);

    // The WeChat flow may take 6s in the UI, so its watchdog is one second longer.
    sm.wake_command_palette(8, false, "test");
    let find = command("微信找张三", "command_palette").expect("cmd");
    sm.on_kws_command(&find, 9);
    sm.tick_at(Instant::now() + Duration::from_millis(6500), false);
    assert_eq!(sm.state, VoiceState::SwitchingApp);
    sm.tick_at(Instant::now() + Duration::from_millis(7200), false);
    assert_eq!((sm.state, sm.toast_ok), (VoiceState::Toast, false));

    sm.wake_command_palette(10, false, "test");
    sm.on_kws_command("软件:browser", 11);
    sm.tick_at(Instant::now() + Duration::from_secs(7), false);
    assert_eq!((sm.state, sm.toast_ok), (VoiceState::Toast, false));
    assert!(!sm.on_orca_action_result(11, "switch_app", true, "ok", "", "").0);
    assert!(!sm.toast_ok);
}

#[test]
fn ce_v63_5c_rejected_contact_and_forbidden_states_do_nothing() {
    let mut sm = machine(0);
    sm.wake_command_palette(1, false, "test");
    let (changed, act) = sm.on_kws_command(CONTACT_REJECTED_CMD, 1);
    assert!(!changed && matches!(act, KwsDispatchAction::None));
    assert_eq!(sm.state, VoiceState::CommandPalette);
    assert_eq!(
        describe_cmd_receipt(CONTACT_REJECTED_CMD, &sm),
        (CONTACT_REJECTED_HINT.to_string(), -2)
    );
    for state in [
        VoiceState::Listening,
        VoiceState::PreviewConfirm,
        VoiceState::ReviewingNeedsYou,
    ] {
        sm.state = state;
        for kw in ["软件:wechat", "微信找:0"] {
            let (changed, act) = sm.on_kws_command(kw, 9);
            assert!(!changed && matches!(act, KwsDispatchAction::None));
            assert_eq!(sm.state, state);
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

/// The behaviour itself is covered by `OrcaVoice.exe --selftest-wechat`.
#[test]
fn ce_v63_6_wechat_flow_has_no_confirm_key_and_no_send() {
    let flow = code_of(include_str!("../../src-ui/WeChatContactBridge.cs"));
    let surface = code_of(include_str!("../../src-ui/WeChatLiveSurface.cs"));
    let dropdown = code_of(include_str!("../../src-ui/WeChatDropdown.cs"));
    let logic = code_of(include_str!("../../src-ui/WeChatSearchLogic.cs"));
    let vision = code_of(include_str!("../../src-ui/WeChatVision.cs"));
    let clipboard = code_of(include_str!("../../src-ui/ClipboardBackup.cs"));
    for (file, code) in [
        ("flow", &flow),
        ("surface", &surface),
        ("dropdown", &dropdown),
        ("logic", &logic),
        ("vision", &vision),
        ("clipboard", &clipboard),
    ] {
        let lower = code.to_lowercase().replace("center", "");
        for banned in [
            "vk_return", "0x0d", "0x1c", "enter", "sendkeys", "mouse_event", "keybd_event",
            "postmessage", "sendmessage", "wm_char", "wm_key", "keyeventf_unicode", "invokepattern",
            "\"发送\"", "\\n\"", "\\r",
        ] {
            assert!(!lower.contains(banned), "{banned} must not appear in {file}");
        }
    }
    // Input leaves through one checked place; the only virtual keys are Ctrl, V and Esc.
    for code in [&flow, &dropdown, &logic, &vision, &clipboard] {
        assert!(!code.contains("SendInput"));
    }
    assert_eq!(surface.matches("SendInput(").count(), 2, "declaration and one call");
    let keys: std::collections::BTreeSet<&str> = surface
        .match_indices("VK_")
        .map(|(i, _)| {
            let rest = &surface[i..];
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            &rest[..end.unwrap_or(rest.len())]
        })
        .collect();
    assert_eq!(keys.into_iter().collect::<Vec<_>>(), ["VK_ESCAPE", "VK_LCONTROL", "VK_V"]);
    assert_eq!(surface.matches("Key(VK_").count(), 6);
    // The paste re-checks the text cursor in the last step before the input call.
    let paste = &surface[surface.find("public void PasteName").expect("paste")..];
    let paste = &paste[..paste.find("public void RestoreClipboard").expect("next")];
    assert!(paste.contains("RequireUntouchedSearchBox"));
    // Nothing may wait between the last check and the input call.
    let send = &surface[surface.find("private void SendChecked").expect("SendChecked")..];
    let tail = &send[send.find("RequireSameWindow();").expect("window check")..send.find("SendInput(").expect("call")];
    assert!(!tail.contains("Wait") && !tail.contains("Sleep") && !tail.contains("Pause"));
    // Clipboard restore sits in finally, before any result row is clicked.
    let restore = flow.rfind("s.RestoreClipboard()").expect("restore");
    assert!(flow[..restore].trim_end().ends_with("finally {"));
    assert!(restore < flow.find("ClickResult(s, box, name);").expect("result step"));
}

#[test]
fn ce_v63_6b_app_targets_override_and_extend() {
    let merged = merge_app_targets(
        builtin_targets(),
        r#"{"targets":[
            {"id":"wps","processes":["demo-office.exe"]},
            {"id":"notes","label":"记事本","aliases":["记事本","记"],"processes":["notes-app.exe"]},
            {"id":"broken","aliases":["坏的"]},
            {"id":"bad id","aliases":["空格"],"processes":["x"]}
        ]}"#,
    )
    .expect("merge");
    let cat = SwitchCatalog {
        targets: merged,
        ..SwitchCatalog::default()
    };
    let wps = cat.match_app_phrase("打开文档").expect("wps");
    assert_eq!(wps.processes, vec!["demo-office".to_string()]);
    assert!(wps.window_titles.is_empty(), "builtin title of another program");
    let notes = cat.match_app_phrase("打开记事本").map(|t| t.id.as_str());
    assert_eq!(notes, Some("notes"));
    assert!(cat.match_app_phrase("打开记").is_none());
    assert!(cat.match_app_phrase("打开坏的").is_none());
    assert_eq!(cat.targets.len(), 6);
    assert!(merge_app_targets(builtin_targets(), "nope").is_err());
}
