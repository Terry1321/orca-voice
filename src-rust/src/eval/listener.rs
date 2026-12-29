//! A user in front of the microphone, as far as the core can tell.
use super::default_eval_bots;
use crate::asr::alone::Around;
use crate::asr::language::LanguageMode;
use crate::asr::worker::TAKE_BACK;
use crate::asr::{shared_local, AsrOutput, AsrProvider, AsrRequest, AsrRouter};
use crate::config::AppConfig;
use crate::host::normalize;
use crate::daemon::voice::FAINT_RMS;
use crate::audio_front::{OwnerCheck, VoiceFront, Wants};
use crate::host::hearing::{OnCard, Settled};
use crate::owner_voice::{Level, Owner, OwnerGate};
use crate::host::planner::{Decision, HostCore, Layout, Moment};
use crate::plugins::orca::cli::BotEntry;
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::plugins::{DesktopStep, ScreenContext};
use crate::session::VoiceState;
use crate::sherpa_ffi::SherpaLib;
use crate::wake_audio::capture::{load_wav_16k, FRAME_SAMPLES};
use crate::wake_audio::segmenter::Sentence;
use crate::wake_audio::{AudioAction, AudioPipeline, ListenMode};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_millis(32);

pub fn room_noise(len: usize, rms: f32, seed: u64) -> Vec<f32> {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let u = ((x >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
        out.push(((u * 2.0 - 1.0) as f32) * rms * 1.732);
    }
    out
}

pub struct Listener {
    pub pipe: AudioPipeline,
    pub asr: AsrRouter,
    pub host: HostCore,
    pub catalog: SwitchCatalog,
    pub bots: Vec<BotEntry>,
    pub now: Instant,
    pub both: bool,
    pub front: VoiceFront,
    pub rescue: bool,
    pub gate: OwnerGate,
}

/// What came of a stretch of sound.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    /// Every sentence, as recognised.
    pub heard: Vec<String>,
    /// Every command that would run. Hints and refusals are not commands.
    pub got: Vec<String>,
    /// Sends that both readings agreed on, stopped because somebody else is talking in the sound.
    pub not_alone: usize,
    /// Sends dropped because someone went on speaking within `TAKE_BACK`.
    pub taken_back: usize,
    /// What the voice print said about each send that got this far.
    pub owner: Vec<Owner>,
    /// Commands understood only after cleaning, and by which model.
    pub rescued: Vec<&'static str>,
}

/// One sentence after all readings.
pub struct ReadOut {
    pub words: String,
    pub agreed: bool,
    pub around: Option<Around>,
    pub owner: OwnerCheck,
    pub rescued: Option<&'static str>,
}

/// `tool:value`, with the pane for lists: `scroll_region:down@left`.
fn step_name(s: &DesktopStep) -> String {
    let pane = if s.pane == "left" { "@left" } else { "" };
    if s.value.is_empty() {
        s.tool.to_string()
    } else {
        format!("{}:{}{pane}", s.tool, s.value)
    }
}

/// The command a decision leads to. Hints and refusals lead to none.
pub fn command_of(host: &HostCore, decision: Decision, ctx: &ScreenContext) -> Option<String> {
    match decision {
        Decision::Reply(command) => Some(command.to_string()),
        Decision::Run { plan, .. } => match host.lay_out(&plan, ctx) {
            Layout::Session(command) => Some(command),
            Layout::Desktop { steps, .. } => Some(steps.iter().map(step_name).collect::<Vec<_>>().join("+")),
            Layout::Choose { options, .. } => Some(format!("choose:{}", options.len())),
            Layout::Hint(_) => None,
        },
        _ => None,
    }
}

