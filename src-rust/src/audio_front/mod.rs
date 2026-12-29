//! Optional helpers for a noisy home: noise removal, "only the owner" (VoxLock) and the owner's voice print.
//!
//! None of them is needed. A model is loaded in the background when a card opens, never in standby, and
//! unloaded after a while without use. Whatever is missing, damaged, failing or late is as good as switched
//! off, and the sentence is treated as if this module did not exist.
//! Nothing cleaned here ever reaches the wake word, the sentence cutter, the first reading or a send.
pub mod denoise_ffi;
pub mod models;
pub mod speaker_ffi;

use crate::logger;
use crate::sherpa_ffi::SherpaLib;
use denoise_ffi::{Cleaner, Denoiser};
use models::{Kind, Problem};
use serde_json::json;
use speaker_ffi::{mean, SpeakerModel, Voice};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// With more threads the recogniser, which runs right after it, gets slower.
const FOCUS_THREADS: i32 = 2;
/// A cleaning that takes longer is not waited for. The reading after it fits into what is left of 1.5 s.
pub const CLEAN_BUDGET: Duration = Duration::from_millis(1200);
/// Quieter sentences lose their consonants when noise is removed, so they are left alone.
pub const MIN_PEAK_RMS: f32 = 0.02;
/// Noise removal that takes this much off the loudest part has swallowed speech.
pub const MIN_KEPT: f32 = 0.80;
/// The owner's sample the library looks at.
const SAMPLE_MAX: usize = 16000 * 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The files are there; nothing is in memory.
    Available,
    Loading,
    Ready,
    Missing,
    Invalid,
    Failed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Loading => "loading",
            Self::Ready => "ready",
            Self::Missing => "missing",
            Self::Invalid => "invalid",
            Self::Failed => "failed",
        }
    }
}

impl From<Problem> for State {
    fn from(p: Problem) -> Self {
        match p {
            Problem::Missing => Self::Missing,
            Problem::Invalid => Self::Invalid,
        }
    }
}

/// What the settings ask for.
#[derive(Debug, Clone, Default)]
pub struct Wants {
    pub noise: bool,
    pub focus: bool,
    pub speaker: bool,
    /// The owner's enrolled sentences; empty when nobody has enrolled.
    pub takes: Arc<Vec<Vec<f32>>>,
}

/// What the owner's voice print says about a sentence. Never leaves this process and is never logged.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum OwnerCheck {
    /// Switched off, nobody enrolled, or no usable model: spoken sends work as without this feature.
    #[default]
    Off,
    /// It is on and works, but not for this sentence.
    Failed,
    Heard { voice: Voice, owner: Arc<Voice> },
}

/// A model and the settings it was loaded for.
struct Kept<T> {
    version: u64,
    model: T,
}

struct Slot<T> {
    model: Mutex<Option<Kept<T>>>,
    /// The last thing that went wrong or right while loading.
    state: Mutex<State>,
    /// Counts the changes that make a loaded model useless: switched off, or another owner.
    version: AtomicU64,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self { model: Mutex::new(None), state: Mutex::new(State::Available), version: AtomicU64::new(0) }
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl<T> Slot<T> {
    fn state(&self) -> State {
        *locked(&self.state)
    }

    fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    /// The model for the settings of `version`, loaded now if need be. `None` when it cannot be used, and when
    /// the settings changed meanwhile: a model that arrives too late is not kept.
    fn hold(&self, kind: Kind, version: u64, load: impl FnOnce() -> Result<T, State>) -> Option<MutexGuard<'_, Option<Kept<T>>>> {
        let mut model = locked(&self.model);
        self.drop_outdated(&mut model);
        if version != self.version() {
            return None;
        }
        if model.is_none() {
            *locked(&self.state) = State::Loading;
            let started = Instant::now();
            let state = match load() {
                Ok(m) => {
                    *model = Some(Kept { version, model: m });
                    State::Ready
                }
                Err(state) => state,
            };
            *locked(&self.state) = state;
            let ms = started.elapsed().as_millis() as u64;
            logger::log_event("voice_model", json!({ "model": kind.id(), "state": state.as_str(), "ms": ms }));
            self.drop_outdated(&mut model);
        }
        model.is_some().then_some(model)
    }

