//! v7.0.1: words begun too early, noise that turns into words, clipped commands, answered items.
//! (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §九)
use super::support::Desk;
use crate::asr::cloud;
use crate::config::AppConfig;
use crate::daemon::voice::FAINT_RMS;
use crate::eval::default_eval_bots;
use crate::host::planner::{Decision, HostCore, Moment};
use crate::llama::LlamaServerManager;
use crate::plugins::orca::cli::{DispatchResult, NeedsYouFetchResult, NeedsYouItem, OrcaCli};
use crate::plugins::registry;
use crate::plugins::wechat::contacts::ContactBook;
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::session::handed_over::{HandedOver, Standing, HIDE_SECS};
use crate::session::{VoiceState, VoiceStateMachine};
use crate::wake_audio::segmenter::{Segmenter, Sentence};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const PALETTE: &str = "command_palette";
const WECHAT: &str = "reading_wechat";
const ORCA: &str = "reading_orca_chat";
const REVIEW: &str = "reviewing_needs_you";
const SEND_CARDS: [&str; 3] = ["preview_wechat_draft", "preview_confirm", "confirming_needs_you_reply"];

fn desk() -> Desk {
    let contacts = ContactBook::parse(r#"{"contacts":{"张三":{}}}"#).expect("contacts");
    Desk::new(SwitchCatalog { contacts, ..SwitchCatalog::default() })
}

/// Two sentences, the first of them at `loud`; what becomes of the second?
fn after(first: &str, loud: f32, gap_ms: u64, second: &str, state: &str) -> (Decision, usize) {
    let (desk, start) = (desk(), Instant::now());
    let ctx = desk.ctx(state);
    let mut host = HostCore::new(registry());
    let moment = |from: u64, rms: f32| Moment {
        started: start + Duration::from_millis(from),
        ended: start + Duration::from_millis(from + 500),
        faint: rms < FAINT_RMS,
    };
    host.decide_at(first, moment(0, loud), &ctx, || None);
    let next = host.decide_at(second, moment(500 + gap_ms, 0.11), &ctx, || None);
    (next, host.negated_by)
}

/// The two refusals of 28 December: noise at 0.0058 and 0.0038, read as short words with 「不」 in them.
#[test]
fn noise_never_stops_the_next_command() {
    let desk = desk();
    for noise in ["不。", "没。", "别", "不要", "不知道", "嗯。"] {
        for rms in [0.0038, 0.004, 0.006, 0.0149] {
            for (state, second) in [(WECHAT, "往下滚"), (WECHAT, "发消息"), (PALETTE, "切微信"), (ORCA, "往下滚")] {
                let (next, by) = after(noise, rms, 300, second, state);
                assert!(matches!(next, Decision::Run { .. }), "{noise} {rms} {state}: {next:?}");
                assert_eq!(by, 0);
            }
        }
    }
    // The same word from a person still counts, and noise in between does not use it up.
    let (next, by) = after("不要。", 0.05, 300, "往下滚", WECHAT);
    assert_eq!((next, by), (Decision::Refused("after_negation".to_string()), 2));
    let ctx = desk.ctx(WECHAT);
    let mut host = HostCore::new(registry());
    let now = Instant::now();
    let at = |faint| Moment { started: now, ended: now, faint };
    host.decide_at("别", at(false), &ctx, || None);
    host.decide_at("嗯", at(true), &ctx, || None);
    assert!(matches!(host.decide_at("往下滚", at(false), &ctx, || None), Decision::Refused(_)));
    // A quiet command is still a command.
    assert!(matches!(host.decide_at("往下滚", at(true), &ctx, || None), Decision::Run { .. }));
    // Noise never asks a cloud model either.
    assert_eq!(host.decide_at("帮我看看打开那个", at(true), &ctx, || None), Decision::Unknown { worth_asking: false });
}

#[test]
fn only_a_complete_refusal_stops_the_next_command() {
    for word in ["到底不", "到顶不", "识别", "特别", "级别", "不个", "不可", "没府", "别人"] {
        let (next, _) = after(word, 0.1, 100, "往下滚", WECHAT);
        assert!(matches!(next, Decision::Run { .. }), "{word}: {next:?}");
    }
    for word in ["别", "不", "不要", "不行", "别动", "先别", "停", "不要啊。", "别滚", "别打开"] {
        assert!(matches!(after(word, 0.1, 0, "往下滚", WECHAT).0, Decision::Refused(_)), "{word}");
        assert!(matches!(after(word, 0.1, 800, "往下滚", WECHAT).0, Decision::Refused(_)), "{word}");
        assert!(matches!(after(word, 0.1, 801, "往下滚", WECHAT).0, Decision::Run { .. }), "{word}");
    }
    // Where something can be sent nothing became weaker, not even for a whisper.
    for state in SEND_CARDS {
        for (word, loud) in [("别", 0.1), ("识别", 0.1), ("到底不", 0.1), ("别", 0.004), ("今天天气", 0.004)] {
            for gap in [0, 800, 1500] {
                let next = after(word, loud, gap, "确认发送", state).0;
                assert!(matches!(next, Decision::Hint(_)), "{word} {loud} {gap} {state}: {next:?}");
            }
        }
    }
}

#[test]
fn clipped_and_misheard_navigation_is_understood() {
    let desk = desk();
    let got = |text: &str, state: &str| desk.command(text, state);
    for (words, want) in [
        (["下滚", "往下", "下翻", "向下滚", "往下翻", "网下", "大滚"], "往下滚"),
        (["上滚", "往上", "上翻", "向上滚", "往上翻", "网上", "网上管"], "往上滚"),
    ] {
        for text in words {
            assert_eq!(got(text, REVIEW).as_deref(), Some(want), "{text}");
            assert!(got(text, WECHAT).is_some() && got(text, ORCA).is_some(), "{text}");
        }
    }
    for text in ["第六格", "第六课", "6个", "6个。", "第6个", "六个", "地六个", "嗯第六个", "第刘个"] {
        assert_eq!(got(text, WECHAT).as_deref(), Some("wechat_open_visible_row:6"), "{text}");
    }
    for text in ["一个", "两个", "这个", "不个", "六", "6", "第六感", "别点第六格", "第六格吗", "第几个", "三个人", "十六个小时"] {
        assert_eq!(got(text, WECHAT), None, "{text}");
    }
    for state in ["reading_browser", "reading_screen", "preview_wechat_draft"] {
        assert_eq!(got("6个", state), None, "only the list in WeChat: {state}");
    }
    for text in ["切换机器人", "切换机器仁", "切换机器", "机器人", "切换及其人。"] {
        assert_eq!(got(text, ORCA).as_deref(), Some("切换机器人"), "{text}");
    }
    assert_eq!(got("别切换机器", ORCA), None);
    for text in ["有什么需要我的", "有什么需要我", "有啥需要我", "看看有什么需要我", "有什么需要的", "有什么须要我", "有什么要我的"] {
        assert_eq!(got(text, PALETTE).as_deref(), Some("查看待处理"), "{text}");
    }
    assert_eq!(got("有什么需要的", "listening"), None, "dictated text stays text");
}

/// The recogniser ends plain commands with a question mark. On a card that sends it still stops everything.
#[test]
fn an_added_question_mark_is_ignored_for_navigation_only() {
    let desk = desk();
    for (text, state) in [
        ("往下滚？", WECHAT), ("第二个？", WECHAT), ("到底部？", "reading_browser"), ("列表往下滚?", WECHAT),
        ("显示编号？", "reading_screen"),
    ] {
        let plain = desk.command(text.trim_end_matches(['？', '?']), state);
        assert!(plain.is_some() && desk.command(text, state) == plain, "{text} @ {state}");
    }
    for (text, state) in [
        ("能往下滚？", WECHAT), ("往下滚吗？", WECHAT), ("第几个？", WECHAT), ("第二个？", "reading_browser"), ("微信找张三？", PALETTE), ("打开微信？", PALETTE),
        ("别往下滚？", WECHAT), ("往下滚？？", WECHAT), ("回复？", WECHAT), ("搜索天气是不是？", "reading_browser"),
    ] {
        assert_eq!(desk.command(text, state), None, "{text} @ {state}");
    }
    for state in SEND_CARDS {
        for text in ["确认发送？", "确认发送?", "好的确认发送？", "发送？"] {
            assert_eq!(desk.command_or(text, Some("确认发送"), state), None, "{text} @ {state}");
        }
    }
}

/// Every new spelling above, on every card that can send: none of them sends.
#[test]
fn nothing_new_can_send() {
    let desk = desk();
    let words = [
        "确定发", "确定发送吗", "确认发", "认发送", "发送", "发出去", "可以发送", "确认发送吧", "确认发诉", "谢谢发送", "网上", "大滚", "第六格", "6个", "切换机器",
        "机器人", "有什么需要的",
    ];
    for state in SEND_CARDS {
        for text in words {
            let decision = desk.decide(text, Some("确认发送"), state);
            assert!(!HostCore::new(registry()).sends(&decision), "{text} @ {state}: {decision:?}");
        }
    }
}

/// Speech of 640 ms that begins `delay` ms after the card appeared. The detector notices it 128 ms late.
/// As in `AudioPipeline::sentence_frame`.
fn on_new_card(delay: u64, guard_ms: u64, sends: bool) -> Vec<Sentence> {
    let (mut cut, start) = (Segmenter::default(), Instant::now());
    let mut out = Vec::new();
    cut.set_guard(true);
    for n in 0..70u64 {
        let ms = n * 32;
        let speaks = ms >= delay && ms < delay + 640;
        let noticed = speaks && ms >= delay + 128;
        let level = if speaks { 0.1 } else { 0.0001 };
        // The value says when the frame was heard.
        let frame = [if speaks { 0.1 + (ms - delay) as f32 / 10000.0 } else { 0.0 }; 512];
        cut.follow_room(noticed, level);
        if ms >= guard_ms {
            cut.set_guard(false);
        } else if !sends {
            cut.hold_back(&frame, level);
            continue;
        }
        out.extend(cut.push(&frame, noticed, level, start + Duration::from_millis(ms)));
    }
    out
}

#[test]
fn a_word_begun_too_early_is_whole_or_void() {
    for delay in [0, 100, 200, 400] {
        let heard = on_new_card(delay, 250, false);
        assert_eq!(heard.len(), 1, "{delay} ms");
        let spoken: Vec<f32> = heard[0].pcm.iter().copied().filter(|s| *s > 0.0).collect();
        assert_eq!(spoken.len(), 20 * 512, "{delay} ms: the sentence is complete");
        assert!(spoken[0] < 0.1032, "{delay} ms: it starts with its first frame");
        assert_eq!(heard[0].in_guard, delay < 250, "{delay} ms");
        assert!((600..=640).contains(&heard[0].speech_ms), "{}", heard[0].speech_ms);

        let heard = on_new_card(delay, 800, true);
        assert!(heard.len() == 1 && heard[0].in_guard, "{delay} ms on a card that sends");
    }
    // Begun inside, noticed only outside.
    assert!(on_new_card(750, 800, true)[0].in_guard && on_new_card(800, 800, true)[0].in_guard);
    assert!(!on_new_card(900, 800, true)[0].in_guard);
}

/// Added silence makes the recogniser worse, so only an early beginning makes the lead longer.
#[test]
fn the_lead_grows_only_with_an_early_beginning() {
    for (unnoticed, lead) in [(0, 8), (5, 8), (6, 8), (8, 10), (9, 11), (12, 14), (13, 15), (20, 15)] {
        let (mut cut, now) = (Segmenter::default(), Instant::now());
        let mut out = Vec::new();
        for (n, voice, level) in [(40, false, 0.0001), (unnoticed, false, 0.05), (10, true, 0.05), (12, false, 0.0001)] {
            (0..n).for_each(|_| out.extend(cut.push(&[level; 512], voice, level, now)));
        }
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pcm.len() / 512, lead + 10 + 10, "{unnoticed} frames unnoticed");
    }
}

