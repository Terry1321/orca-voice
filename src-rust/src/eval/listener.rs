//! A user in front of the microphone, as far as the core can tell.
use super::default_eval_bots;
use crate::asr::language::{LanguageMode, Spoken};
use crate::asr::local::LocalAsr;
use crate::asr::{AsrProvider, AsrRequest};
use crate::config::AppConfig;
use crate::host::normalize;
use crate::daemon::voice::FAINT_RMS;
use crate::asr::language::MAX_SECOND_SAMPLES;
use crate::host::hearing::Settled;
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
    pub asr: LocalAsr,
    pub host: HostCore,
    pub catalog: SwitchCatalog,
    pub bots: Vec<BotEntry>,
    pub now: Instant,
    pub both: bool,
}

/// What came of a stretch of sound.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    /// Every sentence, as recognised.
    pub heard: Vec<String>,
    /// Every command that would run. Hints and refusals are not commands.
    pub got: Vec<String>,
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
        Ok(Self {
            pipe: AudioPipeline::new(cfg, &lib)?,
            asr: LocalAsr::new(lib, cfg),
            host: HostCore::new(crate::plugins::registry()),
            catalog: SwitchCatalog::default(),
            bots: default_eval_bots(cfg),
            now: Instant::now(),
            both: LanguageMode::parse(&cfg.asr_language_mode) == LanguageMode::Both,
        })
    }

    /// Every sentence the microphone layer cuts out of `samples`.
    pub fn sentences(&mut self, samples: &[f32]) -> Vec<Sentence> {
        let mut out = Vec::new();
        for chunk in samples.chunks(FRAME_SAMPLES) {
            let mut frame = chunk.to_vec();
            frame.resize(FRAME_SAMPLES, 0.0);
            self.now += FRAME;
            let step = self.pipe.process_audio_frame(&frame, self.now, ListenMode::Sentences, None);
            if let AudioAction::Sentence(s) = step.action {
                out.push(s);
            }
        }
        out
    }

    /// As in the daemon: read as Mandarin, and as Cantonese when that can change what happens.
    pub fn read(&mut self, pcm: &[f32], state: VoiceState) -> Result<(String, bool), String> {
        let first = self.recognise(pcm)?;
        let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
        let Some(doubt) = self.host.doubt(&first, &ctx, self.both).filter(|_| pcm.len() <= MAX_SECOND_SAMPLES) else {
            return Ok((first, true));
        };
        let request = AsrRequest { pcm_16k: pcm, hotwords: &[], context_hint: "", language: Spoken::Cantonese };
        let second = self.asr.transcribe(&request).map(|o| o.text);
        let second = second.as_ref().map(String::as_str).map_err(String::as_str);
        Ok(match self.host.settle(doubt, &first, second, &ctx) {
            Settled::Words(words) => (words, true),
            Settled::DoNotSend => (format!("{first} / {}", second.unwrap_or("")), false),
        })
    }

    pub fn recognise(&mut self, pcm: &[f32]) -> Result<String, String> {
        Ok(self.asr.transcribe(&AsrRequest { pcm_16k: pcm, hotwords: &[], context_hint: "", language: Default::default() })?.text)
    }

    /// One text on one card, as the command that would run.
    pub fn understand(&mut self, text: &str, state: VoiceState, started: Instant, ended: Instant) -> Option<String> {
        self.understand_at(text, state, Moment { started, ended, faint: false })
    }

    fn understand_at(&mut self, text: &str, state: VoiceState, moment: Moment) -> Option<String> {
        let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
        let decision = self.host.decide_at(text, moment, &ctx, || None);
        command_of(&self.host, decision, &ctx)
    }

    pub fn hear(&mut self, samples: &[f32], state: VoiceState) -> Result<Outcome, String> {
        let mut outcome = Outcome::default();
        for s in self.sentences(samples) {
            let (text, agreed) = self.read(&s.pcm, state)?;
            let voided = !agreed || s.in_guard && self.host.can_send(state.as_str());
            if voided || normalize(&text).is_empty() {
                // As in the daemon: nothing is decided, but it raises a doubt.
                let ctx = ScreenContext { state: state.as_str(), catalog: &self.catalog, bots: &self.bots, choices: &[] };
                self.host.passed_over(voided.then_some(text.as_str()), s.ended, &ctx);
            } else {
                if s.after_sound {
                    self.host.after_sound(s.started);
                }
                let moment = Moment { started: s.started, ended: s.ended, faint: s.peak_rms < FAINT_RMS };
                outcome.got.extend(self.understand_at(&text, state, moment));
            }
            outcome.heard.push(text);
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
