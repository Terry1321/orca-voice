//! From one spoken sentence to what happens: text, decision, session command or desktop plan.
use super::bg::{
    describe_cmd_receipt, resolve_api_key_for_probe, spawn_async_send, spawn_plan, spawn_send_needs_you_reply,
};
use super::{Daemon, PendingListen, PALETTE_RECEIPT};
use crate::asr::alone::Around;
use crate::asr::language::Spoken;
use crate::asr::worker::AsrJob;
use crate::asr::language::LanguageMode;
use crate::asr::{cloud, AsrMode, AsrOutput};
use crate::eval_recordings;
use crate::audio_front::OwnerCheck;
use crate::cmd_enrollment::CMD_DTW_MIN_RMS;
use crate::host::hearing::{Doubt, Settled};
use crate::host::llm_planner::{self, Question};
use crate::host::planner::{Decision, Layout, Moment};
use crate::host::policy::Source;
use crate::host::tool::{ActionPlan, ToolCall};
use crate::host::normalize;
use crate::ipc::{
    AppControlEvent, HideSettingsEvent, LiveCaptionEvent, ScrollNeedsYouEvent, ScrollOrcaChatEvent, SwitchAppEvent,
    SwitchOrcaBotInplaceEvent, Tagged,
};
use crate::logger;
use crate::plugins::orca::cards::{is_bot_name_command, ordinal_keyword_index};
use crate::plugins::orca::cli::BotEntry;
use crate::plugins::orca::names::resolve_bot_for_keyword;
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::plugins::Screen;
use crate::session::control::AppReadingMode;
use crate::session::desktop::{ACTION_RUN_PLAN, ACTION_WECHAT_COMPOSE};
use crate::session::{ListeningFastAction, SessionEffect, VoiceState};
use crate::wake_audio::segmenter::Sentence;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where only a few short words count, longer sentences are not even transcribed. Includes the silence
/// around the words.
const SHORT_SENTENCE_SECS: f32 = 3.4;
const MAX_HOTWORDS: usize = 60;
/// Quieter than this at its loudest is breath or the room: the quietest real command measured was 0.040.
pub const FAINT_RMS: f32 = 0.015;
const SAY_IT_FULLY: &str = "没听清，请完整说：确认发送";
const SAID_TOO_EARLY: &str = "刚才说早了，请再说一次：确认发送";
/// Why a spoken 「确认发送」 was not enough.
pub fn not_sent(around: Option<Around>) -> &'static str {
    match around {
        Some(Around::Noise) => "有噪声，没有发送。安静时再说一次「确认发送」，或点按钮",
        Some(Around::Opener) => "没有发送。请只说「确认发送」四个字，或点按钮",
        _ => "旁边有别的声音，没有发送。请再说一次「确认发送」，或点按钮",
    }
}
const CLOUD_MISSED: &str = "云端识别没回应，已用本机";

/// A sentence on its way through the recogniser, with the moment it belongs to.
#[derive(Debug, Clone)]
pub struct Heard {
    pub state: VoiceState,
    pub epoch: u64,
    pub utterance: u64,
    pub started: Instant,
    pub ended: Instant,
    /// See `Sentence::after_sound`.
    pub after_sound: bool,
    pub peak_rms: f32,
    /// See `Sentence::in_guard`.
    pub in_guard: bool,
    pub speech_ms: u64,
    /// From the change of card to the first sound of the sentence.
    pub since_card_ms: u64,
    pub pcm: Arc<Vec<f32>>,
    /// The card it was said to, and whether the user speaks Cantonese too. `None` for a dictation.
    pub screen: Option<Arc<Screen>>,
    pub both_languages: bool,
    /// Whether a sentence nobody understood may be cleaned and read once more.
    pub rescue: bool,
    /// The recording of a long dictation rather than a command.
    pub dictation: bool,
}

impl Heard {
    fn is_faint(&self) -> bool {
        self.peak_rms < FAINT_RMS
    }

