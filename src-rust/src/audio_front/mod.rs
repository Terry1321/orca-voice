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
use std::sync::atomic::{AtomicBool, Ordering};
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

struct Slot<T> {
    model: Mutex<Option<T>>,
    /// The last thing that went wrong or right while loading.
    state: Mutex<State>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self { model: Mutex::new(None), state: Mutex::new(State::Available) }
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl<T> Slot<T> {
    fn state(&self) -> State {
        *locked(&self.state)
    }

    /// The model, loaded now if need be. `None` when it cannot be used.
    fn hold(&self, kind: Kind, load: impl FnOnce() -> Result<T, State>) -> Option<MutexGuard<'_, Option<T>>> {
        let mut model = locked(&self.model);
        if model.is_none() {
            *locked(&self.state) = State::Loading;
            let started = Instant::now();
            let state = match load() {
                Ok(m) => {
                    *model = Some(m);
                    State::Ready
                }
                Err(state) => state,
            };
            *locked(&self.state) = state;
            let ms = started.elapsed().as_millis() as u64;
            logger::log_event("voice_model", json!({ "model": kind.id(), "state": state.as_str(), "ms": ms }));
        }
        model.is_some().then_some(model)
    }

    fn drop_model(&self) {
        *locked(&self.model) = None;
        *locked(&self.state) = State::Available;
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

    fn wants(&self) -> Wants {
        locked(&self.0.wants).clone()
    }

    /// Takes over changed settings or another enrolment. Models no longer wanted leave the memory.
    pub fn configure(&self, wants: Wants) {
        let old = std::mem::replace(&mut *locked(&self.0.wants), wants.clone());
        let other_owner = !Arc::ptr_eq(&old.takes, &wants.takes);
        if !wants.noise {
            self.0.noise.drop_model();
        }
        if !wants.focus || other_owner {
            self.0.focus.drop_model();
        }
        if !wants.speaker || other_owner {
            self.0.speaker.drop_model();
        }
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

    fn hold_noise(&self) -> Option<MutexGuard<'_, Option<Denoiser>>> {
        self.0.noise.hold(Kind::Denoiser, || {
            let files = models::verified(&self.0.models_dir, Kind::Denoiser)?;
            Denoiser::new(Arc::clone(&self.0.lib), &Cleaner::Noise { model: &files[0] }, 1).map_err(failed)
        })
    }

    fn hold_focus(&self, takes: &[Vec<f32>]) -> Option<MutexGuard<'_, Option<Denoiser>>> {
        self.0.focus.hold(Kind::OwnerFocus, || {
            let files = models::verified(&self.0.models_dir, Kind::OwnerFocus)?;
            let mut sample = takes.concat();
            sample.truncate(SAMPLE_MAX);
            let what = Cleaner::OtherVoices { enroll: &files[0], chunk: &files[1], sample: &sample };
            let made = Denoiser::new(Arc::clone(&self.0.lib), &what, FOCUS_THREADS).map_err(failed);
            self.0.focus_late.store(false, Ordering::SeqCst);
            made
        })
    }