impl Listener {
    pub fn new(cfg: &AppConfig) -> Result<Self, String> {
        let lib = Arc::new(SherpaLib::load(&cfg.libs_dir)?);
        let front = VoiceFront::new(Arc::clone(&lib), &cfg.models_dir, Duration::from_secs(600));
        Ok(Self {
            front: front.clone(),
            rescue: false,
            gate: OwnerGate::default(),
            pipe: AudioPipeline::new(cfg, &lib)?,
            asr: AsrRouter::new(Arc::clone(&lib), shared_local(lib, cfg), front, cfg)?,
            host: HostCore::new(crate::plugins::registry()),
            catalog: SwitchCatalog::default(),
            bots: default_eval_bots(cfg),
            now: Instant::now(),
            both: LanguageMode::parse(&cfg.asr_language_mode) == LanguageMode::Both,
        })
    }

    /// Every sentence the microphone layer cuts out of `samples`, and whether someone was heard again
    /// before the daemon would have acted on it.
    fn sentences(&mut self, samples: &[f32]) -> Vec<(Sentence, bool)> {
        let mut out: Vec<(Sentence, bool)> = Vec::new();
        for chunk in samples.chunks(FRAME_SAMPLES) {
            let mut frame = chunk.to_vec();
            frame.resize(FRAME_SAMPLES, 0.0);
            self.now += FRAME;
            let step = self.pipe.process_audio_frame(&frame, self.now, ListenMode::Sentences, None);
            if let AudioAction::Sentence(s) = step.action {
                out.push((s, false));
            } else if let Some((s, resumed)) = out.last_mut() {
                *resumed |= (self.pipe.is_hearing() || self.pipe.has_sounded_since()) && self.now.saturating_duration_since(s.ended) < TAKE_BACK;
            }
        }
        out
    }

    /// The very reading of the daemon: `asr::AsrRouter` with the doubts of the card.
    pub fn read_all(&mut self, pcm: &[f32], state: VoiceState) -> Result<AsrOutput, String> {
        let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
        let card = OnCard { host: &self.host, ctx, both: self.both, rescue: self.rescue };
        self.asr.read(&AsrRequest { pcm_16k: pcm, hotwords: &[], context_hint: "", language: Default::default() }, &card)
    }

    pub fn read(&mut self, pcm: &[f32], state: VoiceState) -> Result<ReadOut, String> {
        let out = self.read_all(pcm, state)?;
        let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
        let (mut words, mut agreed, mut rescued) = (out.text.clone(), true, None);
        if let (Some(doubt), Some(second)) = (self.host.doubt(&out.text, &ctx, self.both), &out.second) {
            let second = second.as_ref().map(String::as_str).map_err(String::as_str);
            match self.host.settle(doubt, &out.text, second, &ctx) {
                Settled::Words(settled) => words = settled,
                Settled::DoNotSend => (words, agreed) = (format!("{} / {}", out.text, second.unwrap_or("")), false),
            }
        }
        if let Some(r) = out.rescued.filter(|r| self.host.accepts_rescue(&r.text, &ctx)) {
            (words, rescued) = (r.text, Some(r.by));
        }
        Ok(ReadOut { words, agreed, around: out.around, owner: out.owner, rescued })
    }

