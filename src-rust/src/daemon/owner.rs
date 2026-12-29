//! The owner's voice in the running program: recording it, trying it, forgetting it, and the last word on a
//! spoken send. What a voice print is and when it counts is decided in `owner_voice`.
use super::bg::BgEvent;
use super::voice::Heard;
use super::Daemon;
use crate::asr::language::{Spoken, MAX_SECOND_SAMPLES};
use crate::asr::{AsrProvider, AsrRequest};
use crate::audio_front::speaker_ffi::likeness;
use crate::audio_front::{peak_rms, OwnerCheck, Wants};
use crate::config::AppConfig;
use crate::eval_recordings;
use crate::host::planner::HostCore;
use crate::host::Verdict;
use crate::ipc::{
    AudioLevelEvent, OwnerVoiceStatusEvent, OwnerVoiceTestEvent, UiCommand, VoiceAbRow, VoiceAbStatusEvent,
};
use crate::logger;
use crate::owner_voice::{self, consistency, Level, Owner, ENOUGH_MS, LONG_MS, ONE_MORE, SENTENCES};
use crate::plugins::{ScreenContext, PALETTE};
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::wake_audio::capture::load_wav_16k;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAME_MS: u64 = 32;
/// Sound kept from before the voice is noticed.
const PREROLL: usize = 4096;
/// Between two halves of a sentence people breathe; this long a silence ends it.
const END_FRAMES: u32 = 25;
const MAX_TAKE: usize = 16000 * 9;
const SHORTEST_MS: u64 = 400;
/// Recordings read for one comparison.
const AB_CLIPS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Idle,
    Enrol,
    Test,
}

/// The sentences recorded so far. Only in memory until all of them fit together.
#[derive(Default)]
pub struct OwnerSession {
    mode: Mode,
    /// Tells the answer for this recording from one that was given up.
    run: u64,
    takes: Vec<Option<(Vec<f32>, u64)>>,
    preroll: Vec<f32>,
    buf: Vec<f32>,
    voiced_ms: u64,
    silent: u32,
    /// All is said; the voices are being compared.
    waiting: bool,
}

impl OwnerSession {
    pub fn active(&self) -> bool {
        self.mode != Mode::Idle
    }

    fn start(&mut self, mode: Mode) {
        let takes = if mode == Mode::Enrol { vec![None; SENTENCES.len()] } else { vec![None] };
        *self = Self { mode, run: self.run + 1, takes, ..Self::default() };
    }

    fn stop(&mut self) {
        *self = Self { run: self.run + 1, ..Self::default() };
    }

    fn next(&self) -> Option<usize> {
        self.takes.iter().position(Option::is_none)
    }

    fn total_ms(&self) -> u64 {
        self.takes.iter().flatten().map(|(_, ms)| ms).sum()
    }

    /// A complete sentence and its voiced milliseconds, once its end is reached.
    fn push(&mut self, frame: &[f32], voice: bool) -> Option<(Vec<f32>, u64)> {
        if self.buf.is_empty() && !voice {
            self.preroll.extend_from_slice(frame);
            let old = self.preroll.len().saturating_sub(PREROLL);
            self.preroll.drain(..old);
            return None;
        }
        if self.buf.is_empty() {
            self.buf = std::mem::take(&mut self.preroll);
        }
        self.buf.extend_from_slice(frame);
        self.voiced_ms += if voice { FRAME_MS } else { 0 };
        self.silent = if voice { 0 } else { self.silent + 1 };
        if self.silent < END_FRAMES && self.buf.len() < MAX_TAKE {
            return None;
        }
        self.silent = 0;
        Some((std::mem::take(&mut self.buf), std::mem::take(&mut self.voiced_ms)))
    }
}

/// Worked out aside, because loading the model takes a moment.
pub enum OwnerNews {
    Enrolled { run: u64, takes: Vec<Vec<f32>>, quality: f32, odd: Option<usize>, checked: bool },
    Tested { run: u64, score: Option<f32> },
}

fn sentence(i: usize) -> &'static str {
    SENTENCES.get(i).copied().unwrap_or(ONE_MORE)
}

