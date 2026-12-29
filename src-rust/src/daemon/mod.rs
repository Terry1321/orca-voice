//! The running process: microphone → wake or sentence → text → plan → session → events for the UI.
pub mod bg;
mod enroll;
pub mod owner;
mod ui_cmd;
pub mod voice;

use crate::asr::language::Spoken;
use crate::asr::worker::{AsrJob, AsrWorker};
use crate::asr::{shared_local, AsrProvider, AsrRouter};
use crate::audio_front::VoiceFront;
use crate::cmd_enrollment::{CmdEnrollSession, CommandEnrollmentProfile, CMD_ENROLL_SPECS};
use crate::config::AppConfig;
use crate::dpapi;
use crate::enrollment::EnrollmentProfile;
use crate::host::hearing::OnCard;
use crate::host::planner::HostCore;
use crate::ipc::{
    AudioLevelEvent, DictationChannelEvent, EnrollStatusEvent, IpcBroadcaster, LiveCaptionEvent, ReleaseWetypeEvent,
    UiCommand, CORE_VERSION, PROTOCOL_VERSION,
};
use crate::llama::LlamaServerManager;
use crate::logger;
use crate::owner_voice::{self, OwnerGate};
use crate::plugins::orca::cli::{BotEntry, OrcaCli};
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::session::handed_over::HandedOver;
use crate::session::{VoiceState, VoiceStateMachine, WetypeFinalOutcome};
use crate::sherpa_ffi::SherpaLib;
use crate::wake_audio::capture::{AudioChunkStats, MicCapture, FRAME_SAMPLES};
use crate::wake_audio::{AudioAction, AudioPipeline, Guard, ListenMode};
use bg::{
    make_settings_snapshot, spawn_async_route, spawn_fetch_needs_you, spawn_index_bookmarks, spawn_refresh_bots, BgEvent,
};
use enroll::{make_cmd_enroll_status, process_cmd_enrollment_frame, process_enrollment_frame, EnrollmentSession};
use serde_json::json;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use voice::Heard;

/// The palette shows its green receipt this long before it turns into the dictation card.
const PALETTE_RECEIPT: Duration = Duration::from_millis(160);
/// Shorter recordings hold nothing worth transcribing.
const MIN_DICTATION_SAMPLES: usize = 1600;

/// How many commands can be recorded as templates.
const COMMANDS: usize = CMD_ENROLL_SPECS.len();

struct PendingListen {
    due: Instant,
    bot: BotEntry,
    epoch: u64,
    reason: String,
}

pub struct Daemon {
    cfg: AppConfig,
    sm: VoiceStateMachine,
    pipeline: AudioPipeline,
    host: HostCore,
    asr: AsrWorker<Heard>,
    local_asr: Arc<Mutex<crate::asr::local::LocalAsr>>,
    /// Noise removal and voice prints: optional, and loaded only while cards are used.
    front: VoiceFront,
    owner_takes: Arc<Vec<Vec<f32>>>,
    owner_gate: OwnerGate,
    owner_sess: owner::OwnerSession,
    ab_running: owner::Running,
    hotwords: Arc<Vec<String>>,
    enroll_profile: Option<EnrollmentProfile>,
    enroll_sess: EnrollmentSession,
    cmd_enroll_profile: CommandEnrollmentProfile,
    cmd_enroll_sess: CmdEnrollSession,
    pending_samples: Vec<f32>,
    pending_listen: Option<PendingListen>,
    settings_visible: bool,
    should_exit: bool,
    vad_speech: bool,
    /// Counts sentences, so an answer about an older one can be recognised.
    utterance: u64,
    last_level_push: Instant,
    /// When the card last changed.
    card_since: Instant,
    /// The user has been told since the last wake that the cloud recogniser did not answer.
    cloud_miss_told: bool,
    /// Goes out once, behind the next receipt.
    notice: Cell<Option<&'static str>>,
    audio_rx: mpsc::Receiver<(Vec<f32>, usize, usize)>,
    llama: Arc<LlamaServerManager>,
    orca: Arc<OrcaCli>,
    /// Never behind `sm.epoch`. Background threads compare against it.
    session_epoch: Arc<AtomicU64>,
    bg_tx: mpsc::Sender<BgEvent>,
    ipc: IpcBroadcaster,
}