    fn drop_outdated(&self, model: &mut Option<Kept<T>>) {
        if model.as_ref().is_some_and(|m| m.version != self.version()) {
            *model = None;
            *locked(&self.state) = State::Available;
        }
    }

    /// Never waits: a model that is being loaded or used is dropped by whoever holds it (`drop_outdated`).
    fn retire(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
        self.tidy();
    }

    fn tidy(&self) {
        if let Ok(mut model) = self.model.try_lock() {
            self.drop_outdated(&mut model);
        }
    }

    /// Out of the memory until the next card, unless it is in use right now.
    fn unload(&self) {
        if let Ok(mut model) = self.model.try_lock() {
            if model.take().is_some() {
                *locked(&self.state) = State::Available;
            }
        }
    }
}

/// The model, and the owner's voice worked out with it.
type OwnerModel = (SpeakerModel, Option<Arc<Voice>>);

struct Shared {
    lib: Arc<SherpaLib>,
    models_dir: PathBuf,
    idle: Duration,
    wants: Mutex<Wants>,
    last_used: Mutex<Instant>,
    noise: Slot<Denoiser>,
    focus: Slot<Denoiser>,
    speaker: Slot<OwnerModel>,
    /// VoxLock was late once: this computer is too slow or too busy for it until it is loaded again.
    focus_late: AtomicBool,
    warming: AtomicBool,
}

/// Shared by the recogniser thread and the main loop.
#[derive(Clone)]
pub struct VoiceFront(Arc<Shared>);

pub fn peak_rms(pcm: &[f32]) -> f32 {
    pcm.chunks(512).map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt()).fold(0.0, f32::max)
}

/// Whether a cleaned sentence may be read at all.
pub fn is_intact(before: &[f32], after: &[f32]) -> bool {
    peak_rms(after) >= MIN_KEPT * peak_rms(before)
}

struct Asked {
    wants: Wants,
    noise: u64,
    focus: u64,
    speaker: u64,
}

impl VoiceFront {
    pub fn new(lib: Arc<SherpaLib>, models_dir: impl Into<PathBuf>, idle: Duration) -> Self {
        Self(Arc::new(Shared {
            lib,
            models_dir: models_dir.into(),
            idle,
            wants: Mutex::default(),
            last_used: Mutex::new(Instant::now()),
            noise: Slot::default(),
            focus: Slot::default(),
            speaker: Slot::default(),
            focus_late: AtomicBool::new(false),
            warming: AtomicBool::new(false),
        }))
    }

    /// The settings together with the versions that belong to them.
    fn asked(&self) -> Asked {
        let wants = locked(&self.0.wants);
        Asked {
            wants: wants.clone(),
            noise: self.0.noise.version(),
            focus: self.0.focus.version(),
            speaker: self.0.speaker.version(),
        }
    }

    /// Takes over changed settings or another enrolment. Models no longer wanted leave the memory, at once or
    /// when they are done. Called by the main loop, so it waits for nothing.
    pub fn configure(&self, new: Wants) {
        let mut wants = locked(&self.0.wants);
        let other_owner = !Arc::ptr_eq(&wants.takes, &new.takes);
        if !new.noise {
            self.0.noise.retire();
        }
        if !new.focus || other_owner {
            self.0.focus.retire();
        }
        if !new.speaker || other_owner {
            self.0.speaker.retire();
        }
        *wants = new;
    }

    /// For the settings: how a model stands, without loading it.
    pub fn state(&self, kind: Kind) -> State {
        let known = match kind {
            Kind::Denoiser => self.0.noise.state(),
            Kind::Speaker => self.0.speaker.state(),
            Kind::OwnerFocus => self.0.focus.state(),
        };
        match known {
            State::Loading | State::Ready | State::Failed => known,
            _ => match models::present(&self.0.models_dir, kind) {
                Ok(_) if known == State::Invalid => State::Invalid,
                Ok(_) => State::Available,
                Err(problem) => problem.into(),
            },
        }
    }