    fn hold_speaker(&self, takes: &[Vec<f32>]) -> Option<MutexGuard<'_, Option<OwnerModel>>> {
        self.0.speaker.hold(Kind::Speaker, || {
            let files = models::verified(&self.0.models_dir, Kind::Speaker)?;
            let mut model = SpeakerModel::new(Arc::clone(&self.0.lib), &files[0]).map_err(failed)?;
            let voices: Vec<Voice> = takes.iter().filter_map(|t| model.voice_of(t).ok()).collect();
            Ok((model, mean(&voices).map(Arc::new)))
        })
    }

    /// When a card opens: loads what the settings ask for, without anybody waiting for it.
    pub fn warm(&self) {
        *locked(&self.0.last_used) = Instant::now();
        let wants = self.wants();
        let enrolled = !wants.takes.is_empty();
        if !(wants.noise || enrolled && (wants.focus || wants.speaker)) || self.0.warming.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            if wants.speaker && enrolled {
                drop(me.hold_speaker(&wants.takes));
            }
            if wants.noise {
                drop(me.hold_noise());
            }
            if wants.focus && enrolled {
                drop(me.hold_focus(&wants.takes));
            }
            me.0.warming.store(false, Ordering::SeqCst);
        });
    }

    pub fn is_warming(&self) -> bool {
        self.0.warming.load(Ordering::SeqCst)
    }

    pub fn unload_if_idle(&self) {
        if locked(&self.0.last_used).elapsed() < self.0.idle || self.0.warming.load(Ordering::SeqCst) {
            return;
        }
        if self.0.noise.state() == State::Ready {
            self.0.noise.drop_model();
        }
        if self.0.focus.state() == State::Ready {
            self.0.focus.drop_model();
        }
        if self.0.speaker.state() == State::Ready {
            self.0.speaker.drop_model();
        }
    }

    /// One more try at a sentence nobody understood: with only the owner's voice in it, else with less noise.
    /// Returns within `CLEAN_BUDGET`; `None` leaves things as they were.
    pub fn rescue(&self, pcm: &[f32]) -> Option<(Vec<f32>, &'static str)> {
        let wants = self.wants();
        if peak_rms(pcm) < MIN_PEAK_RMS {
            return None;
        }
        *locked(&self.0.last_used) = Instant::now();
        let started = Instant::now();
        let focus = wants.focus && !wants.takes.is_empty() && self.0.focus.state() == State::Ready;
        if focus && !self.0.focus_late.load(Ordering::SeqCst) {
            match self.clean_within(Kind::OwnerFocus, pcm, CLEAN_BUDGET) {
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
        match self.clean_within(Kind::Denoiser, pcm, CLEAN_BUDGET.saturating_sub(started.elapsed())) {
            Cleaned::Sound(sound) if is_intact(pcm, &sound) => Some((sound, "denoiser")),
            _ => None,
        }
    }

    /// The native call cannot be stopped, so it runs aside and is abandoned when it is late.
    fn clean_within(&self, kind: Kind, pcm: &[f32], budget: Duration) -> Cleaned {
        let (tx, rx) = mpsc::channel();
        let (me, sound) = (self.clone(), pcm.to_vec());
        std::thread::spawn(move || {
            let slot = if kind == Kind::OwnerFocus { &me.0.focus } else { &me.0.noise };
            // Taken: an abandoned call is still running, or the model is just leaving.
            let answer = match slot.model.try_lock() {
                Ok(mut held) => held.as_mut().map(|m| m.clean(&sound)),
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
        let wants = self.wants();
        if !wants.speaker || wants.takes.is_empty() {
            return OwnerCheck::Off;
        }
        *locked(&self.0.last_used) = Instant::now();
        let Some(mut held) = self.hold_speaker(&wants.takes) else {
            return OwnerCheck::Off;
        };
        match held.as_mut() {
            Some((model, Some(owner))) => match model.voice_of(pcm) {
                Ok(voice) => OwnerCheck::Heard { voice, owner: Arc::clone(owner) },
                Err(_) => OwnerCheck::Failed,
            },
            _ => OwnerCheck::Off,
        }
    }

    /// For the comparison on the user's own recordings: cleaned however long it takes and whatever is set.
    pub fn try_noise(&self, pcm: &[f32]) -> Option<Vec<f32>> {
        self.hold_noise()?.as_mut()?.clean(pcm).ok()
    }

    pub fn try_owner(&self, pcm: &[f32], takes: &[Vec<f32>]) -> Option<Vec<f32>> {
        if takes.is_empty() {
            return None;
        }
        self.hold_focus(takes)?.as_mut()?.clean(pcm).ok()
    }

    /// The voices of several recordings, whether or not the voice print is switched on. For enrolling.
    pub fn voices_of(&self, takes: &[Vec<f32>]) -> Option<Vec<Option<Voice>>> {
        *locked(&self.0.last_used) = Instant::now();
        let mut held = self.hold_speaker(&self.wants().takes)?;
        let (model, _) = held.as_mut()?;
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