impl Daemon {
    /// What the settings and the enrolment ask of the helpers.
    pub(super) fn configure_front(&self) {
        self.front.configure(Wants {
            noise: self.cfg.denoise_mode == "rescue",
            focus: self.cfg.owner_focus_enabled,
            speaker: self.cfg.owner_voiceprint_enabled,
            takes: Arc::clone(&self.owner_takes),
        });
    }

    /// Another recording begins.
    pub(super) fn stop_owner_session(&mut self) {
        if self.owner_sess.active() {
            self.owner_sess.stop();
            self.owner_status(false, true, "已停止，没有保存这次录音", 0.0);
        }
    }

    pub(super) fn owner_enrolled(&self) -> bool {
        !self.owner_takes.is_empty()
    }

    /// Whether this spoken, valid confirmation may send. Says why when it may not.
    pub(super) fn owner_agrees(&mut self, heard: &Heard, text: &str, check: &OwnerCheck) -> bool {
        let level = Level::parse(&self.cfg.owner_voiceprint_level);
        let verdict = self.owner_gate.judge(check, heard.speech_ms, level, Instant::now());
        if *check != OwnerCheck::Off {
            // No score: how alike two voices are is nobody's business but the user's.
            logger::log_event("owner_check", json!({ "verdict": format!("{verdict:?}"), "speech_ms": heard.speech_ms }));
        }
        match verdict {
            Owner::Yes => return true,
            Owner::SayAgain => self.caption(text, "没认准是你，请再说一次：确认发送", -2),
            Owner::No => self.caption(text, "不像主人的声音，没有发送。可点按钮发送", -2),
        }
        false
    }

    fn owner_status(&self, active: bool, ok: bool, hint: impl Into<String>, quality: f32) {
        let step = self.owner_sess.next().map_or(0, |i| i + 1);
        self.ipc.broadcast_json(&OwnerVoiceStatusEvent {
            event: "owner_voice_status",
            active,
            step,
            total: self.owner_sess.takes.len().max(SENTENCES.len()),
            hint: hint.into(),
            ok,
            enrolled: self.owner_enrolled(),
            quality,
        });
    }

    fn owner_test_result(&self, score: Option<f32>, message: &str) {
        let level = Level::parse(&self.cfg.owner_voiceprint_level);
        self.ipc.broadcast_json(&OwnerVoiceTestEvent {
            event: "owner_voice_test",
            ok: score.is_some(),
            score: score.unwrap_or(0.0),
            level: level.as_str().to_string(),
            passed: score.is_some_and(|s| s >= level.threshold()),
            message: message.to_string(),
        });
    }

    fn ask_for(&self, step: usize, before: &str) {
        self.owner_status(true, before.is_empty(), format!("{before}请自然地说：「{}」", sentence(step)), 0.0);
    }