/// The end of the sentence that opened the card is not the beginning of the next one.
#[test]
fn the_tail_of_the_last_sentence_is_forgotten() {
    let (mut cut, now) = (Segmenter::default(), Instant::now());
    cut.set_guard(true);
    (0..3).for_each(|_| cut.hold_back(&[0.1; 512], 0.1));
    (0..5).for_each(|_| cut.hold_back(&[0.0001; 512], 0.0001));
    cut.set_guard(false);
    let mut out = Vec::new();
    // Speech right at the end of the guard would count as begun inside it.
    for voice in [vec![false; 4], vec![true; 10], vec![false; 12]].concat() {
        let level = if voice { 0.05 } else { 0.0001 };
        out.extend(cut.push(&[level; 512], voice, level, now));
    }
    assert_eq!(out.len(), 1);
    assert!(out[0].pcm.iter().all(|s| *s < 0.09) && !out[0].in_guard);
}

/// A sentence that is void can take a message back; it cannot make the next confirmation useless.
#[test]
fn a_void_sentence_only_counts_against_sending() {
    let (desk, now) = (desk(), Instant::now());
    for state in SEND_CARDS {
        for (said, sent) in [("确认发送", true), ("好的", true), ("发送", false), ("别", false), ("", false), ("重说", false)] {
            let mut host = HostCore::new(registry());
            host.passed_over(Some(said), now, &desk.ctx(state));
            let next = host.decide("确认发送", now, now, &desk.ctx(state), || None);
            assert_eq!(host.sends(&next), sent, "{said} @ {state}");
        }
    }
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let daemon = std::fs::read_to_string(src.join("daemon/voice.rs")).expect("voice.rs");
    let at = |what: &str| daemon.find(what).unwrap_or_else(|| panic!("{what}"));
    assert!(at("if heard.in_guard && self.host.can_send(") < at("_ => self.on_card_sentence(&heard, &text, around, &owner)"));
    for field in ["since_transition_ms", "started_in_guard", "speech_ms", "neg_trigger_len"] {
        assert!(daemon.contains(&format!("\"{field}\"")), "{field} is logged");
    }
}