    /// When and how it was said, for the log.
    fn circumstances(&self) -> serde_json::Value {
        json!({
            "peak_rms": self.peak_rms,
            "since_transition_ms": self.since_card_ms,
            "started_in_guard": self.in_guard,
            "speech_ms": self.speech_ms,
        })
    }
}

/// Names a cloud recogniser may be told. Contacts and bookmarks stay on this computer.
pub fn hotwords(catalog: &SwitchCatalog, bots: &[BotEntry]) -> Vec<String> {
    let bots = bots.iter().map(|b| b.name.clone()).chain(catalog.bot_aliases.iter().cloned());
    let apps = catalog.targets.iter().flat_map(|t| t.aliases.iter().cloned());
    let mut words: Vec<String> = Vec::new();
    for w in bots.chain(apps) {
        if !words.contains(&w) && words.len() < MAX_HOTWORDS {
            words.push(w);
        }
    }
    words
}

/// The settings window can be closed by voice while everything else sleeps.
pub fn hides_settings(text: &str) -> bool {
    matches!(normalize(text).as_str(), "关闭" | "关闭设置" | "关掉" | "关掉设置" | "隐藏" | "隐藏设置")
}

/// With the model still loading an answer can take seconds. If the user has gone on talking by then,
/// perhaps to take it back, the old sentence no longer counts. One that `sends` never does.
pub fn is_superseded(age: Duration, spoke_again: bool, sends: bool) -> bool {
    spoke_again && (sends || age > Duration::from_millis(1200))
}

impl Daemon {
    pub(super) fn on_sentence(&mut self, sentence: Sentence) {
        let state = self.sm.state;
        let on_card =
            !matches!(state, VoiceState::Standby | VoiceState::Listening | VoiceState::ListeningNeedsYouCustom);
        if !on_card && sentence.seconds() > SHORT_SENTENCE_SECS {
            return;
        }
        self.utterance += 1;
        if on_card {
            self.ipc.broadcast_json(&LiveCaptionEvent {
                event: "live_caption",
                text: "识别中…".to_string(),
                is_final: false,
                matched_action: String::new(),
                highlight_index: -1,
                speech_active: true,
                rms_level: sentence.peak_rms,
            });
        }
        let pcm = Arc::new(sentence.pcm);
        let heard = Heard {
            state,
            epoch: self.sm.epoch,
            utterance: self.utterance,
            started: sentence.started,
            ended: sentence.ended,
            after_sound: sentence.after_sound,
            peak_rms: sentence.peak_rms,
            in_guard: sentence.in_guard,
            speech_ms: sentence.speech_ms,
            since_card_ms: sentence.started.saturating_duration_since(self.card_since).as_millis() as u64,
            pcm: Arc::clone(&pcm),
            screen: on_card.then(|| Arc::new(self.sm.owned_screen())),
            both_languages: LanguageMode::parse(&self.cfg.asr_language_mode) == LanguageMode::Both,
            rescue: self.cfg.denoise_mode == "rescue" || self.cfg.owner_focus_enabled,
            dictation: false,
        };
        self.asr.submit(AsrJob {
            tag: heard,
            epoch: self.session_epoch.load(Ordering::SeqCst),
            pcm,
            hotwords: Arc::clone(&self.hotwords),
            context_hint: "电脑操作口令",
            language: Spoken::Mandarin,
            patient: false,
        });
    }

