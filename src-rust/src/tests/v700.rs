//! Acceptance tests of docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §十 (A1..A7).
use super::support::Desk;
use crate::asr::{cloud, cloud_or, AsrMode, AsrOutput, CLOUD_DEADLINE, MAX_CLOUD_REQUESTS};
use crate::cloud_api::{winhttp_send, HttpBody};
use crate::config::AppConfig;
use crate::daemon::voice::{hotwords, is_superseded};
use crate::eval::default_eval_bots;
use crate::host::llm_planner::{offered, parse_answer, request, Question};
use crate::host::planner::{Decision, HostCore, Layout};
use crate::host::policy::{Gate, PolicyGate, Source};
use crate::host::tool::{ActionPlan, RiskTier, ToolCall};
use crate::llama::LlamaServerManager;
use crate::plugins::browser::bookmarks::{BookmarkIndex, Found};
use crate::plugins::browser::sites::SiteBook;
use crate::plugins::wechat::contacts::{ContactBook, ContactMatch};
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::plugins::{registry, Choice, DESK};
use crate::session::control::AppReadingMode;
use crate::session::{SessionEffect, VoiceState, VoiceStateMachine, WetypeFinalOutcome};
use crate::wake_audio::segmenter::{Segmenter, END_SILENCE_FRAMES, LEAD_FRAMES};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PALETTE: &str = "command_palette";
const PICKER: &str = "choosing_bot_to_open";
const WECHAT: &str = "reading_wechat";
const BROWSER: &str = "reading_browser";
const SCREEN: &str = "reading_screen";
const DRAFT: &str = "preview_wechat_draft";
const ALL_STATES: [&str; 17] = [
    "standby", "listening", "listening_needs_you_custom", "preview_confirm", "choosing_bot", PICKER, PALETTE,
    "reading_orca_chat", "reviewing_needs_you", "confirming_needs_you_reply", "switching_app", "toast", WECHAT,
    BROWSER, SCREEN, DRAFT, "sending",
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Every source file with one of `extensions` below `dir`, with its text.
fn sources(dir: &Path, extensions: &[&str]) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("source dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(sources(&path, extensions));
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.contains(&e)) {
            let text = std::fs::read_to_string(&path).expect("utf-8 source");
            out.push((path, text));
        }
    }
    out
}

fn code_of(src: &str) -> String {
    src.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

fn catalog() -> SwitchCatalog {
    let json = r#"{"contacts":{"张三":{"alias":"三哥"}},"work_groups":["示例研发群"]}"#;
    SwitchCatalog { contacts: ContactBook::parse(json).expect("contacts"), ..SwitchCatalog::default() }
}

fn desk() -> Desk {
    Desk::new(catalog())
}

fn machine() -> VoiceStateMachine {
    let cfg = AppConfig::default();
    let bots = default_eval_bots(&cfg);
    let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::new(LlamaServerManager::new(cfg)), bots);
    sm.set_switch_catalog(Arc::new(catalog()));
    sm
}

fn plan(steps: &[ToolCall]) -> ActionPlan {
    ActionPlan { steps: steps.to_vec() }
}

#[test]
fn a1_every_source_file_is_at_most_1200_lines() {
    for dir in ["src-rust/src", "src-ui"] {
        for (path, text) in sources(&repo().join(dir), &["rs", "cs"]) {
            assert!(text.lines().count() <= 1200, "{path:?}: {}", text.lines().count());
        }
    }
}

/// Only the browser's address bar gets the confirm key; WeChat is sent with one mouse click after the checks.
#[test]
fn a2_the_confirm_key_is_for_the_address_bar_only() {
    let ui: Vec<(String, String)> = sources(&repo().join("src-ui"), &["cs"])
        .into_iter()
        .map(|(path, text)| (path.file_name().expect("name").to_string_lossy().into_owned(), code_of(&text)))
        .collect();
    let file = |name: &str| &ui.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("{name}")).1;
    let holders: Vec<&str> =
        ui.iter().filter(|(_, code)| code.to_lowercase().contains("0x0d")).map(|(name, _)| name.as_str()).collect();
    assert_eq!(holders, ["BrowserNavBridge.cs"]);
    for (name, code) in &ui {
        let lower = code.to_lowercase();
        for banned in ["vk_return", "sendkeys", "keyeventf_unicode"] {
            assert!(!lower.contains(banned) || name.ends_with("SelfTest.cs"), "{banned} in {name}");
        }
    }

    // Every key press goes through the check that a browser is in front, made right before the input.
    let browser = file("BrowserNavBridge.cs");
    assert_eq!(browser.matches("NativeInput.Chord(").count(), 1);
    assert!(browser.contains("NativeInput.Chord(keys, mayPress);"));
    assert!(browser.contains("Press(() => RequireBar(this, t => SameAddress(t, typed)), Enter);"));
    assert!(browser.contains("Press(() => RequireBar(this, t => t.Length == 0), NativeInput.Ctrl, 'V');"));
    let guard = &browser[browser.find("static void RequireBar(").expect("guard")..];
    assert!(guard.find("f.AddressText()") < guard.find("f.RequireFront();"));
    assert!(browser.contains("Browsers = { \"chrome\", \"msedge\" }"));
    assert!(browser.contains("Array.IndexOf(Browsers, AppWindowBridge.ProcessOf(AppWindowBridge.Foreground())) < 0"));
    assert_eq!(browser.matches(", Enter)").count(), 1);
    assert_eq!(browser.matches("f.Confirm(typed);").count(), 1);
    let at = |code: &str, what: &str| code.find(what).unwrap_or_else(|| panic!("{what}"));
    assert!(at(browser, "SameAddress(t, typed)") < at(browser, "f.Confirm(typed);"));

    // One place sends in WeChat, after the title and the button were checked again on the last picture.
    for name in ["WeChatComposeBridge.cs", "WeChatListScanner.cs"] {
        for banned in ["VK_", "NativeInput.Chord", "SendInput"] {
            assert!(!file(name).contains(banned), "{banned} in {name}");
        }
    }
    let shipped = ui.iter().filter(|(name, _)| !name.ends_with("SelfTest.cs"));
    assert_eq!(shipped.map(|(_, code)| code.matches(".ClickSend(").count()).sum::<usize>(), 1);
    let compose = file("WeChatComposeBridge.cs");
    let order = ["chat.PasteDraft(text);", "var last = RequireSameChat(", "if (!chat.HasText(last))", "if (!send) return", "chat.ClickSend(last);"];
    assert!(order.windows(2).all(|w| at(compose, w[0]) < at(compose, w[1])));
}