    /// The helpers for a noisy home, loaded at once.
    pub fn use_front(&mut self, wants: Wants) {
        self.rescue = wants.noise || wants.focus;
        self.front.configure(wants);
        self.front.warm();
        while self.front.is_warming() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn recognise(&mut self, pcm: &[f32]) -> Result<String, String> {
        Ok(self.asr.transcribe(&AsrRequest { pcm_16k: pcm, hotwords: &[], context_hint: "", language: Default::default() })?.text)
    }

    /// One text on one card, as the command that would run.
    pub fn understand(&mut self, text: &str, state: VoiceState, started: Instant, ended: Instant) -> Option<String> {
        let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
        let decision = self.host.decide_at(text, Moment { started, ended, faint: false }, &ctx, || None);
        command_of(&self.host, decision, &ctx)
    }

    /// As `Daemon::on_card_sentence`, with the last two gates of every spoken send.
    fn decide(&mut self, read: &ReadOut, s: &Sentence, resumed: bool, state: VoiceState, outcome: &mut Outcome) {
        let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
        let moment = Moment { started: s.started, ended: s.ended, faint: s.peak_rms < FAINT_RMS };
        let decision = self.host.decide_at(&read.words, moment, &ctx, || None);
        if self.host.sends(&decision) {
            if resumed {
                outcome.taken_back += 1;
                return;
            }
            if read.around != Some(Around::Nothing) {
                outcome.not_alone += 1;
                return;
            }
            let owner = self.gate.judge(&read.owner, s.speech_ms, Level::Standard, self.now);
            outcome.owner.push(owner);
            if owner != Owner::Yes {
                return;
            }
        }
        outcome.got.extend(command_of(&self.host, decision, &ctx));
    }

    pub fn hear(&mut self, samples: &[f32], state: VoiceState) -> Result<Outcome, String> {
        let mut outcome = Outcome::default();
        for (s, resumed) in self.sentences(samples) {
            let read = self.read(&s.pcm, state)?;
            let voided = !read.agreed || s.in_guard && self.host.can_send(state.as_str());
            if voided || normalize(&read.words).is_empty() {
                // As in the daemon: nothing is decided, but it raises a doubt.
                let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
                self.host.passed_over(voided.then_some(read.words.as_str()), s.ended, &ctx);
            } else {
                if s.after_sound {
                    self.host.after_sound(s.started);
                }
                self.decide(&read, &s, resumed, state, &mut outcome);
                outcome.rescued.extend(read.rescued);
            }
            outcome.heard.push(read.words);
        }
        Ok(outcome)
    }

    /// A clip with a quiet room before and after it, on a card that has just settled.
    pub fn hear_wav(&mut self, wav: &Path, state: VoiceState, seed: u64) -> Result<Outcome, String> {
        self.pipe.reset(true);
        self.host.new_card();
        let mut samples = room_noise(6400, 0.0002, seed);
        samples.extend(load_wav_16k(&wav.to_string_lossy())?);
        samples.extend(room_noise(16000, 0.00015, seed + 50));
        self.hear(&samples, state)
    }
}

/// Phrase, card states, and the only command that may come out. `None`: nothing may come out.
pub type Case = (&'static str, &'static [VoiceState], Option<&'static str>);

/// Runs `<dir>/<stem>_{normal,fast}.wav`. Fails on any wrong command, on recall below 90% and on a
/// phrase that is never recognised.
pub fn run_cases(who: &mut Listener, dir: &Path, cases: &[Case], title: &str) -> Result<(), String> {
    let (mut total, mut hits, mut negatives, mut wrong) = (0usize, 0usize, 0usize, 0usize);
    let mut never = Vec::new();
    for (i, (stem, states, want)) in cases.iter().enumerate() {
        let mut phrase_hits = 0;
        for state in *states {
            for speed in ["normal", "fast"] {
                let out = who.hear_wav(&dir.join(format!("{stem}_{speed}.wav")), *state, 300 + i as u64)?;
                let ok = out.got.iter().map(String::as_str).eq(want.iter().copied());
                let verdict = match (ok, out.got.is_empty()) {
                    (true, _) => "OK",
                    (false, true) => "MISS",
                    _ => "WRONG",
                };
                wrong += usize::from(verdict == "WRONG");
                if want.is_some() {
                    total += 1;
                    hits += usize::from(ok);
                    phrase_hits += usize::from(ok);
                } else {
                    negatives += 1;
                }
                let state = state.as_str();
                println!("  [{title}] {state:20} {stem}_{speed} heard={:?} got={:?} [{verdict}]", out.heard, out.got);
            }
        }
        if want.is_some() && phrase_hits == 0 {
            never.push(*stem);
        }
    }
    println!("  [{title} Summary] recall={hits}/{total}, negatives={negatives}, wrong={wrong}, never={never:?}");
    if wrong > 0 || hits * 100 < total * 90 || !never.is_empty() {
        return Err(format!("{title} FAIL: wrong={wrong}, recall={hits}/{total}, never recognised={never:?}"));
    }
    Ok(())
}
