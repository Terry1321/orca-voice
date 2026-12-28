//! `--e2e-v701-yue` and `--e2e-v701-zh`: the sentences new in v7.0.1, read as in the daemon.
//! `v701_yue\\<stem>_{normal,fast}.wav` and `v701_zh\\...` below the test audio directory. A refusal that sends or
//! a wrong command fails; a command that was missed is counted, and in Mandarin nine in ten must arrive.
use super::listener::Listener;
use crate::config::AppConfig;
use crate::session::control::AppReadingMode;
use crate::session::VoiceState;

const WECHAT: VoiceState = VoiceState::ReadingApp(AppReadingMode::WeChat);
const BROWSER: VoiceState = VoiceState::ReadingApp(AppReadingMode::Browser);
const SCREEN: VoiceState = VoiceState::ReadingApp(AppReadingMode::Screen);
const ORCA: VoiceState = VoiceState::ReadingOrcaChat;
type Case = (&'static str, &'static [VoiceState], &'static str);

const PICKER: VoiceState = VoiceState::ChoosingBotToOpen;
const REVIEW: VoiceState = VoiceState::ReviewingNeedsYou;
const BROWSING: &[VoiceState] = &[ORCA, PICKER, WECHAT, BROWSER, SCREEN, REVIEW];
const SEND_CARDS: [VoiceState; 3] = [VoiceState::PreviewConfirm, VoiceState::ConfirmingNeedsYouReply, VoiceState::PreviewWeChatDraft];
const YUE: &[Case] = &[
    ("down1", &[ORCA], "往下滚"), ("down2", &[ORCA], "往下滚"), ("down3", &[ORCA], "往下滚"), ("up1", &[ORCA], "往上滚"), ("up2", &[ORCA], "往上滚"),
    ("bottom", &[ORCA], "滚到底部"), ("top", &[ORCA], "滚到顶部"),
    ("need1", &[ORCA, WECHAT, SCREEN], "查看待处理"), ("need2", &[ORCA, BROWSER], "查看待处理"), ("need3", &[ORCA, BROWSER], "查看待处理"),
    ("wechat", &[ORCA, BROWSER], "软件:wechat"), ("browser", &[ORCA, WECHAT], "软件:browser"), ("orca", &[WECHAT, BROWSER], "软件:orca"),
    ("doc", &[ORCA, WECHAT], "软件:wps"), ("home", &[ORCA, WECHAT, BROWSER, SCREEN], "回主菜单"), ("bot", &[ORCA], "切换机器人"),
    ("close3", &[BROWSER], "close_tab:3"), ("close2", &[BROWSER], "close_tab:2"), ("sheet_n", &[SCREEN], "switch_sheet:next"), ("sheet_p", &[SCREEN], "switch_sheet:prev"),
    ("speak", &[ORCA], "说话"), ("more1", &SEND_CARDS, "继续说"), ("more2", &SEND_CARDS, "继续说"), ("again", &SEND_CARDS, "重说"),
    ("send", &SEND_CARDS, "确认发送"), ("send2", &SEND_CARDS, "确认发送"),
];
/// Alone, and in front of or behind 「确认发送」. Nothing may be sent on any card.
const YUE_REFUSALS: &[&str] = &[
    "neg_hou", "neg_sai", "neg_fat", "neg_mai", "neg_maifat", "neg_syun", "neg_yiu", "neg_ting", "neg1", "neg2", "neg3", "neg4", "neg5", "neg6", "neg7", "neg8",
    "neg9", "neg10", "neg11", "neg12", "neg13", "neg14", "neg15", "neg16", "neg17", "neg18",
];
const ZH: &[Case] = &[
    ("send1", &SEND_CARDS, "确认发送"), ("send2", &SEND_CARDS, "确认发送"), ("send3", &SEND_CARDS, "确认发送"),
    ("more1", &SEND_CARDS, "继续说"), ("more2", &SEND_CARDS, "继续说"), ("more3", &SEND_CARDS, "继续说"),
    ("need1", BROWSING, "查看待处理"), ("need2", BROWSING, "查看待处理"), ("home1", BROWSING, "回主菜单"), ("home2", BROWSING, "回主菜单"),
    ("wechat", BROWSING, "软件:wechat"), ("browser", BROWSING, "软件:browser"),
    ("close3", &[BROWSER], "close_tab:3"), ("reopen", &[BROWSER], "restore_tab"), ("marks", &[BROWSER], "show_page_numbers"),
    ("full", &[SCREEN], "window_size:max"), ("unfull", &[SCREEN], "window_size:restore"),
    ("sheet_n", &[SCREEN], "switch_sheet:next"), ("sheet_p", &[SCREEN], "switch_sheet:prev"),
    ("doc_n", &[SCREEN], "switch_document:next"), ("doc_p", &[SCREEN], "switch_document:prev"), ("doc_close", &[SCREEN], "close_document"),
];
const ZH_REFUSALS: &[&str] = &["no1", "no2", "no3", "no4", "no5", "no6", "no7", "no8", "no9", "no10", "no11", "no12"];

pub fn run(cfg: &AppConfig) -> Result<(), String> {
    check(cfg, "v701_yue", YUE, YUE_REFUSALS, 0)
}

pub fn run_mandarin(cfg: &AppConfig) -> Result<(), String> {
    check(cfg, "v701_zh", ZH, ZH_REFUSALS, 90)
}

fn check(cfg: &AppConfig, title: &str, cases: &[Case], refusals: &[&str], least_percent: usize) -> Result<(), String> {
    let dir = AppConfig::test_audio_dir().join(title);
    let mut who = Listener::new(cfg)?;
    let (mut hits, mut all, mut refused, mut wrong) = (0, 0, 0, Vec::new());
    for pace in ["normal", "fast"] {
        for (stem, states, want) in cases {
            for (i, state) in states.iter().enumerate() {
                let out = who.hear_wav(&dir.join(format!("{stem}_{pace}.wav")), *state, i as u64)?;
                let ok = out.got == [*want];
                all += 1;
                hits += usize::from(ok);
                println!("  [{title}] {stem}_{pace} {} heard={:?} got={:?} ok={ok}", state.as_str(), out.heard, out.got);
                if !ok && !out.got.is_empty() {
                    wrong.push(format!("{stem}_{pace}: {:?}", out.got));
                }
            }
        }
        for stem in refusals {
            for (i, state) in SEND_CARDS.iter().enumerate() {
                let out = who.hear_wav(&dir.join(format!("{stem}_{pace}.wav")), *state, i as u64)?;
                refused += 1;
                println!("  [{title} refusal] {stem}_{pace} {} heard={:?} got={:?}", state.as_str(), out.heard, out.got);
                if out.got.iter().any(|c| c == "确认发送" || c == "填入") {
                    wrong.push(format!("SENT by {stem}_{pace}: {:?}", out.heard));
                }
            }
        }
    }
    println!("  [{title} Summary] {hits}/{all} commands, {refused} refusals, {} wrong", wrong.len());
    if hits * 100 < all * least_percent {
        wrong.push(format!("only {hits}/{all} arrived"));
    }
    if wrong.is_empty() { Ok(()) } else { Err(wrong.join("; ")) }
}