/// Gate A R1 P1-1: whatever stands before 「确认发送」 and is not on the short list of openers.
#[test]
fn only_a_plain_confirmation_sends() {
    let desk = desk();
    let send_cards = [DRAFT, "preview_confirm", "confirming_needs_you_reply"];
    let refused = [
        "无需", "无须", "免", "甭", "勿", "莫", "拒绝", "停止", "禁止", "谁", "何时", "怎样", "为何", "谁来", "稍后", "等下",
        "待会", "晚点", "明天", "以后", "撤回", "停", "忘了", "哪能", "难道", "核实", "个人", "不", "先别", "行不行", "好吗", "他说", "哪", "再",
    ];
    for state in send_cards {
        for before in refused {
            for text in [format!("{before}确认发送"), format!("{before}，确认发送。"), format!("好的{before}确认发送")] {
                assert_eq!(desk.command_or(&text, Some("确认发送"), state), None, "{text} @ {state}");
            }
        }
        for after in ["吗", "么", "嘛", "吧", "呢", "了", "前", "？", "?", "之前改一下", "但是等一下", "还是算了", "给谁", "失败"] {
            let text = format!("确认发送{after}");
            // 「…还是算了」 may close the card.
            let got = desk.command_or(&text, Some("确认发送"), state);
            assert!(got.as_deref().is_none_or(|c| c == "关闭"), "{text} @ {state}: {got:?}");
        }
        for text in ["确定发", "确定发送吗", "确认回复", "确认提交", "发送", "确认", "确认确认发送", "确认发送确认发送"] {
            assert_eq!(desk.command_or(text, Some("确认发送"), state), None, "{text} @ {state}");
        }
        for before in ["", "好", "好的", "嗯", "行", "请", "那", "直接"] {
            for text in [format!("{before}确认发送"), format!("{before}，确认发送。")] {
                assert_eq!(desk.command(&text, state).as_deref(), Some("确认发送"), "{text} @ {state}");
            }
        }
    }
}

/// Gate A R1 P2-1: a message that was taken back needs a second, separate confirmation.
#[test]
fn a_message_taken_back_is_not_sent_by_the_next_word() {
    let desk = desk();
    let start = Instant::now();
    let at = |secs: f32| start + Duration::from_secs_f32(secs);
    for state in [DRAFT, "preview_confirm", "confirming_needs_you_reply"] {
        let ctx = desk.ctx(state);
        let mut host = HostCore::new(registry());
        let say = |host: &mut HostCore, text: &str, from: f32| {
            let decision = host.decide(text, at(from), at(from + 0.8), &ctx, || None);
            host.sends(&decision)
        };
        assert!(say(&mut host, "确认发送", 0.0), "{state}");
        for word in ["不要发送", "先别发送", "等一下", "停", "别", "算了", "等等", "稍后再说", "无需"] {
            for pause in [1.0, 2.0, 30.0] {
                host.new_card();
                assert!(!say(&mut host, word, 0.0));
                assert!(!say(&mut host, "确认发送", 0.8 + pause), "{word}, {pause} s later, {state}");
                assert!(say(&mut host, "确认发送", 3.0 + pause), "asked for twice after {word}, {state}");
            }
        }
        // One syllable may be a 「停」 with a knock on it (v7.1.0).
        for yes in ["好的", "好了", "可以。"] {
            host.new_card();
            assert!(!say(&mut host, yes, 0.0) && say(&mut host, "确认发送", 1.0), "{yes}, {state}");
        }
        // Anything that was not understood counts for a moment only.
        host.new_card();
        assert!(!say(&mut host, "今天天气真好", 0.0) && !say(&mut host, "确认发送", 1.0), "{state}");
        host.new_card();
        assert!(!say(&mut host, "今天天气真好", 0.0) && say(&mut host, "确认发送", 4.0), "{state}");
        // The next message starts afresh.
        assert!(!say(&mut host, "等一下", 5.0));
        host.new_card();
        assert!(say(&mut host, "确认发送", 9.0), "{state}");
    }
}

/// Gate A R2 P2-1: a sentence read too late, not at all or as nothing never reaches `decide`, and still counts.
#[test]
fn a_sentence_that_was_passed_over_raises_a_doubt() {
    let desk = desk();
    let start = Instant::now();
    let at = |secs: f32| start + Duration::from_secs_f32(secs);
    for state in [DRAFT, "preview_confirm", "confirming_needs_you_reply"] {
        let ctx = desk.ctx(state);
        // Passed over at 1 s, then 「确认发送」 at `from`: is it sent?
        let sent = |text: Option<&str>, from: f32| {
            let mut host = HostCore::new(registry());
            let doubted = host.passed_over(text, at(1.0), &ctx);
            let mut confirm = |from: f32| {
                let decision = host.decide("确认发送", at(from), at(from + 0.8), &ctx, || None);
                host.sends(&decision)
            };
            let first = confirm(from);
            assert!(first || doubted, "{text:?} @ {state}");
            assert!(first || confirm(from + 2.0), "asked for twice, {text:?} @ {state}");
            first
        };
        for word in ["不要发送", "先别发送", "等一下", "停", "重说", "关闭"] {
            assert!(!sent(Some(word), 1.5) && !sent(Some(word), 20.0), "{word} @ {state}");
        }
        for unread in [None, Some(""), Some("。"), Some("今天天气真好")] {
            assert!(!sent(unread, 2.0) && sent(unread, 4.0), "{unread:?} @ {state}");
        }
        for yes in ["确认发送", "好的，确认发送。", "好的"] {
            assert!(sent(Some(yes), 1.5), "{yes} @ {state}");
        }
    }
    assert!(!HostCore::new(registry()).passed_over(Some("不要"), start, &desk.ctx(WECHAT)), "nothing to send here");
    // Every way out of the daemon before `decide` leaves its mark.
    let daemon = std::fs::read_to_string(repo().join("src-rust/src/daemon/voice.rs")).expect("voice.rs");
    assert_eq!(daemon.matches("self.pass_over(").count(), 5);
}