pub fn item(number: u64, event_id: &str) -> NeedsYouItem {
    NeedsYouItem {
        environment: "local".to_string(),
        host_label: "本机".to_string(),
        bot_name: "主助理".to_string(),
        high_risk: false,
        number,
        event_id: event_id.to_string(),
        title: "示例事项".to_string(),
        context: "示例背景".to_string(),
        prompt: "是否继续？".to_string(),
        multi: false,
        options: vec![],
        decisions: vec![],
    }
}

fn fetched(items: &[NeedsYouItem], answered: bool) -> NeedsYouFetchResult {
    NeedsYouFetchResult {
        items: items.to_vec(),
        failed_hosts: Vec::new(),
        answered: if answered { vec![("local".to_string(), "主助理".to_string())] } else { Vec::new() },
    }
}

#[test]
fn an_answered_item_stays_away_for_half_an_hour_across_restarts() {
    let path = std::env::temp_dir().join(format!("orcavoice-handed-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let t = 1_000_000;
    let mut kept = HandedOver::load(&path);
    assert_eq!(kept.standing(&item(7, "e1"), t), Standing::Open);
    kept.add(&item(7, "e1"), t);
    kept.add(&item(8, ""), t);

    let disk = std::fs::read_to_string(&path).expect("saved");
    for word in ["主助理", "示例事项", "示例背景", "是否继续", "本机"] {
        assert!(!disk.contains(word), "{word} on disk: {disk}");
    }
    let mut kept = HandedOver::load(&path);
    for it in [item(7, "e1"), item(8, "")] {
        assert_eq!(kept.standing(&it, t + 121), Standing::Waiting, "120 s used to be the end of it");
        assert_eq!(kept.standing(&it, t + HIDE_SECS - 1), Standing::Waiting);
        assert_eq!(kept.standing(&it, t + HIDE_SECS), Standing::Overdue(30));
        assert_eq!(kept.standing(&it, t - 1), Standing::Open, "a clock that was set back");
    }
    // A new question on the same item, with or without a number of its own.
    let mut asked_anew = item(8, "");
    asked_anew.prompt = "用哪个方案？".to_string();
    assert_eq!(kept.standing(&item(7, "e2"), t + 5), Standing::Open);
    assert_eq!(kept.standing(&asked_anew, t + 5), Standing::Open);
    let elsewhere = NeedsYouItem { environment: "remote-a".to_string(), ..item(7, "e1") };
    assert_eq!(kept.standing(&elsewhere, t + 5), Standing::Open);

    // Gone from the list: forgotten. Not listed because nobody answered: kept.
    assert!(kept.refresh(&fetched(&[], false), t + 10).is_empty());
    assert_eq!(kept.standing(&item(7, "e1"), t + 10), Standing::Waiting);
    kept.refresh(&fetched(&[item(8, "")], true), t + 10);
    assert_eq!(HandedOver::load(&path).standing(&item(7, "e1"), t + 11), Standing::Open);
    assert_eq!(HandedOver::load(&path).standing(&item(8, ""), t + 11), Standing::Waiting);

    std::fs::write(&path, "{broken").expect("write");
    assert_eq!(HandedOver::load(&path).standing(&item(8, ""), t), Standing::Open);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn the_card_says_honestly_where_an_answer_stands() {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::new(LlamaServerManager::new(cfg)), bots);
    let fetch = |sm: &mut VoiceStateMachine, items: &[NeedsYouItem], answered: bool| {
        sm.enter_loading_needs_you(sm.epoch + 1, "test");
        assert!(sm.apply_needs_you_fetched(sm.epoch, Ok(fetched(items, answered))));
    };
    fetch(&mut sm, &[item(7, "e1")], true);
    sm.enter_confirming_needs_you_reply("test");
    let (epoch, _, _) = sm.prepare_needs_you_send("同意", sm.epoch).expect("sent");
    let done = OrcaCli::new(true, Vec::new()).send_needs_you_reply(&item(7, "e1"), "同意");
    assert!(sm.on_needs_you_send_finished(epoch, DispatchResult { message: "已转交 主助理，等待对方签收".to_string(), ..done }));
    assert_eq!(sm.toast_text, "已转交 主助理，等待对方签收");

    fetch(&mut sm, &[item(7, "e1")], true);
    assert_eq!((sm.state, sm.toast_text.as_str()), (VoiceState::Toast, "没有新的待处理 · 1 项已转交，等待对方签收"));
    // The bot asks something else.
    fetch(&mut sm, &[item(7, "e2")], true);
    assert_eq!(sm.state, VoiceState::ReviewingNeedsYou);

    let now = crate::session::handed_over::now_secs();
    sm.handed_over.add(&item(7, "e2"), now - HIDE_SECS);
    fetch(&mut sm, &[item(7, "e2")], true);
    assert!(sm.state == VoiceState::ReviewingNeedsYou && sm.status_hint.starts_with("已转交 30 分钟，对方未签收"), "{}", sm.status_hint);

    // An offline bot has not taken anything.
    fetch(&mut sm, &[], false);
    assert_eq!(sm.toast_text, "目前没有需要你处理的任务");
    fetch(&mut sm, &[item(9, "e3")], true);
    assert!(sm.status_hint.starts_with("主助理 已签收，处理中"), "{}", sm.status_hint);
    fetch(&mut sm, &[item(9, "e3")], true);
    assert!(!sm.status_hint.contains("签收"), "said once");
}

#[test]
fn the_handoff_begins_with_what_the_bot_has_to_do() {
    let body = OrcaCli::format_needs_you_reply_body(&item(42, "e1"), " 同意，按方案二\n继续 ");
    let lines: Vec<&str> = body.lines().collect();
    assert_eq!(lines[0], "【主人已批复事项 #42，请先更新状态】");
    assert!(lines[1].starts_with("1. 运行 orca bot item show 42 "));
    assert!(lines[2].starts_with("2. 立即运行 orca bot item set 42 --status in-progress "));
    assert!(lines[3].starts_with("3. ") && lines[4].contains("不要改状态"));
    assert!(body.contains("提问：是否继续？\n") && body.ends_with("主人回复：同意，按方案二\n继续"), "{body}");
    let src = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/plugins/orca/cli.rs")).expect("cli.rs");
    assert!(src.contains("\"已转交 {}，等待对方签收\"") && !src.contains("处理批复（处理中）"));
}

/// Answers every request with `status` and `body`, and hands over what came in.
fn service(status: &'static str, body: &'static str) -> (String, std::sync::mpsc::Receiver<Vec<u8>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
    let base = format!("http://{}/v1", listener.local_addr().expect("address"));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
            let (mut all, mut part) = (Vec::new(), [0; 8192]);
            while let Ok(n @ 1..) = s.read(&mut part) {
                all.extend_from_slice(&part[..n]);
                if all.windows(4).any(|w| w == b"--\r\n") {
                    break;
                }
            }
            let _ = tx.send(all);
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (base, rx)
}

#[test]
fn the_speech_service_can_be_tested_without_a_voice() {
    let key = || Some("example-key".to_string());
    let (base, got) = service("200 OK", r#"{"text":""}"#);
    let (ok, _, message) = cloud::test_connection(&base, "example-asr", key());
    assert!(ok && message.is_empty(), "an empty text is an answer: {message}");
    let request = got.recv().expect("request");
    let text = String::from_utf8_lossy(&request);
    assert!(text.starts_with("POST /v1/audio/transcriptions") && text.contains("example-asr") && text.contains("RIFF"));
    for (status, body, says) in [
        ("401 Unauthorized", "{}", "API Key"),
        ("404 Not Found", "{}", "404"),
        ("200 OK", "<html>", "转写格式"),
        ("500 Oops", "{}", "http_500"),
    ] {
        let (ok, _, message) = cloud::test_connection(&service(status, body).0, "example-asr", key());
        assert!(!ok && message.contains(says), "{status}: {message}");
    }
    assert!(!cloud::test_connection("", "example-asr", key()).0);
    let command = json!({ "cmd": "test_asr_connection", "base_url": base, "model": "m" }).to_string();
    assert!(serde_json::from_str::<crate::ipc::UiCommand>(&command).is_ok());
}

/// `fetch_update` is deprecated on the newer compiler some computers have.
#[test]
fn no_deprecated_atomics() {
    fn walk(dir: &std::path::Path) {
        for entry in std::fs::read_dir(dir).expect("dir").flatten().map(|e| e.path()) {
            if entry.is_dir() {
                walk(&entry);
            } else if !entry.ends_with("v701.rs") {
                assert!(!std::fs::read_to_string(&entry).expect("text").contains(".fetch_update("), "{entry:?}");
            }
        }
    }
    walk(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"));
}