    fn hold_noise(&self, version: u64) -> Option<MutexGuard<'_, Option<Kept<Denoiser>>>> {
        self.0.noise.hold(Kind::Denoiser, version, || {
            let files = models::verified(&self.0.models_dir, Kind::Denoiser)?;
            Denoiser::new(Arc::clone(&self.0.lib), &Cleaner::Noise { model: &files[0] }, 1).map_err(failed)
        })
    }

    fn hold_focus(&self, version: u64, takes: &[Vec<f32>]) -> Option<MutexGuard<'_, Option<Kept<Denoiser>>>> {
        self.0.focus.hold(Kind::OwnerFocus, version, || {
            let files = models::verified(&self.0.models_dir, Kind::OwnerFocus)?;
            let mut sample = takes.concat();
            sample.truncate(SAMPLE_MAX);
            let what = Cleaner::OtherVoices { enroll: &files[0], chunk: &files[1], sample: &sample };
            let made = Denoiser::new(Arc::clone(&self.0.lib), &what, FOCUS_THREADS).map_err(failed);
            self.0.focus_late.store(false, Ordering::SeqCst);
            made
        })
    }

    fn hold_speaker(&self, version: u64, takes: &[Vec<f32>]) -> Option<MutexGuard<'_, Option<Kept<OwnerModel>>>> {
        self.0.speaker.hold(Kind::Speaker, version, || {
            let files = models::verified(&self.0.models_dir, Kind::Speaker)?;
            let mut model = SpeakerModel::new(Arc::clone(&self.0.lib), &files[0]).map_err(failed)?;
            let voices: Vec<Voice> = takes.iter().filter_map(|t| model.voice_of(t).ok()).collect();
            Ok((model, mean(&voices).map(Arc::new)))
        })
    }

    /// When a card opens: loads what the settings ask for, without anybody waiting for it.
    pub fn warm(&self) {
        *locked(&self.0.last_used) = Instant::now();
        let Asked { wants, noise, focus, speaker } = self.asked();
        let enrolled = !wants.takes.is_empty();
        if !(wants.noise || enrolled && (wants.focus || wants.speaker)) || self.0.warming.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            if wants.speaker && enrolled {
                drop(me.hold_speaker(speaker, &wants.takes));
            }
            if wants.noise {
                drop(me.hold_noise(noise));
            }
            if wants.focus && enrolled {
                drop(me.hold_focus(focus, &wants.takes));
            }
            me.0.warming.store(false, Ordering::SeqCst);
        });
    }

    pub fn is_warming(&self) -> bool {
        self.0.warming.load(Ordering::SeqCst)
    }

    pub fn unload_if_idle(&self) {
        self.0.noise.tidy();
        self.0.focus.tidy();
        self.0.speaker.tidy();
        if locked(&self.0.last_used).elapsed() < self.0.idle || self.0.warming.load(Ordering::SeqCst) {
            return;
        }
        self.0.noise.unload();
        self.0.focus.unload();
        self.0.speaker.unload();
    }

    /// One more try at a sentence nobody understood: with only the owner's voice in it, else with less noise.
    /// Returns within `CLEAN_BUDGET`; `None` leaves things as they were.
    pub fn rescue(&self, pcm: &[f32]) -> Option<(Vec<f32>, &'static str)> {
        let Asked { wants, noise, focus, .. } = self.asked();
        if peak_rms(pcm) < MIN_PEAK_RMS {
            return None;
        }
        *locked(&self.0.last_used) = Instant::now();
        let started = Instant::now();
        let by_owner = wants.focus && !wants.takes.is_empty() && self.0.focus.state() == State::Ready;
        if by_owner && !self.0.focus_late.load(Ordering::SeqCst) {
            match self.clean_within(Kind::OwnerFocus, focus, pcm, CLEAN_BUDGET) {
                Cleaned::Sound(sound) => return Some((sound, "owner_focus")),
                Cleaned::Late => {
                    self.0.focus_late.store(true, Ordering::SeqCst);
                    logger::log_event("owner_focus_late", json!({ "audio_ms": pcm.len() / 16 }));
                }
                Cleaned::Failed => {}
            }
        }
        if !wants.noise || self.0.noise.state() != State::Ready {
            return None;
        }
        match self.clean_within(Kind::Denoiser, noise, pcm, CLEAN_BUDGET.saturating_sub(started.elapsed())) {
            Cleaned::Sound(sound) if is_intact(pcm, &sound) => Some((sound, "denoiser")),
            _ => None,
        }
    }

    /// The native call cannot be stopped, so it runs aside and is abandoned when it is late.
    fn clean_within(&self, kind: Kind, version: u64, pcm: &[f32], budget: Duration) -> Cleaned {
        let (tx, rx) = mpsc::channel();
        let (me, sound) = (self.clone(), pcm.to_vec());
        std::thread::spawn(move || {
            let slot = if kind == Kind::OwnerFocus { &me.0.focus } else { &me.0.noise };
            // Taken: an abandoned call is still running, or the model is just leaving.
            let answer = match slot.model.try_lock() {
                Ok(mut held) => {
                    let answer = held.as_mut().filter(|m| m.version == version).map(|m| m.model.clean(&sound));
                    // Switched off meanwhile: nobody waited for it then, so it goes now.
                    slot.drop_outdated(&mut held);
                    answer
                }
                Err(_) => None,
            };
            let _ = tx.send(answer);
        });
        match rx.recv_timeout(budget) {
            Ok(Some(Ok(sound))) => Cleaned::Sound(sound),
            Ok(_) => Cleaned::Failed,
            Err(_) => Cleaned::Late,
        }
    }

    /// Whose voice said `pcm`, for a sentence that is about to send something. Waits for the model.
    pub fn owner_check(&self, pcm: &[f32]) -> OwnerCheck {
        let Asked { wants, speaker, .. } = self.asked();
        if !wants.speaker || wants.takes.is_empty() {
            return OwnerCheck::Off;
        }
        *locked(&self.0.last_used) = Instant::now();
        let Some(mut held) = self.hold_speaker(speaker, &wants.takes) else {
            // Another owner was enrolled this very moment: this sentence is nobody's.
            return if speaker == self.0.speaker.version() { OwnerCheck::Off } else { OwnerCheck::Failed };
        };
        match held.as_mut().map(|m| &mut m.model) {
            Some((model, Some(owner))) => match model.voice_of(pcm) {
                Ok(voice) => OwnerCheck::Heard { voice, owner: Arc::clone(owner) },
                Err(_) => OwnerCheck::Failed,
            },
            _ => OwnerCheck::Off,
        }
    }

    /// For the comparison on the user's own recordings: cleaned however long it takes and whatever is set.
    pub fn try_noise(&self, pcm: &[f32]) -> Option<Vec<f32>> {
        self.hold_noise(self.asked().noise)?.as_mut()?.model.clean(pcm).ok()
    }

    pub fn try_owner(&self, pcm: &[f32], takes: &[Vec<f32>]) -> Option<Vec<f32>> {
        if takes.is_empty() {
            return None;
        }
        self.hold_focus(self.asked().focus, takes)?.as_mut()?.model.clean(pcm).ok()
    }

    /// The voices of several recordings, whether or not the voice print is switched on. For enrolling.
    pub fn voices_of(&self, takes: &[Vec<f32>]) -> Option<Vec<Option<Voice>>> {
        *locked(&self.0.last_used) = Instant::now();
        let Asked { wants, speaker, .. } = self.asked();
        let mut held = self.hold_speaker(speaker, &wants.takes)?;
        let (model, _) = &mut held.as_mut()?.model;
        Some(takes.iter().map(|t| model.voice_of(t).ok()).collect())
    }
}

enum Cleaned {
    Sound(Vec<f32>),
    Late,
    Failed,
}

fn failed(why: String) -> State {
    logger::log_event("voice_model_failed", json!({ "why": why }));
    State::Failed
}