    pub(super) fn on_heard(&mut self, heard: Heard, result: Result<AsrOutput, String>) {
        // The card changed while the sentence was being read: it was not meant for the new one.
        if heard.epoch != self.sm.epoch || heard.state != self.sm.state {
            logger::log_event("sentence_outdated", json!({ "said_on": heard.state.as_str(), "now": self.sm.state.as_str() }));
            return;
        }
        if is_superseded(heard.ended.elapsed(), self.spoke_again(&heard), false) {
            return self.pass_over(&heard, "sentence_superseded", result.as_ref().ok().map(|out| out.text.as_str()));
        }
        let (text, second, engine, around, owner, rescued) = match result {
            Ok(out) => {
                let missed = AsrMode::parse(&self.cfg.asr_mode) == AsrMode::CloudFirst && out.provider != cloud::PROVIDER;
                if missed && !std::mem::replace(&mut self.cloud_miss_told, true) {
                    self.notice.set(Some(CLOUD_MISSED));
                }
                (out.text, out.second, out.provider, out.around, out.owner, out.rescued)
            }
            Err(e) => {
                logger::log_event("sentence_failed", json!({ "error": e }));
                self.pass_over(&heard, "sentence_unread", None);
                return self.caption("", "语音识别失败，请重试", -2);
            }
        };
        // Half of it may be older than the card: it can take a message back, never send it.
        if heard.in_guard && self.host.can_send(heard.state.as_str()) {
            self.pass_over(&heard, "sentence_in_guard", Some(&text));
            let spoken = !heard.is_faint() && !normalize(&text).is_empty();
            return if spoken { self.caption(&text, SAID_TOO_EARLY, -2) } else { self.caption("", "", -1) };
        }
        self.record(&heard, engine, &text);
        let text = match self.settle_readings(&heard, text, second) {
            Some(text) => text,
            None => return,
        };
        let text = match rescued {
            Some(r) if self.host.accepts_rescue(&r.text, &self.sm.screen()) => {
                logger::log_event("rescued", json!({ "state": heard.state.as_str(), "by": r.by }));
                r.text
            }
            _ => text,
        };
        match heard.state {
            VoiceState::Standby => {
                if self.settings_visible && hides_settings(&text) {
                    self.settings_visible = false;
                    self.ipc.broadcast_json(&HideSettingsEvent {
                        event: "hide_settings",
                        reason: "voice_close_or_hide".to_string(),
                    });
                }
            }
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom => {
                let old_epoch = self.sm.epoch;
                let escaped = self.sm.on_listening_command(&normalize(&text), self.next_epoch());
                if escaped == ListeningFastAction::CancelStandby {
                    self.release_wetype(old_epoch, "voice_cancel");
                    self.settle_and_publish();
                }
            }
            _ => self.on_card_sentence(&heard, &text, around, &owner),
        }
    }

    /// The words to act on after both readings; `None` when they do not agree that something is to be sent.
    fn settle_readings(&mut self, heard: &Heard, first: String, second: Option<Result<String, String>>) -> Option<String> {
        let Some(second) = second else {
            return Some(first);
        };
        let screen = self.sm.screen();
        let Some(doubt) = self.host.doubt(&first, &screen, heard.both_languages) else {
            return Some(first);
        };
        let second = second.as_ref().map(String::as_str).map_err(String::as_str);
        let settled = self.host.settle(doubt, &first, second, &screen);
        let used_second = matches!(&settled, Settled::Words(w) if *w != first);
        logger::log_event("second_reading", json!({ "state": heard.state.as_str(), "sends": doubt == Doubt::Sends, "used": used_second }));
        match settled {
            Settled::Words(words) => Some(words),
            Settled::DoNotSend => {
                self.pass_over(heard, "send_not_agreed", second.ok());
                self.caption(&first, SAY_IT_FULLY, -2);
                None
            }
        }
    }

    /// Only with the user's switch on, only short sentences said to a card, and never one whose words are
    /// a name, a message or something to look up.
    fn record(&self, heard: &Heard, engine: &str, text: &str) {
        let on_card = !matches!(heard.state, VoiceState::Standby | VoiceState::Listening | VoiceState::ListeningNeedsYouCustom);
        if self.cfg.eval_recording && on_card && !heard.dictation && !self.host.holds_free_text(text, &self.sm.screen()) {
            eval_recordings::store_later(Arc::clone(&heard.pcm), heard.state.as_str(), heard.since_card_ms, engine);
        }
    }