/// What the microphone is for on each card.
pub fn listen_mode(sm: &VoiceStateMachine, settings_visible: bool) -> ListenMode {
    match sm.state {
        VoiceState::Standby => ListenMode::Standby { sentences: settings_visible },
        VoiceState::Listening | VoiceState::ListeningNeedsYouCustom => {
            ListenMode::Dictation { record: sm.should_record_fallback() }
        }
        VoiceState::Enrolling
        | VoiceState::Processing
        | VoiceState::LoadingNeedsYou
        | VoiceState::OpeningBot
        | VoiceState::SwitchingApp
        | VoiceState::Sending => ListenMode::Off,
        _ => ListenMode::Sentences,
    }
}

/// Where a word sends something, a sentence begun too early is not obeyed at all.
pub fn entry_guard(state: VoiceState) -> Guard {
    match state {
        VoiceState::PreviewConfirm | VoiceState::ConfirmingNeedsYouReply | VoiceState::PreviewWeChatDraft => {
            Guard::MarkSentence
        }
        _ => Guard::KeepWord,
    }
}

/// How long a new card obeys nothing: longer where a word sends something.
pub fn entry_guard_ms(state: VoiceState) -> u64 {
    match state {
        VoiceState::PreviewConfirm | VoiceState::ConfirmingNeedsYouReply | VoiceState::PreviewWeChatDraft => 800,
        VoiceState::Listening | VoiceState::ListeningNeedsYouCustom => 500,
        _ => 250,
    }
}

pub fn run(mut cfg: AppConfig, dry_run: bool) -> Result<(), String> {
    cfg.dry_run = dry_run;
    logger::init();
    let enroll_profile = EnrollmentProfile::load_for_wake_word(&AppConfig::enrollment_dir(), &cfg.wake_word);
    logger::log_event(
        "core_boot",
        json!({
            "version": CORE_VERSION,
            "protocol_version": PROTOCOL_VERSION,
            "wake_word": cfg.wake_word,
            "ipc_port": cfg.ipc_port,
            "llama_port": cfg.llama_port,
            "dry_run": cfg.dry_run,
            "router_backend": cfg.router_backend,
            "asr_mode": cfg.asr_mode,
            "has_api_key": dpapi::has_saved_secret(&AppConfig::dpapi_key_path()),
            "enrolled": enroll_profile.is_some(),
            "sensevoice_model_exists": std::path::Path::new(&cfg.sensevoice_model).exists(),
        }),
    );
    let lib = Arc::new(SherpaLib::load(&cfg.libs_dir)?);
    let pipeline = AudioPipeline::new(&cfg, &lib)?;
    let orca =
        Arc::new(OrcaCli::new(cfg.dry_run, cfg.high_risk_bots.clone()).with_sender_name(cfg.resolved_sender_name()));
    let llama = Arc::new(LlamaServerManager::new(cfg.clone()));
    let mut sm = VoiceStateMachine::new(cfg.clone(), Arc::clone(&llama), crate::eval::default_eval_bots(&cfg));
    sm.set_switch_catalog(Arc::new(SwitchCatalog::load()));
    sm.handed_over = HandedOver::load(&AppConfig::handed_over_path());

    let (cmd_tx, cmd_rx) = mpsc::channel::<UiCommand>();
    let (bg_tx, bg_rx) = mpsc::channel::<BgEvent>();
    let ipc = IpcBroadcaster::start(cfg.ipc_port, cmd_tx)?;
    let session_epoch = Arc::new(AtomicU64::new(0));
    let local_asr = shared_local(Arc::clone(&lib), &cfg);
    let heard_tx = bg_tx.clone();
    let reader = HostCore::new(crate::plugins::registry());
    let idle = Duration::from_secs(cfg.sensevoice_idle_unload_sec.max(15));
    let front = VoiceFront::new(Arc::clone(&lib), &cfg.models_dir, idle);
    let asr = AsrWorker::start(
        AsrRouter::new(Arc::clone(&lib), Arc::clone(&local_asr), front.clone(), &cfg)?,
        Arc::clone(&session_epoch),
        move |router, heard: &Heard, request| match &heard.screen {
            Some(screen) => {
                let card = OnCard { host: &reader, ctx: screen.context(), both: heard.both_languages, rescue: heard.rescue };
                router.read(request, &card)
            }
            None => router.transcribe(request),
        },
        move |heard, result| {
            let _ = heard_tx.send(BgEvent::Heard(heard, result));
        },
    );
    spawn_refresh_bots(Arc::clone(&orca), bg_tx.clone());
    spawn_index_bookmarks(bg_tx.clone());
    crate::eval_recordings::purge_later();

    let (mic, audio_rx) = MicCapture::start()?;
    logger::log_event(
        "audio_boot",
        json!({
            "sherpa_version": lib.version(),
            "device": mic.device_name,
            "sample_rate": mic.sample_rate,
            "channels": mic.channels,
            "noise_floor_gate": cfg.noise_floor_gate,
            "agc_max_gain": cfg.agc_max_gain,
        }),
    );
    let mut daemon = Daemon {
        cmd_enroll_profile: CommandEnrollmentProfile::load(&AppConfig::cmd_enrollment_dir()),
        cfg,
        sm,
        pipeline,
        host: HostCore::new(crate::plugins::registry()),
        asr,
        local_asr,
        front,
        owner_takes: Arc::new(owner_voice::load(&AppConfig::owner_voice_dir())),
        owner_gate: OwnerGate::default(),
        owner_sess: owner::OwnerSession::default(),
        ab_running: owner::Running::default(),
        hotwords: Arc::default(),
        enroll_profile,
        enroll_sess: EnrollmentSession::new(),
        cmd_enroll_sess: CmdEnrollSession::new(),
        pending_samples: Vec::with_capacity(FRAME_SAMPLES * 4),
        pending_listen: None,
        settings_visible: false,
        should_exit: false,
        vad_speech: false,
        utterance: 0,
        last_level_push: Instant::now(),
        card_since: Instant::now(),
        cloud_miss_told: false,
        notice: Cell::new(None),
        audio_rx,
        llama,
        orca,
        session_epoch,
        bg_tx,
        ipc,
    };
    daemon.configure_front();
    daemon.main_loop(&cmd_rx, &bg_rx);
    Ok(())
}