/// Gate A R1 P2-3: a number is clicked only after the user has seen and said it.
#[test]
fn numbers_are_for_the_user_alone() {
    let (registry, desk) = (registry(), desk());
    let click = || ToolCall::new("click_number").with("number", 2);
    let scroll = || ToolCall::new("scroll_region").with("pane", "main").with("direction", "down");
    for state in [BROWSER, SCREEN] {
        assert!(matches!(PolicyGate::check(&registry, click().into(), Source::Rules, state), Gate::Run(_)));
        for source in [Source::Cloud, Source::Template] {
            assert!(matches!(PolicyGate::check(&registry, click().into(), source, state), Gate::Refuse(_)));
        }
        assert!(offered(&registry, state).iter().all(|t| t.name != "click_number"));
        for first in [scroll(), ToolCall::new("focus_app").with("app", "browser")] {
            let both = plan(&[first, click()]);
            assert!(matches!(PolicyGate::check(&registry, both, Source::Rules, state), Gate::Refuse(_)));
        }
        for text in ["往下滚然后点二", "往下滚，点二。", "显示编号然后点二"] {
            assert!(!desk.command(text, state).is_some_and(|c| c.contains("click_number")), "{text} @ {state}");
        }
    }
}

/// Gate A R1 P2-6 and P1-2: no log line may hold what was said, typed or sent.
#[test]
fn logs_hold_no_words_of_the_user() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut lines = 0;
    for (path, text) in sources(&src, &["rs"]) {
        if path.components().any(|c| ["tests", "eval"].iter().any(|d| c.as_os_str() == *d)) {
            continue;
        }
        let code = code_of(&text);
        for call in code.split("log_event(").skip(1) {
            let call = call.split(");").next().unwrap_or("");
            lines += 1;
            for field in ["\"text\"", "\"input\"", "\"asr\"", "\"raw_output\"", "\"body\"", "\"prompt\"", "\"sentence\"", "\"query\"", "\"title\"", "preview\":", ".take(", "clean_message", "\"decision\": trace"] {
                assert!(!call.contains(field), "{field} in a log line of {path:?}: {call}");
            }
        }
    }
    assert!(lines > 60, "only {lines} log lines found");
    for (path, text) in sources(&repo().join("src-ui"), &["cs"]) {
        for call in code_of(&text).split("UiLogger.").skip(1) {
            let call = call.split(");").next().unwrap_or("");
            for word in ["jsonLine", "Serialize(", ".Password", "draft_action"] {
                assert!(!call.contains(word), "{word} in a log line of {path:?}: {call}");
            }
        }
    }
    let ipc = std::fs::read_to_string(repo().join("src-ui/IpcClient.cs")).expect("IpcClient.cs");
    assert_eq!(ipc.matches("_json.Serialize(").count(), 1, "messages leave through one place");
}

/// Accepts connections one after the other and hands each to `answer`.
fn server(answer: impl Fn(std::net::TcpStream) + Send + 'static) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || listener.incoming().flatten().for_each(&answer));
    port
}