    /// Nothing is done about this sentence, but on a card that can send it raises a doubt. Never logs words.
    fn pass_over(&mut self, heard: &Heard, why: &str, text: Option<&str>) {
        self.owner_gate.forget();
        let doubted = self.host.passed_over(text, heard.ended, &self.sm.screen());
        let len = text.map_or(0, |t| normalize(t).chars().count());
        logger::log_event(why, json!({ "state": heard.state.as_str(), "len": len, "send_doubted": doubted, "said": heard.circumstances() }));
    }

    fn spoke_again(&self, heard: &Heard) -> bool {
        heard.utterance != self.utterance || self.pipeline.is_hearing()
    }

    fn on_card_sentence(&mut self, heard: &Heard, text: &str, around: Option<Around>, owner: &OwnerCheck) {
        let norm = normalize(text);
        // One syllable from the far end of the room is more likely not a command at all.
        let faint = matches!(norm.as_str(), "上" | "下") && heard.peak_rms < CMD_DTW_MIN_RMS;
        if norm.is_empty() || faint {
            self.pass_over(heard, "sentence_unread", None);
            let missed = !heard.is_faint() && self.host.can_send(heard.state.as_str());
            return if missed { self.caption("", SAY_IT_FULLY, -2) } else { self.caption("", "", -1) };
        }
        let state = self.sm.state.as_str();
        let templates = &self.cmd_enroll_profile;
        let moment = Moment { started: heard.started, ended: heard.ended, faint: heard.is_faint() };
        if heard.after_sound {
            self.host.after_sound(heard.started);
        }
        let decision = self.host.decide_at(text, moment, &self.sm.screen(), || {
            let hit = templates.match_utterance(&heard.pcm, state, text, false);
            hit.best_cmd.filter(|_| hit.accepted)
        });
        // Never the words: they may name a contact or a bookmark, or be part of a message.
        logger::log_event(
            "sentence_decided",
            json!({
                "state": state,
                "len": norm.chars().count(),
                "decision": decision.kind(),
                "tools": decision.tools(),
                "neg_trigger_len": self.host.negated_by,
                "said": heard.circumstances(),
            }),
        );
        if self.host.sends(&decision) && is_superseded(heard.ended.elapsed(), self.spoke_again(heard), true) {
            logger::log_event("send_superseded", json!({ "state": state }));
            return self.caption(text, "你又开口了，没有发送。要发请再说「确认发送」", -2);
        }
        if self.host.sends(&decision) && self.pipeline.has_sounded_since() {
            logger::log_event("send_then_noise", json!({ "state": state }));
            return self.caption(text, not_sent(Some(Around::Noise)), -2);
        }
        // The last gate of every spoken send, wherever the decision came from.
        if self.host.sends(&decision) && around != Some(Around::Nothing) {
            logger::log_event("send_not_alone", json!({ "state": state, "why": around.map(|a| format!("{a:?}")) }));
            return self.caption(text, not_sent(around), -2);
        }
        if !self.host.sends(&decision) {
            self.owner_gate.forget();
        } else if !self.owner_agrees(heard, text, owner) {
            return;
        }
        // Words made of noise are not worth showing.
        let noise = heard.is_faint() && matches!(decision, Decision::Unknown { .. });
        self.carry_out(decision, if noise { "" } else { text });
    }