    pub(super) fn owner_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::StartOwnerEnroll => {
                self.interrupt();
                self.owner_sess.start(Mode::Enrol);
                self.enter_enrolling();
                self.ask_for(0, "");
            }
            UiCommand::TestOwnerVoice => {
                if !self.owner_enrolled() {
                    return self.owner_test_result(None, "还没有录入主人声音");
                }
                self.interrupt();
                self.owner_sess.start(Mode::Test);
                self.enter_enrolling();
                self.owner_status(true, true, "请说一句：「确认发送」", 0.0);
            }
            UiCommand::CancelOwnerEnroll if self.owner_sess.active() => {
                self.owner_sess.stop();
                self.leave_enrolling("owner_enroll_cancelled");
                self.owner_status(false, true, "已停止，没有保存这次录音", 0.0);
            }
            UiCommand::ClearOwnerVoice => {
                self.owner_sess.stop();
                self.leave_enrolling("owner_voice_cleared");
                let gone = owner_voice::clear(&AppConfig::owner_voice_dir());
                logger::log_event("owner_voice_cleared", json!({ "ok": gone.is_ok() }));
                if gone.is_ok() {
                    self.owner_takes = Arc::default();
                    self.owner_gate.new_card();
                    self.configure_front();
                }
                let hint = if gone.is_ok() { "已删除主人声音，语音发送不再核对声音" } else { "没有删除成功，请重试" };
                self.owner_status(false, gone.is_ok(), hint, 0.0);
                self.publish_settings();
            }
            UiCommand::RunVoiceAb => self.run_voice_ab(),
            UiCommand::CancelVoiceAb => self.ab_running.store(false, Ordering::SeqCst),
            _ => {}
        }
    }

    pub(super) fn owner_frame(&mut self, frame: &[f32]) {
        let (_, for_vad, stats) = self.pipeline.agc.process_frame(frame);
        self.pipeline.vad.accept_waveform(&for_vad);
        let voice = self.pipeline.vad.is_speech_detected();
        self.pipeline.vad.drain_segments();
        if self.last_level_push.elapsed() >= Duration::from_millis(50) {
            self.last_level_push = Instant::now();
            self.ipc.broadcast_levels(&AudioLevelEvent {
                event: "levels",
                raw_rms: stats.raw_rms,
                bars: stats.bars,
                speech_active: voice || stats.speech_energy,
            });
        }
        if self.owner_sess.waiting {
            return;
        }
        if voice {
            self.sm.last_activity_at = Instant::now();
        }
        if let Some((pcm, voiced_ms)) = self.owner_sess.push(frame, voice) {
            self.sm.last_activity_at = Instant::now();
            self.owner_take(pcm, voiced_ms);
        }
    }

    fn owner_take(&mut self, pcm: Vec<f32>, voiced_ms: u64) {
        let Some(step) = self.owner_sess.next() else {
            return;
        };
        let short = self.owner_sess.mode == Mode::Test || sentence(step) == "确认发送";
        let least = if short { SHORTEST_MS } else { LONG_MS };
        if voiced_ms < least || peak_rms(&pcm) < super::voice::FAINT_RMS {
            return self.ask_for(step, "没听清，");
        }
        self.owner_sess.takes[step] = Some((pcm, voiced_ms));
        let too_little = self.owner_sess.mode == Mode::Enrol && self.owner_sess.total_ms() < ENOUGH_MS;
        if too_little && self.owner_sess.next().is_none() && self.owner_sess.takes.len() < SENTENCES.len() + 4 {
            self.owner_sess.takes.push(None);
        }
        if let Some(next) = self.owner_sess.next() {
            return self.ask_for(next, "");
        }
        self.owner_sess.waiting = true;
        let run = self.owner_sess.run;
        let (front, tx) = (self.front.clone(), self.bg_tx.clone());
        let recorded: Vec<(Vec<f32>, u64)> = self.owner_sess.takes.iter().flatten().cloned().collect();
        if self.owner_sess.mode == Mode::Test {
            self.owner_status(true, true, "正在比对…", 0.0);
            let enrolled = Arc::clone(&self.owner_takes);
            std::thread::spawn(move || {
                let score = front.voices_of(&[recorded[0].0.clone()]).and_then(|mut new| {
                    let known = front.voices_of(&enrolled)?.into_iter().flatten().collect::<Vec<_>>();
                    let owner = crate::audio_front::speaker_ffi::mean(&known)?;
                    Some(likeness(&new.pop()??, &owner))
                });
                let _ = tx.send(BgEvent::Owner(OwnerNews::Tested { run, score }));
            });
            return;
        }
        self.owner_status(true, true, "正在核对这几句是不是同一个人…", 0.0);
        std::thread::spawn(move || {
            let (takes, voiced): (Vec<Vec<f32>>, Vec<u64>) = recorded.into_iter().unzip();
            let voices = front.voices_of(&takes);
            let (quality, odd) = voices.as_ref().map_or((0.0, None), |v| consistency(v, &voiced));
            let news = OwnerNews::Enrolled { run, takes, quality, odd, checked: voices.is_some() };
            let _ = tx.send(BgEvent::Owner(news));
        });
    }

    pub(super) fn on_owner_news(&mut self, news: OwnerNews) {
        match news {
            OwnerNews::Tested { run, score } if run == self.owner_sess.run => {
                self.owner_sess.stop();
                self.leave_enrolling("owner_voice_tested");
                self.owner_status(false, true, "", 0.0);
                self.owner_test_result(score, if score.is_some() { "" } else { "声纹模型不可用，无法打分" });
            }
            OwnerNews::Enrolled { run, odd: Some(i), .. } if run == self.owner_sess.run => {
                self.owner_sess.waiting = false;
                self.owner_sess.takes[i] = None;
                self.sm.last_activity_at = Instant::now();
                self.ask_for(i, "这一句和其他几句不像同一个人，");
            }
            OwnerNews::Enrolled { run, takes, quality, checked, .. } if run == self.owner_sess.run => {
                let saved = owner_voice::save(&AppConfig::owner_voice_dir(), &takes);
                logger::log_event("owner_voice_saved", json!({ "ok": saved.is_ok(), "sentences": takes.len() }));
                self.owner_sess.stop();
                if saved.is_ok() {
                    self.owner_takes = Arc::new(takes);
                    self.owner_gate.new_card();
                    self.configure_front();
                }
                self.leave_enrolling("owner_voice_saved");
                let hint = match (&saved, checked) {
                    (Err(_), _) => "保存失败，请重试",
                    (_, true) => "已录好主人声音，只存在这台电脑",
                    _ => "已录好；缺少声纹模型，没能核对是不是同一个人",
                };
                self.owner_status(false, saved.is_ok(), hint, quality);
                self.publish_settings();
            }
            _ => {}
        }
    }

    /// Reads the user's evaluation recordings as they are and cleaned, and counts what a card understood.
    fn run_voice_ab(&mut self) {
        let dir = AppConfig::eval_recordings_dir();
        let mut wavs = eval_recordings::sounds(&dir);
        wavs.sort();
        wavs.drain(..wavs.len().saturating_sub(AB_CLIPS));
        let status = |active, done, total, rows, error: &str| VoiceAbStatusEvent {
            event: "voice_ab_status",
            active,
            done,
            total,
            rows,
            error: error.to_string(),
        };
        if wavs.is_empty() {
            let hint = "没有评测录音。请先打开「本机真声评测录音」，说几天口令再来比较";
            return self.ipc.broadcast_json(&status(false, 0, 0, Vec::new(), hint));
        }
        if self.ab_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let (front, asr, running) = (self.front.clone(), Arc::clone(&self.local_asr), Arc::clone(&self.ab_running));
        let (tx, bots, takes) = (self.bg_tx.clone(), self.sm.bots.clone(), Arc::clone(&self.owner_takes));
        std::thread::spawn(move || {
            let (host, catalog) = (HostCore::new(crate::plugins::registry()), SwitchCatalog::default());
            let mut rows: Vec<VoiceAbRow> = ["原声", "降噪", "只听主人"]
                .into_iter()
                .map(|name| VoiceAbRow { name, understood: 0, total: 0, ms: 0 })
                .collect();
            for (done, wav) in wavs.iter().enumerate() {
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(pcm) = load_wav_16k(&wav.to_string_lossy()) else {
                    continue;
                };
                let state = eval_recordings::read_note(wav).map_or(PALETTE.to_string(), |n| n.state);
                let ctx = ScreenContext { state: &state, catalog: &catalog, bots: &bots, choices: &[] };
                let versions = [Some(pcm.clone()), front.try_noise(&pcm), front.try_owner(&pcm, &takes)];
                for (row, sound) in rows.iter_mut().zip(versions) {
                    let Some(sound) = sound else {
                        continue;
                    };
                    let started = Instant::now();
                    let knows = |language| {
                        let request = AsrRequest { pcm_16k: &sound, hotwords: &[], context_hint: "", language };
                        let read = asr.lock().map_err(|_| String::new()).and_then(|mut a| a.transcribe(&request));
                        let verdict = read.map(|o| host.understand(&o.text, &ctx));
                        matches!(verdict, Ok(Verdict::Do(_) | Verdict::Reply(_) | Verdict::Hint(_)))
                    };
                    let known = knows(Spoken::Mandarin) || pcm.len() <= MAX_SECOND_SAMPLES && knows(Spoken::Cantonese);
                    row.understood += usize::from(known);
                    row.total += 1;
                    row.ms += started.elapsed().as_millis() as u64;
                }
                let _ = tx.send(BgEvent::VoiceAb(status(true, done + 1, wavs.len(), rows.clone(), "")));
            }
            rows.iter_mut().for_each(|r| r.ms /= r.total.max(1) as u64);
            running.store(false, Ordering::SeqCst);
            let _ = tx.send(BgEvent::VoiceAb(status(false, wavs.len(), wavs.len(), rows, "")));
        });
    }
}

/// The flag of a running comparison.
pub type Running = Arc<AtomicBool>;