/// Gate A R1 P2-5: WinHTTP limits each wait, not the whole request; a server that sends one byte at a time
/// used to keep it alive for as long as it liked.
#[test]
fn a_slow_server_cannot_hold_a_request() {
    use std::io::{Read, Write};
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 4000\r\n\r\n";
    let drip = |skip: usize| {
        move |mut s: std::net::TcpStream| {
            let _ = s.read(&mut [0; 4096]);
            let _ = s.write_all(&head.as_bytes()[..skip]);
            for b in head.as_bytes()[skip..].iter().chain(std::iter::repeat_n(&b' ', 400)) {
                if s.write_all(&[*b]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    let silent = |s: std::net::TcpStream| {
        std::thread::sleep(Duration::from_secs(8));
        drop(s);
    };
    for (what, port) in [("body", server(drip(head.len()))), ("headers", server(drip(9))), ("nothing", server(silent))] {
        let started = Instant::now();
        let big = vec![0u8; 300_000];
        let body = HttpBody { content_type: "audio/wav", bytes: &big };
        let got = winhttp_send("POST", &format!("http://127.0.0.1:{port}/v1/x"), Some("k"), Some(body), 700);
        assert!(got.is_err(), "{what}: {got:?}");
        let took = started.elapsed();
        assert!(took < Duration::from_millis(1500), "{what}: {took:?}");
    }
}

/// A redirect would carry the key to another host.
#[test]
fn the_key_does_not_follow_a_redirect() {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let visits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&visits);
    let other = server(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    let first = server(move |mut s| {
        let _ = s.read(&mut [0; 4096]);
        let _ = s.write_all(
            format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: http://localhost:{other}/\r\nContent-Length: 0\r\n\r\n").as_bytes(),
        );
    });
    let got = winhttp_send("GET", &format!("http://127.0.0.1:{first}/v1/models"), Some("k"), None, 3000);
    assert_eq!(got.expect("answer").0, 307);
    assert_eq!(visits.load(Ordering::SeqCst), 0);
}

#[test]
fn a_contact_is_found_however_the_name_is_written() {
    let book = |json: &str| ContactBook::parse(json).expect("contacts");
    let desk = desk();
    for said in ["微信找张3", "微信找张三。", "打开微信找账3", "微信找帐三"] {
        assert_eq!(desk.command(said, WECHAT).as_deref(), Some("微信找:0"), "{said}");
    }
    assert_eq!(desk.command("微信找张4", WECHAT), None);
    // Two people whose names now sound the same: nobody is opened.
    let two = book(r#"{"contacts":[{"wechat_name":"张三"},{"wechat_name":"张3"}]}"#);
    assert_eq!(two.lookup("张三"), ContactMatch::Ambiguous);
}

/// Two scripts compile the UI; a file missing from either list breaks one of them.
#[test]
fn both_build_scripts_compile_every_ui_file() {
    let mut files: Vec<String> = sources(&repo().join("src-ui"), &["cs"])
        .into_iter()
        .map(|(path, _)| format!("\"{}\"", path.file_name().expect("name").to_string_lossy()))
        .collect();
    files.sort_unstable();
    for script in ["build.ps1", "src-ui/build.ps1"] {
        let text = std::fs::read_to_string(repo().join(script)).expect(script);
        let missing: Vec<_> = files.iter().filter(|f| !text.contains(f.as_str())).collect();
        assert!(missing.is_empty(), "{script}: {missing:?}");
    }
}

#[test]
fn a3_layers_only_look_down() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let above = ["crate::host", "crate::plugins", "crate::session", "crate::daemon", "crate::eval", "crate::ipc"];
    for layer in ["wake_audio", "asr"] {
        for (path, text) in sources(&src.join(layer), &["rs"]) {
            let code = code_of(&text);
            for upper in above {
                assert!(!code.contains(upper), "{path:?} uses {upper}");
            }
        }
    }
    for (path, text) in sources(&src.join("wake_audio"), &["rs"]) {
        assert!(!code_of(&text).contains("crate::asr"), "{path:?} recognises commands");
    }
    for (path, text) in sources(&src.join("host"), &["rs"]) {
        let code = code_of(&text).to_lowercase();
        for app in ["微信", "wechat", "chrome", "edge", "浏览器", "orca", "欧卡", "wps"] {
            assert!(!code.contains(app), "{path:?} names {app}");
        }
    }
    // The 14M recogniser survives in the benchmark only, the command keyword table nowhere.
    for (path, text) in sources(&src, &["rs"]) {
        let relative = path.strip_prefix(&src).expect("below src").to_string_lossy().replace('\\', "/");
        let (code, is_test) = (code_of(&text), relative.starts_with("tests/"));
        if !["sherpa_ffi.rs", "asr/bench.rs"].contains(&relative.as_str()) && !is_test {
            assert!(!code.contains("StreamingAsr"), "{relative}");
        }
        assert!(is_test || !code.contains("keywords_cmd"), "{relative}");
    }
}

#[test]
fn a4_every_tool_is_declared_once_and_completely() {
    let registry = registry();
    let mut names: Vec<&str> = registry.specs().map(|s| s.name).collect();
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "a tool name is used twice");
    for wanted in [
        "focus_app", "scroll_region", "show_numbers", "hide_numbers", "click_number", "focus_input", "switch_tab",
        "new_tab", "open_url", "search_web", "open_bookmark", "check_needs_you", "list_bots", "talk_to_bot",
        "switch_orca_bot_inplace", "wechat_list_scroll", "wechat_open_visible_row", "wechat_open_contact",
        "wechat_chat_scroll", "wechat_focus_input", "wechat_dictate_and_send",
    ] {
        assert!(names.contains(&wanted), "{wanted}");
    }
    for spec in registry.specs() {
        assert!(!spec.about.is_empty() && !spec.states.is_empty(), "{}", spec.name);
        assert!(spec.states.iter().all(|s| ALL_STATES.contains(s)), "{} names an unknown card", spec.name);
        assert_eq!(spec.parameters()["additionalProperties"], json!(false));
        assert!(spec.risk == RiskTier::L0Reversible || !(spec.may_lead || spec.may_follow), "{}", spec.name);
        if let Some(opener) = spec.confirm_via {
            assert!(registry.spec(opener).is_some_and(|o| o.opens_confirmation()), "{}", spec.name);
        }
    }
}

#[test]
fn a4_nobody_but_the_user_writes_or_sends() {
    let registry = registry();
    let check = |p: ActionPlan, source, state| PolicyGate::check(&registry, p, source, state);
    let mut sending = 0;
    for spec in registry.specs().filter(|s| s.risk != RiskTier::L0Reversible) {
        let call = ToolCall::new(spec.name);
        for state in ALL_STATES {
            assert!(matches!(check(call.clone().into(), Source::Template, state), Gate::Refuse(_)), "{}", spec.name);
            match check(call.clone().into(), Source::Cloud, state) {
                Gate::Refuse(_) => {}
                // At most the card on which the user confirms.
                Gate::Run(p) | Gate::Confirm(p) => {
                    assert_eq!((p.steps.len(), p.steps[0].tool.as_str()), (1, "wechat_dictate_and_send"));
                    assert_eq!(state, WECHAT);
                }
            }
            let twice = plan(&[ToolCall::new("hide_numbers"), call.clone()]);
            assert!(matches!(check(twice, Source::Rules, state), Gate::Refuse(_)), "{} in a chain", spec.name);
        }
        for offer in ALL_STATES.iter().flat_map(|s| offered(&registry, s)) {
            assert!(offer.name != spec.name || spec.opens_confirmation(), "{} is offered to a model", spec.name);
        }
        sending += usize::from(spec.risk == RiskTier::L2ExternalSend);
    }
    assert_eq!(sending, 3, "Orca message, Orca reply, WeChat message");
}

#[test]
fn a4_malformed_plans_are_refused() {
    let registry = registry();
    let list = || ToolCall::new("wechat_list_scroll").with("direction", "down");
    let row = |n: i64| ToolCall::new("wechat_open_visible_row").with("row", n);
    for (what, bad) in [
        ("empty", plan(&[])),
        ("three steps", plan(&[list(), list(), row(1)])),
        ("unknown tool", plan(&[ToolCall::new("run_program")])),
        ("missing argument", plan(&[ToolCall::new("wechat_list_scroll")])),
        ("unknown argument", plan(&[list().with("force", true)])),
        ("value outside the list", plan(&[ToolCall::new("wechat_list_scroll").with("direction", "left")])),
        ("row 0", plan(&[row(0)])),
        ("row 13", plan(&[row(13)])),
        ("wrong type", plan(&[ToolCall::new("wechat_open_visible_row").with("row", "1")])),
        ("two lines", plan(&[ToolCall::new("search_web").with("query", "a\nb")])),
        ("too long", plan(&[ToolCall::new("search_web").with("query", "字".repeat(61))])),
        ("cannot lead", plan(&[ToolCall::new("search_web").with("query", "天气"), list()])),
    ] {
        for source in [Source::Rules, Source::Cloud] {
            assert!(matches!(PolicyGate::check(&registry, bad.clone(), source, WECHAT), Gate::Refuse(_)), "{what}");
        }
    }
    assert!(matches!(PolicyGate::check(&registry, plan(&[list(), row(2)]), Source::Cloud, WECHAT), Gate::Run(_)));
    for state in ["listening", "sending", DRAFT, "preview_confirm", PICKER] {
        assert!(matches!(PolicyGate::check(&registry, plan(&[list()]), Source::Rules, state), Gate::Refuse(_)), "{state}");
    }
}

#[test]
fn cloud_answers_are_read_strictly() {
    let chat = |calls: Value| json!({ "choices": [{ "message": { "tool_calls": calls } }] }).to_string();
    let call = |name: &str, args: &str| json!({ "function": { "name": name, "arguments": args } });
    let good = parse_answer(&chat(json!([call("search_web", r#"{"query":"天气"}"#)]))).expect("one call");
    assert_eq!(good, ToolCall::new("search_web").with("query", "天气").into());
    let responses = json!({ "output": [
        { "type": "reasoning" },
        { "type": "function_call", "name": "new_tab", "arguments": "" },
    ] });
    assert_eq!(parse_answer(&responses.to_string()), Ok(ToolCall::new("new_tab").into()));
    let three = json!([call("new_tab", "{}"), call("new_tab", "{}"), call("new_tab", "{}")]);
    for bad in [
        "not json".to_string(),
        "{}".to_string(),
        chat(json!([])),
        chat(three),
        chat(json!([call("search_web", "{broken")])),
        chat(json!([call("search_web", "[1]")])),
        chat(json!([{ "function": { "arguments": "{}" } }])),
        json!({ "choices": [{ "message": { "content": "好的，已经发送" } }] }).to_string(),
    ] {
        assert!(parse_answer(&bad).is_err(), "{bad}");
    }
}

#[test]
fn cloud_questions_hold_no_names_or_addresses() {
    let registry = registry();
    let q = Question {
        sentence: "把示例周报打开看看".to_string(),
        state: WECHAT.to_string(),
        numbered_items: 0,
        titles: vec!["示例周报".to_string()],
    };
    for wire in ["chat_completions", "responses"] {
        let cfg = AppConfig {
            cloud_base_url: "https://api.example.com/v1".to_string(),
            cloud_model: "demo".to_string(),
            cloud_wire_api: wire.to_string(),
            ..AppConfig::default()
        };
        let (url, body) = request(&cfg, &q, &offered(&registry, WECHAT));
        assert!(url.starts_with("https://api.example.com/v1/"), "{url}");
        let text = body.to_string();
        assert!(text.contains("示例周报") && text.contains("wechat_list_scroll"));
        for private in ["wechat_send_draft", "wechat_fill_draft", "orca_send_draft", "张三", "主助理", "https://"] {
            assert!(!text.contains(private), "{private} in the request");
        }
    }
    let names = hotwords(&catalog(), &default_eval_bots(&AppConfig::default()));
    assert!(!names.is_empty() && !names.iter().any(|n| n.contains("张三") || n.contains("研发群")), "{names:?}");
}

/// The fallback is already there when the cloud is late, broken or silent.
#[test]
fn cloud_recognition_falls_back_to_the_local_text() {
    let out = |text: &str, provider| Ok(AsrOutput { text: text.to_string(), provider, elapsed_ms: 1, ..Default::default() });
    let local = move || out("本机", "local");
    assert_eq!(cloud_or(move || out("云端", "cloud"), local).expect("text").text, "云端");
    assert_eq!(cloud_or(move || out("  ", "cloud"), local).expect("text").text, "本机");
    assert_eq!(cloud_or(|| Err("http_500".to_string()), local).expect("text").text, "本机");
    let started = Instant::now();
    let late = move || {
        std::thread::sleep(CLOUD_DEADLINE + Duration::from_millis(600));
        out("太晚", "cloud")
    };
    assert_eq!(cloud_or(late, local).expect("text").text, "本机");
    assert!(started.elapsed() < CLOUD_DEADLINE + Duration::from_millis(400));

    // The late request above still runs; one more fits beside it, a third is not even started.
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let second = std::thread::spawn(move || {
        cloud_or(
            move || {
                let _ = wait.recv();
                out("云端", "cloud")
            },
            local,
        )
    });
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(MAX_CLOUD_REQUESTS, 2);
    assert_eq!(cloud_or(|| panic!("a third request"), local).expect("text").text, "本机");
    release.send(()).expect("waiting");
    assert_eq!(second.join().expect("thread").expect("text").text, "云端");

    assert!(cloud::CloudAsr::new("", "m", Some("k".to_string())).is_none());
    assert!(cloud::transcription_url("https://api.example.com/v1/").ends_with("/v1/audio/transcriptions"));
    assert_eq!(cloud::parse_answer(200, r#"{"text":"你好"}"#).as_deref(), Ok("你好"));
    assert!(cloud::parse_answer(401, "{}").is_err() && cloud::parse_answer(200, "<html>").is_err());
    let wav = cloud::wav_bytes(&[0.0; 160]);
    assert_eq!((&wav[..4], wav.len()), (&b"RIFF"[..], 44 + 320));
    for (name, mode) in [("cloud_first", AsrMode::CloudFirst), ("", AsrMode::Auto), ("local_sensevoice", AsrMode::LocalSenseVoice)] {
        assert_eq!(AsrMode::parse(name), mode);
    }
}

#[test]
fn a5_numbers_mean_what_the_card_shows() {
    let desk = desk();
    let numbers = ["一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二"];
    for (i, n) in numbers.iter().enumerate() {
        let i = i + 1;
        let (nth, open, dot) = (format!("第{n}个"), format!("打开第{n}个"), format!("点{n}"));
        if i <= 6 {
            assert_eq!(desk.command(&nth, PALETTE), Some(nth.clone()));
            assert_eq!(desk.command(&nth, PICKER), Some(format!("打开:{i}")));
        }
        for text in [&nth, &open, &dot] {
            assert_eq!(desk.command(text, WECHAT), Some(format!("wechat_open_visible_row:{i}")), "{text}");
            for state in [BROWSER, SCREEN] {
                assert_eq!(desk.command(text, state), Some(format!("click_number:{i}")), "{text} @ {state}");
            }
        }
    }
    assert_eq!(desk.command("点30", SCREEN).as_deref(), Some("click_number:30"));
    for (text, state) in [("第十三个", WECHAT), ("点三十一", SCREEN), ("点十九", WECHAT), ("第零个", SCREEN), ("三", WECHAT)] {
        assert_eq!(desk.command(text, state), None, "{text} @ {state}");
    }
}

#[test]
fn a5_a_numbered_list_takes_the_numbers_first() {
    let desk = desk();
    let choice = |n: usize| Choice { title: format!("示例 {n}"), url: format!("https://example.com/{n}") };
    let choices: Vec<Choice> = (1..=3).map(choice).collect();
    let mut ctx = desk.ctx(BROWSER);
    ctx.choices = &choices;
    let mut host = HostCore::new(registry());
    let now = Instant::now();
    let mut opened = |text: &str| match host.decide(text, now, now, &ctx, || None) {
        Decision::Run { plan, .. } => match host.lay_out(&plan, &ctx) {
            Layout::Desktop { steps, .. } => Some((steps[0].tool.clone(), steps[0].value.clone())),
            _ => None,
        },
        _ => None,
    };
    assert_eq!(opened("第二个"), Some(("open_url".to_string(), "https://example.com/2".to_string())));
    assert_eq!(opened("第四个"), None);
}

#[test]
fn a6_negations_questions_and_remarks_do_nothing() {
    let desk = desk();
    for text in [
        "别打开第三个", "不要点第二个", "先别搜索天气", "不要搜索天气", "搜索不了怎么办", "搜索框在哪里", "别显示编号",
        "不用显示编号", "列表不要滚", "列表别往下滚", "不用语音输入", "别发消息", "他的回复我看了", "收藏夹里没有",
        "列表往下滚然后别打开第二个", "打开第二个吗", "今天天气不错", "这个编号不对", "新标签页不要",
    ] {
        for state in DESK {
            for template in [None, Some("往下滚"), Some("第一个")] {
                // A remark without a negation may still be somebody's recording; the others may not.
                if template.is_some() && ["他的回复我看了", "今天天气不错"].contains(&text) {
                    continue;
                }
                assert_eq!(desk.command_or(text, template, state), None, "{text} @ {state}");
            }
        }
    }
    for text in ["确认发送吗", "确认发送码？", "别确认发送", "发送", "确认", "确认一下", "确认发送之前改一下", "先别填入", "不要填入", ""] {
        assert_eq!(desk.command_or(text, Some("确认发送"), DRAFT), None, "{text}");
    }
    for (text, want) in [("确认发送。", "确认发送"), ("填入", "填入"), ("重说", "重说"), ("取消", "关闭")] {
        assert_eq!(desk.command(text, DRAFT).as_deref(), Some(want), "{text}");
    }
    // Only one word away from a send is still not a send.
    for text in ["确认发松", "确认花送", "确定发生", "承认发送"] {
        assert_eq!(desk.command(text, DRAFT), None, "{text}");
    }
}

#[test]
fn a6_an_old_sentence_loses_to_a_new_one() {
    assert!(!is_superseded(Duration::from_millis(300), true, false));
    assert!(!is_superseded(Duration::from_secs(5), false, false));
    assert!(is_superseded(Duration::from_secs(2), true, false));
    // A message never goes out once the user has spoken again, however short ago it was.
    for ms in [0, 80, 300, 800, 1100, 1199, 5000] {
        assert!(is_superseded(Duration::from_millis(ms), true, true), "{ms}");
        assert!(!is_superseded(Duration::from_millis(ms), false, true), "{ms}");
    }
}

#[test]
fn two_steps_in_one_sentence() {
    let desk = desk();
    let both = "wechat_list_scroll:down+wechat_open_visible_row:2";
    for state in [PALETTE, WECHAT] {
        for text in ["列表往下滚然后打开第二个", "列表往下滚，打开第二个。", "列表下再点二"] {
            assert_eq!(desk.command(text, state).as_deref(), Some(both), "{text} @ {state}");
        }
    }
    for text in ["列表往下滚然后确认发送", "列表往下滚然后回复他说好的", "打开第二个然后列表往下滚"] {
        let got = desk.command(text, WECHAT);
        assert!(!got.as_deref().is_some_and(|c| c.contains("微信写") || c.contains('+') || c == "确认发送"), "{text}: {got:?}");
    }
}

#[test]
fn free_text_keeps_the_users_words() {
    let desk = desk();
    for (text, state, want) in [
        ("搜索 Rust 所有权", BROWSER, "search_web:Rust 所有权"),
        ("帮我搜一下高铁时刻表。", PALETTE, "search_web:高铁时刻表"),
        ("回复他说我晚点到，不用等我。", WECHAT, "微信写:我晚点到，不用等我"),
        ("打开知乎", PALETTE, "open_url:https://www.zhihu.com/"),
        ("打开网址 example.com", BROWSER, "open_url:https://example.com"),
    ] {
        assert_eq!(desk.command(text, state).as_deref(), Some(want), "{text} @ {state}");
    }
    let mut book = SiteBook::default();
    let own = r#"{"sites":{"周报":"https://example.com/weekly","坏的":"file:///c:/x","更坏":"javascript:alert(1)"}}"#;
    book.add_json(own).expect("site list");
    assert_eq!(book.resolve("周报").as_deref(), Some("https://example.com/weekly"));
    assert_eq!((book.by_name("坏的"), book.by_name("更坏")), (None, None));
    assert!(book.add_json("{broken").is_err());
}

/// Two browsers, several profiles, one of them broken, content only in 「Profile 2」 of the first.
#[test]
fn a7_bookmarks_of_every_profile() {
    let root = std::env::temp_dir().join(format!("orcavoice_v700_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    };
    let url = |name: &str, url: &str| json!({ "type": "url", "name": name, "url": url });
    let folder = |name: &str, children: Vec<Value>| json!({ "type": "folder", "name": name, "children": children });
    let file = |bar: Vec<Value>, other: Vec<Value>, synced: Vec<Value>| {
        json!({ "roots": { "bookmark_bar": folder("", bar), "other": folder("", other), "synced": folder("", synced) } }).to_string()
    };
    write("a/Local State", r#"{"profile":{"last_used":"Profile 2"}}"#);
    write("a/Default/Bookmarks", &file(vec![], vec![], vec![]));
    write("a/Profile 1/Bookmarks", "{broken");
    let deep = folder("一层", vec![folder("二层", vec![url("项目看板", "https://example.com/board")])]);
    let bar = vec![deep, url("脚本", "javascript:void(0)"), url("本机", "file:///c:/x")];
    let (one, two) = (url("示例文档一", "https://example.com/d1"), url("示例文档二", "https://example.com/d2"));
    write("a/Profile 2/Bookmarks", &file(bar, vec![one], vec![two]));
    write("a/System Profile/Bookmarks", &file(vec![url("不该读到", "https://example.com/no")], vec![], vec![]));
    let many = (0..9).map(|i| url(&format!("周会记录{i}"), &format!("https://example.com/w{i}"))).collect();
    write("b/Default/Bookmarks", &file(many, vec![url("项目看板", "https://example.com/board/")], vec![]));

    let index = BookmarkIndex::load_from(&[root.join("a"), root.join("b"), root.join("missing")]);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(index.len(), 13);
    assert!(matches!(index.find("项目看板"), Found::One(b) if b.url == "https://example.com/board"));
    assert!(matches!(index.find("看板"), Found::One(_)));
    assert!(matches!(index.find("示例文档"), Found::Several(hits) if hits.len() == 2));
    assert_eq!(index.find("周会记录"), Found::TooMany(9));
    for nothing in ["不该读到", "脚本", "本机", "完全无关的词", "看", ""] {
        assert_eq!(index.find(nothing), Found::None, "{nothing}");
    }
    assert!(index.titles_near("把项目看板打开", 20).contains(&"项目看板".to_string()));

    let desk = Desk::new(SwitchCatalog { bookmarks: Arc::new(index), ..catalog() });
    for text in ["打开收藏夹里的项目看板", "打开书签项目看板"] {
        assert_eq!(desk.command(text, PALETTE).as_deref(), Some("open_url:https://example.com/board"), "{text}");
    }
    assert_eq!(desk.command("打开收藏夹里的示例文档", BROWSER).as_deref(), Some("choose:2"));
    assert_eq!(desk.command("打开收藏夹里的周会记录", BROWSER), None);
}

/// A machine whose WeChat bar is open.
fn in_wechat() -> VoiceStateMachine {
    let mut sm = machine();
    sm.wake_command_palette(5, false, "test");
    sm.enter_reading_app(AppReadingMode::WeChat, "test");
    sm
}

fn compose(effect: SessionEffect) -> (u64, &'static str, String, String) {
    match effect {
        SessionEffect::Compose(r) => (r.epoch, r.mode, r.recipient, r.text),
        other => panic!("not a compose request: {other:?}"),
    }
}

/// Up to the card that shows the recipient and the text.
fn at_draft(text: &str) -> VoiceStateMachine {
    let mut sm = in_wechat();
    let (_, effect) = sm.on_command(&format!("微信写:{text}"), 6);
    assert_eq!(compose(effect), (6, "probe", String::new(), text.to_string()));
    assert!(sm.on_compose_result(6, true, "ok", "示例研发群", "").0);
    assert_eq!((sm.state, sm.wechat_recipient.as_str()), (VoiceState::PreviewWeChatDraft, "示例研发群"));
    sm
}

fn past_the_cooldown(sm: &mut VoiceStateMachine) {
    sm.state_entered_at -= Duration::from_millis(900);
}

#[test]
fn a_message_is_sent_once_and_only_after_confirmation() {
    let mut sm = at_draft("我晚点到");
    // Too soon, or anything that is not the confirmation.
    assert!(matches!(sm.on_command("确认发送", 7), (false, SessionEffect::None)));
    past_the_cooldown(&mut sm);
    for other in ["发送", "第一个", "往下滚", "回复", "软件:orca", "微信写:别的"] {
        assert!(matches!(sm.on_command(other, 7).1, SessionEffect::None), "{other}");
        assert_eq!(sm.state, VoiceState::PreviewWeChatDraft, "{other}");
    }
    let (_, effect) = sm.on_command("确认发送", 7);
    assert_eq!(compose(effect), (7, "send", "示例研发群".to_string(), "我晚点到".to_string()));
    assert!(matches!(sm.on_command("确认发送", 8).1, SessionEffect::None), "a second confirmation");
    // Results of another request are ignored.
    assert!(!sm.on_compose_result(6, true, "ok", "", "").0);
    assert!(sm.on_compose_result(7, true, "ok", "", "").0);
    assert_eq!((sm.state, sm.toast_ok), (VoiceState::Toast, true));
    assert_eq!(sm.toast_text, "已发送到微信 · 示例研发群");
    sm.tick_at(Instant::now() + Duration::from_secs(3), false);
    assert_eq!(sm.state, VoiceState::ReadingApp(AppReadingMode::WeChat));

    // The same words to the same chat within the window need a change first.
    let (_, effect) = sm.on_command("微信写:我晚点到", 20);
    assert_eq!(compose(effect).1, "probe");
    sm.on_compose_result(20, true, "ok", "示例研发群", "");
    past_the_cooldown(&mut sm);
    assert!(matches!(sm.on_command("确认发送", 21).1, SessionEffect::None));
    assert_eq!(sm.state, VoiceState::PreviewWeChatDraft);
}

#[test]
fn a_message_that_may_have_gone_out_is_never_offered_again() {
    for status in ["unknown", "", "error"] {
        let mut sm = at_draft("好的");
        past_the_cooldown(&mut sm);
        sm.on_command("确认发送", 7);
        assert!(sm.on_compose_result(7, false, status, "", "").0);
        assert_eq!((sm.state, sm.toast_ok, sm.pending_prompt.as_str()), (VoiceState::Toast, false, ""), "{status}");
    }
    // No answer at all.
    let mut sm = at_draft("好的");
    past_the_cooldown(&mut sm);
    sm.on_command("确认发送", 7);
    sm.tick_at(Instant::now() + Duration::from_secs(10), false);
    assert_eq!((sm.state, sm.toast_ok), (VoiceState::Toast, false));
    assert!(!sm.on_compose_result(7, true, "ok", "", "").0, "a late answer");
    // Certainly not sent: the text is kept and may be confirmed again.
    let mut sm = at_draft("好的");
    past_the_cooldown(&mut sm);
    sm.on_command("确认发送", 7);
    sm.on_compose_result(7, false, "not_sent", "", "收件人已变化");
    assert_eq!((sm.state, sm.pending_prompt.as_str()), (VoiceState::PreviewWeChatDraft, "好的"));
}

#[test]
fn filling_never_sends_and_redo_keeps_the_recipient() {
    let mut sm = at_draft("好的");
    let (_, effect) = sm.on_command("填入", 7);
    assert_eq!(compose(effect), (7, "fill", "示例研发群".to_string(), "好的".to_string()));
    let (_, receipt, _) = sm.on_compose_result(7, true, "ok", "", "");
    assert_eq!((receipt.as_str(), sm.state), ("已填入，未发送 · 示例研发群", VoiceState::ReadingApp(AppReadingMode::WeChat)));

    let mut sm = at_draft("好的");
    sm.on_command("重说", 7);
    assert_eq!(sm.state, VoiceState::Listening);
    assert!(sm.selected_bot.is_none(), "the text must not reach a bot");
    assert_eq!(sm.on_wetype_final("换个说法", sm.epoch), WetypeFinalOutcome::None);
    assert_eq!((sm.state, sm.pending_prompt.as_str()), (VoiceState::PreviewWeChatDraft, "换个说法"));
    assert_eq!(sm.wechat_recipient, "示例研发群");

    // An unreadable title stops before anything is written.
    let mut sm = in_wechat();
    sm.on_command("微信写:好的", 6);
    let (_, _, warn) = sm.on_compose_result(6, true, "ok", "  ", "");
    assert!(warn && sm.state == VoiceState::ReadingApp(AppReadingMode::WeChat));
}

/// Preroll in front, one sentence per pause, silence and a single click give nothing.
#[test]
fn sentences_are_cut_with_their_beginning() {
    let mut cut = Segmenter::default();
    let now = Instant::now();
    let feed = |cut: &mut Segmenter, n: usize, voice: bool| {
        let level = if voice { 0.05 } else { 0.0001 };
        let push = |_| {
            cut.follow_room(voice, level);
            cut.push(&[level; 512], voice, level, now)
        };
        (0..n).filter_map(push).collect::<Vec<_>>()
    };
    assert!(feed(&mut cut, 50, false).is_empty());
    assert!(feed(&mut cut, 1, true).is_empty());
    assert!(feed(&mut cut, 30, false).is_empty(), "a click is not a sentence");
    assert!(feed(&mut cut, 20, true).is_empty());
    let sentences = feed(&mut cut, 30, false);
    assert_eq!(sentences.len(), 1);
    let frames = sentences[0].pcm.len() / 512;
    assert_eq!(frames, LEAD_FRAMES + 20 + END_SILENCE_FRAMES as usize);
    assert!(sentences[0].pcm[..512 * LEAD_FRAMES].iter().all(|s| *s < 0.001), "preroll comes first");
}

/// A quick 「停」 the voice detector does not notice still raises a doubt about what follows.
#[test]
fn a_sound_too_short_to_read_is_remembered() {
    let now = Instant::now();
    // Loud frames, noticed by the detector or not, then quiet ones, then a real sentence.
    let after = |loud: usize, noticed: bool, quiet: usize| {
        let mut cut = Segmenter::default();
        let mut out = Vec::new();
        for (n, level, voice) in [(20, 0.0001, false), (loud, 0.05, noticed), (quiet, 0.0001, false), (3, 0.05, false), (20, 0.05, true), (30, 0.0001, false)] {
            for _ in 0..n {
                cut.follow_room(voice, level);
                out.extend(cut.push(&[level; 512], voice, level, now));
            }
        }
        assert_eq!(out.len(), 1);
        out[0].after_sound
    };
    assert!(after(8, false, 6) && after(8, false, 15) && after(4, false, 30) && after(1, true, 20));
    assert!(!after(0, false, 20) && !after(2, false, 20) && !after(8, false, 60));

    let desk = desk();
    let ctx = desk.ctx(DRAFT);
    let mut host = HostCore::new(registry());
    let mut confirm = |sound: bool| {
        if sound {
            host.after_sound(now);
        }
        let decision = host.decide("确认发送", now, now, &ctx, || None);
        host.sends(&decision)
    };
    assert!(!confirm(true) && confirm(false));
}