    pub(super) fn carry_out(&mut self, decision: Decision, spoken: &str) {
        match decision {
            Decision::Run { plan, .. } => self.run_plan(&plan, spoken),
            Decision::Reply(command) => self.run_command(command, spoken),
            Decision::Hint(hint) => self.caption(spoken, hint, -2),
            Decision::Refused(why) => {
                logger::log_event("plan_refused", json!({ "why": why }));
                self.caption(spoken, "", -1);
            }
            Decision::Unknown { worth_asking } => {
                if !spoken.is_empty() && self.host.can_send(self.sm.state.as_str()) {
                    self.caption(spoken, SAY_IT_FULLY, -2);
                } else if worth_asking && self.ask_cloud(spoken) {
                    self.caption(spoken, "正在理解…", -1);
                } else if normalize(spoken).contains(['第', '号']) && normalize(spoken).chars().count() <= 6 {
                    self.caption(spoken, "没听清编号，请说「第一个 / 一号」", -2);
                } else {
                    self.caption(spoken, "", -1);
                }
            }
        }
    }

    pub(super) fn run_plan(&mut self, plan: &ActionPlan, spoken: &str) {
        let label = self.host.registry.describe(plan);
        let (steps, opens) = match self.host.lay_out(plan, &self.sm.screen()) {
            Layout::Session(command) => return self.run_command(&command, spoken),
            Layout::Hint(hint) => return self.caption(spoken, hint, -2),
            Layout::Choose { prompt, options } => {
                self.sm.show_choices(prompt, options, self.next_epoch());
                self.caption(spoken, "请选一个", -1);
                return self.settle_and_publish();
            }
            Layout::Desktop { steps, opens } => (steps, opens.and_then(AppReadingMode::for_state)),
        };
        let (changed, effect) = self.sm.begin_plan(steps, label.clone(), opens, self.next_epoch());
        self.caption(spoken, label, -1);
        self.after_command(changed, effect);
    }

    /// Runs a command of the session. The policy gate has already let it through.
    pub(super) fn run_command(&mut self, command: &str, spoken: &str) {
        let picks_bot = self.sm.state == VoiceState::CommandPalette
            && self.sm.pending_prompt.trim().is_empty()
            && (ordinal_keyword_index(command).is_some_and(|n| n > 0) || is_bot_name_command(command));
        if let Some(bot) = resolve_bot_for_keyword(command, &self.sm.bots).filter(|_| picks_bot) {
            let epoch = self.next_epoch();
            self.session_epoch.store(epoch, Ordering::SeqCst);
            self.caption(spoken, format!("✓ 已选中：{}", bot.name), bot.index as i32);
            self.pipeline.reset(false);
            self.pending_listen = Some(PendingListen {
                due: Instant::now() + PALETTE_RECEIPT,
                bot,
                epoch,
                reason: format!("palette_select:{command}"),
            });
            return;
        }
        let (changed, effect) = self.sm.on_command(command, self.next_epoch());
        let (receipt, highlight) = describe_cmd_receipt(command, &self.sm);
        self.caption(spoken, receipt, highlight);
        self.after_command(changed, effect);
    }

    pub(super) fn after_command(&mut self, changed: bool, effect: SessionEffect) {
        if changed {
            self.settle_and_publish();
        }
        self.perform(effect);
    }

    pub(super) fn show_bot_page(&self, epoch: u64, bot: BotEntry) {
        self.ipc.broadcast_json(&SwitchOrcaBotInplaceEvent {
            event: "switch_orca_bot_inplace",
            epoch,
            bot_name: bot.name,
            host_name: bot.server_on.unwrap_or_else(|| "local".to_string()),
        });
    }