impl Daemon {
    fn main_loop(&mut self, cmd_rx: &mpsc::Receiver<UiCommand>, bg_rx: &mpsc::Receiver<BgEvent>) {
        let mut last_tick = Instant::now();
        let mut last_dropped_log = Instant::now();
        let mut logged_dropped = 0u64;
        let mut last_purge = Instant::now();
        while !self.should_exit {
            while let Ok(cmd) = cmd_rx.try_recv() {
                self.handle_ui_command(cmd);
                self.sync_epoch();
            }
            while let Ok(event) = bg_rx.try_recv() {
                self.handle_background(event);
                self.sync_epoch();
            }
            match self.audio_rx.recv_timeout(Duration::from_millis(20)) {
                Ok((samples, _, _)) => {
                    self.pending_samples.extend_from_slice(&samples);
                    while self.pending_samples.len() >= FRAME_SAMPLES {
                        let frame: Vec<f32> = self.pending_samples.drain(0..FRAME_SAMPLES).collect();
                        self.handle_frame(&frame);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.start_pending_listen();
            if last_tick.elapsed() >= Duration::from_millis(50) {
                last_tick = Instant::now();
                self.tick();
            }
            if last_purge.elapsed() >= Duration::from_secs(600) {
                last_purge = Instant::now();
                crate::eval_recordings::purge_later();
            }
            if last_dropped_log.elapsed() >= Duration::from_secs(30) {
                last_dropped_log = Instant::now();
                let dropped = self.ipc.dropped_levels_count();
                if dropped > logged_dropped {
                    logger::log_event("ipc_dropped_levels", json!({ "delta": dropped - logged_dropped, "total": dropped }));
                    logged_dropped = dropped;
                }
            }
        }
    }

    // --- small helpers shared by all handlers ---

    /// The number a new session would get. It counts once the state machine takes it.
    fn next_epoch(&self) -> u64 {
        self.session_epoch.load(Ordering::SeqCst) + 1
    }

    fn sync_epoch(&self) {
        self.session_epoch.fetch_max(self.sm.epoch, Ordering::SeqCst);
    }

    fn publish(&self) {
        self.sync_epoch();
        self.ipc.broadcast_json(&self.sm.snapshot());
    }

    fn publish_settings(&self) {
        let enrolled = self.enroll_profile.as_ref();
        let running = self.llama.is_running();
        self.ipc.broadcast_json(&make_settings_snapshot(&self.cfg, enrolled, running, &self.front, self.owner_enrolled()));
    }

    fn publish_cmd_enroll(&self, hint: impl Into<String>) {
        let status = make_cmd_enroll_status(&self.cmd_enroll_profile, &self.cmd_enroll_sess, hint.into(), true);
        self.ipc.broadcast_json(&status);
    }

    fn publish_channel(&self, epoch: u64) {
        self.ipc.broadcast_json(&DictationChannelEvent {
            event: "dictation_channel",
            epoch,
            channel: self.sm.dictation_channel.clone(),
            message: self.sm.dictation_channel_note.clone(),
        });
    }

    /// `highlight`: the chosen number, -1 for none, -2 for a warning.
    fn caption(&self, text: &str, receipt: impl Into<String>, highlight: i32) {
        let mut receipt: String = receipt.into();
        if let Some(notice) = self.notice.take() {
            receipt = if receipt.is_empty() { notice.to_string() } else { format!("{receipt} · {notice}") };
        }
        self.ipc.broadcast_json(&LiveCaptionEvent {
            event: "live_caption",
            text: text.to_string(),
            is_final: true,
            matched_action: receipt,
            highlight_index: highlight,
            speech_active: !text.is_empty(),
            rms_level: 0.0,
        });
    }

    /// After every change of card: forget old sound and stay deaf for a moment.
    fn settle(&mut self) {
        self.pipeline.clear_dictation();
        self.host.new_card();
        self.owner_gate.new_card();
        self.card_since = Instant::now();
        if self.sm.state == VoiceState::Standby {
            self.pending_listen = None;
            self.pipeline.reset(true);
            self.vad_speech = false;
        } else {
            self.pipeline.arm_guard(Instant::now(), entry_guard_ms(self.sm.state), entry_guard(self.sm.state));
        }
    }

    fn settle_and_publish(&mut self) {
        self.settle();
        self.publish();
    }

    /// Sound that arrived while nobody was listening for it.
    fn drain_mic(&mut self) {
        self.pending_samples.clear();
        while self.audio_rx.try_recv().is_ok() {}
    }

    fn release_wetype(&self, epoch: u64, reason: &str) {
        self.ipc.broadcast_json(&ReleaseWetypeEvent { event: "release_wetype", epoch, reason: reason.to_string() });
    }

    /// Ends a running recording of the wake word or of the command templates.
    fn stop_enrolling(&mut self, hint: &str) {
        if self.cmd_enroll_sess.active {
            self.cmd_enroll_sess.stop();
            self.publish_cmd_enroll(format!("{hint}（当前已校准 {}/{COMMANDS}）", self.cmd_enroll_profile.enrolled_count()));
        }
        if self.owner_sess.active() {
            self.owner_command(UiCommand::CancelOwnerEnroll);
        }
        if !self.enroll_sess.recordings.is_empty() || self.enroll_sess.in_speech {
            self.enroll_sess.reset_all();
            self.ipc.broadcast_json(&EnrollStatusEvent::note(false, 0, hint));
        }
    }

    // --- events ---

    fn wake(&mut self, via_hotkey: bool, how: &str) {
        self.cloud_miss_told = false;
        self.pending_listen = None;
        let mut catalog = SwitchCatalog::load();
        catalog.bookmarks = Arc::clone(&self.sm.switch_catalog.bookmarks);
        self.hotwords = Arc::new(voice::hotwords(&catalog, &self.sm.bots));
        self.sm.set_switch_catalog(Arc::new(catalog));
        self.asr.warm();
        self.front.warm();
        self.sm.wake_command_palette(self.next_epoch(), via_hotkey, how);
        self.settle_and_publish();
        spawn_refresh_bots(Arc::clone(&self.orca), self.bg_tx.clone());
        spawn_index_bookmarks(self.bg_tx.clone());
    }

    fn handle_background(&mut self, event: BgEvent) {
        match event {
            BgEvent::BotsRefreshed(mut list) => {
                for b in &mut list {
                    b.high_risk = self.cfg.is_high_risk(&b.name);
                }
                self.sm.bots = list;
                if !matches!(self.sm.state, VoiceState::Standby | VoiceState::Enrolling) {
                    self.publish();
                }
            }
            BgEvent::BookmarksIndexed(index) => {
                Arc::make_mut(&mut self.sm.switch_catalog).bookmarks = Arc::new(index);
            }
            BgEvent::RouteFinished { epoch, result } => {
                if self.sm.apply_async_route_result(epoch, result) {
                    self.settle_and_publish();
                }
            }
            BgEvent::SendFinished { epoch, result } => {
                if self.sm.on_send_finished(epoch, result) {
                    self.settle_and_publish();
                }
            }
            BgEvent::CloudModelsFetched(m) => self.ipc.broadcast_json(&m),
            BgEvent::CloudTestFinished(t) => self.ipc.broadcast_json(&t),
            BgEvent::NeedsYouFetched { epoch, result } => {
                if self.sm.apply_needs_you_fetched(epoch, result) {
                    self.settle_and_publish();
                }
            }
            BgEvent::NeedsYouSendFinished { epoch, result } => {
                if self.sm.on_needs_you_send_finished(epoch, result) {
                    self.settle_and_publish();
                }
            }
            BgEvent::Heard(heard, result) if heard.dictation => match result {
                Ok(out) => self.finish_dictation(&out.text, heard.epoch),
                Err(err) => {
                    if self.sm.on_fallback_asr_failed(heard.epoch, &err) {
                        self.publish_channel(heard.epoch);
                        self.settle_and_publish();
                    }
                }
            },
            BgEvent::Heard(heard, result) => self.on_heard(heard, result),
            BgEvent::Owner(news) => self.on_owner_news(news),
            BgEvent::VoiceAb(status) => self.ipc.broadcast_json(&status),
            BgEvent::Planned { epoch, utterance, result } => self.on_planned(epoch, utterance, result),
        }
    }

    fn handle_frame(&mut self, frame: &[f32]) {
        if self.sm.state == VoiceState::Enrolling {
            if self.owner_sess.active() {
                self.owner_frame(frame);
            } else if self.cmd_enroll_sess.active {
                process_cmd_enrollment_frame(
                    frame,
                    &mut self.pipeline,
                    &mut self.sm,
                    &mut self.cmd_enroll_profile,
                    &mut self.cmd_enroll_sess,
                    &mut self.last_level_push,
                    &self.session_epoch,
                    &self.ipc,
                );
            } else {
                process_enrollment_frame(
                    frame,
                    &mut self.pipeline,
                    &mut self.cfg,
                    &mut self.sm,
                    &mut self.enroll_profile,
                    &mut self.enroll_sess,
                    &mut self.last_level_push,
                    &self.session_epoch,
                    &self.llama,
                    &self.front,
                    !self.owner_takes.is_empty(),
                    &self.ipc,
                );
            }
            return;
        }
        let mode = listen_mode(&self.sm, self.settings_visible);
        let out = self.pipeline.process_audio_frame(frame, Instant::now(), mode, self.enroll_profile.as_ref());
        self.vad_speech = out.vad_speech;
        self.push_levels(&out.stats, out.vad_speech);
        match out.action {
            AudioAction::None => {}
            AudioAction::Wake { how } => self.wake(false, &how),
            AudioAction::Sentence(sentence) => self.on_sentence(sentence),
        }
    }

    fn push_levels(&mut self, stats: &AudioChunkStats, vad_speech: bool) {
        if self.sm.state == VoiceState::Standby || self.last_level_push.elapsed() < Duration::from_millis(55) {
            return;
        }
        self.last_level_push = Instant::now();
        self.ipc.broadcast_levels(&AudioLevelEvent {
            event: "levels",
            raw_rms: stats.raw_rms,
            bars: stats.bars,
            speech_active: vad_speech || stats.speech_energy,
        });
    }

    fn start_pending_listen(&mut self) {
        let Some(p) = self.pending_listen.take_if(|p| Instant::now() >= p.due) else {
            return;
        };
        if self.sm.state == VoiceState::CommandPalette {
            self.vad_speech = false;
            self.sm.wake_with_preselected_bot(p.epoch, p.bot, &p.reason);
            self.settle_and_publish();
        }
    }

    fn tick(&mut self) {
        let (changed, release_reason) = self.sm.tick(self.vad_speech);
        self.sync_epoch();
        if let Some(reason) = release_reason {
            let is_fallback = self.sm.dictation_channel == "fallback_local_asr";
            logger::log_event(
                "wetype_release",
                json!({ "epoch": self.sm.epoch, "reason": reason, "fallback_asr": is_fallback }),
            );
            if is_fallback && matches!(reason.as_str(), "post_speech_silence" | "watchdog_45s") {
                self.transcribe_dictation(self.sm.epoch);
            } else {
                self.release_wetype(self.sm.epoch, &reason);
            }
        }
        if changed {
            if self.sm.state == VoiceState::Standby {
                self.stop_enrolling("录入已超时自动停止");
            }
            self.settle_and_publish();
        }
        if self.sm.state == VoiceState::Standby {
            if let Ok(mut local) = self.local_asr.try_lock() {
                local.unload_if_idle();
            }
            if !self.ab_running.load(Ordering::SeqCst) {
                self.front.unload_if_idle();
            }
        }
    }

    // --- dictation ---

    /// The input method never showed up: the recording made meanwhile goes to the recogniser.
    fn transcribe_dictation(&mut self, epoch: u64) {
        let pcm = self.pipeline.take_dictation();
        if pcm.len() < MIN_DICTATION_SAMPLES {
            logger::log_event("fallback_asr_short_audio", json!({ "epoch": epoch, "samples": pcm.len() }));
            self.finish_dictation("", epoch);
            return;
        }
        let now = Instant::now();
        self.sm.begin_fallback_transcribe(now);
        self.publish();
        let pcm = Arc::new(pcm);
        let heard = Heard {
            state: self.sm.state,
            epoch,
            utterance: self.utterance,
            started: now,
            ended: now,
            after_sound: false,
            peak_rms: 0.0,
            in_guard: false,
            speech_ms: 0,
            since_card_ms: 0,
            pcm: Arc::clone(&pcm),
            screen: None,
            both_languages: false,
            rescue: false,
            dictation: true,
        };
        self.asr.submit(AsrJob {
            tag: heard,
            epoch: self.session_epoch.load(Ordering::SeqCst),
            pcm,
            hotwords: Arc::clone(&self.hotwords),
            context_hint: "中文口述",
            language: Spoken::Mandarin,
            patient: true,
        });
    }

    /// The final text of a long dictation, from the input method or from the recogniser.
    fn finish_dictation(&mut self, text: &str, epoch: u64) {
        let outcome = self.sm.on_wetype_final(text, epoch);
        self.sync_epoch();
        match outcome {
            WetypeFinalOutcome::Route(ep, text) => {
                self.publish();
                spawn_async_route(
                    self.cfg.clone(),
                    Arc::clone(&self.llama),
                    self.sm.bots.clone(),
                    ep,
                    text,
                    Arc::clone(&self.session_epoch),
                    self.bg_tx.clone(),
                );
            }
            WetypeFinalOutcome::CheckNeedsYou(ep) => {
                self.publish();
                self.fetch_needs_you(ep);
            }
            WetypeFinalOutcome::Search(_, text) => {
                self.settle_and_publish();
                self.search(&text);
            }
            WetypeFinalOutcome::None => self.settle_and_publish(),
        }
    }

    fn fetch_needs_you(&self, epoch: u64) {
        self.sync_epoch();
        spawn_fetch_needs_you(
            Arc::clone(&self.orca),
            self.sm.bots.clone(),
            epoch,
            Arc::clone(&self.session_epoch),
            self.bg_tx.clone(),
        );
    }
}