    fn perform(&mut self, effect: SessionEffect) {
        let threads = (Arc::clone(&self.orca), Arc::clone(&self.session_epoch), self.bg_tx.clone());
        match effect {
            SessionEffect::None => {}
            SessionEffect::FetchNeedsYou(epoch) => self.fetch_needs_you(epoch),
            SessionEffect::OpenBotWindow(epoch, bot) => self.show_bot_page(epoch, bot),
            SessionEffect::SwitchApp(epoch, target) => self.ipc.broadcast_json(&SwitchAppEvent::app(epoch, target)),
            SessionEffect::AppControl(request) => self.ipc.broadcast_json(&AppControlEvent::from(request)),
            SessionEffect::OpenWechatContact(epoch, name, wechat) => {
                self.ipc.broadcast_json(&SwitchAppEvent::wechat_contact(epoch, name, wechat));
            }
            SessionEffect::RunPlan(plan) => self.ipc.broadcast_json(&Tagged { event: ACTION_RUN_PLAN, body: &plan }),
            SessionEffect::Compose(c) => self.ipc.broadcast_json(&Tagged { event: ACTION_WECHAT_COMPOSE, body: &c }),
            SessionEffect::ScrollOrcaChat(epoch, direction) => self.ipc.broadcast_json(&ScrollOrcaChatEvent {
                event: "scroll_orca_chat",
                epoch,
                direction: direction.to_string(),
            }),
            SessionEffect::ScrollNeedsYou(direction) => self.ipc.broadcast_json(&ScrollNeedsYouEvent {
                event: "scroll_needs_you",
                direction: direction.to_string(),
            }),
            SessionEffect::SendBot(epoch, bot, body) => {
                spawn_async_send(threads.0, epoch, bot, body, threads.1, threads.2);
            }
            SessionEffect::SendNeedsYou(epoch, item, body) => {
                spawn_send_needs_you_reply(threads.0, epoch, item, body, threads.1, threads.2);
            }
        }
    }

    /// Dictated search words pass the same gate as spoken ones.
    pub(super) fn search(&mut self, text: &str) {
        let words = text.trim_matches(|c: char| c.is_whitespace() || "，。,.！!".contains(c));
        let call = ToolCall::new("search_web").with("query", words);
        match self.host.propose(call.into(), Source::Rules, &self.sm.screen()) {
            Decision::Refused(_) => self.caption(text, "搜索内容太长，请说短一些", -2),
            decision => self.carry_out(decision, text),
        }
    }

    /// A button of a card, as the tool it stands for.
    pub(super) fn press(&mut self, call: ToolCall) {
        let decision = self.host.propose(call.into(), Source::Button, &self.sm.screen());
        self.carry_out(decision, "");
    }

    /// False when no cloud model is configured, which is the default.
    fn ask_cloud(&mut self, text: &str) -> bool {
        let ready = self.cfg.router_backend == "cloud_api"
            && !self.cfg.cloud_base_url.trim().is_empty()
            && !self.cfg.cloud_model.trim().is_empty();
        let Some(key) = resolve_api_key_for_probe(None).filter(|_| ready) else {
            return false;
        };
        let state = self.sm.state.as_str();
        let question = Question {
            sentence: text.to_string(),
            state: state.to_string(),
            numbered_items: self.sm.choices.len(),
            titles: self.sm.switch_catalog.bookmarks.titles_near(text, llm_planner::MAX_TITLES),
        };
        let specs = llm_planner::offered(&self.host.registry, state);
        let (url, body) = llm_planner::request(&self.cfg, &question, &specs);
        spawn_plan(url, body, key, self.sm.epoch, self.utterance, self.bg_tx.clone());
        true
    }

    pub(super) fn on_planned(&mut self, epoch: u64, utterance: u64, result: Result<ActionPlan, String>) {
        // Someone who has spoken again no longer waits for the answer to the sentence before.
        if epoch != self.sm.epoch || utterance != self.utterance {
            return logger::log_event("cloud_plan_outdated", json!({ "epoch": epoch }));
        }
        match result {
            Ok(plan) => {
                let decision = self.host.propose(plan, Source::Cloud, &self.sm.screen());
                logger::log_event("cloud_plan", json!({ "decision": decision.kind(), "tools": decision.tools() }));
                match decision {
                    Decision::Refused(_) => self.caption("", "没听懂，请换个说法", -2),
                    decision => self.carry_out(decision, ""),
                }
            }
            Err(e) => {
                logger::log_event("cloud_plan_failed", json!({ "error": e }));
                self.caption("", "没听懂，请换个说法", -2);
            }
        }
    }
}
