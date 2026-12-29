//! Layer 2: whole-sentence speech recognition behind one trait (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §三).
//! Every complete sentence the microphone layer cuts goes through exactly one `AsrRouter`.
pub mod alone;
pub mod bench;
pub mod cloud;
pub mod language;
pub mod local;
mod offline_ffi;
pub mod worker;

use crate::audio_front::{OwnerCheck, VoiceFront};
use crate::config::AppConfig;
use crate::logger;
use crate::sherpa_ffi::SherpaLib;
use alone::{AloneCheck, Around};
use cloud::CloudAsr;
use language::{Spoken, MAX_SECOND_SAMPLES};
use local::LocalAsr;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// A cloud answer later than this is dropped and the local text, which is already there, is used.
pub const CLOUD_DEADLINE: Duration = Duration::from_millis(2500);

#[derive(Clone, Copy)]
pub struct AsrRequest<'a> {
    pub pcm_16k: &'a [f32],
    /// Names that may occur: bots, bookmarks, contacts. Only providers that can use them do.
    pub hotwords: &'a [String],
    pub context_hint: &'a str,
    pub language: Spoken,
}

/// One recognised character or word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    /// When it began, counted from the first sample of the sentence.
    pub at_ms: i32,
}

/// What else a sentence needs, once its Mandarin reading is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    No,
    /// It means nothing here: a short one is read as Cantonese too.
    Meaningless,
    /// It would send something: always read twice, however long, and nobody else may be talking in it.
    Sends,
}

/// What the card makes of a reading. The recogniser itself knows no commands.
pub trait Meaning {
    fn again(&self, first: &str) -> Again;
    /// Neither reading means anything, and the settings allow one more try with less noise.
    fn needs_rescue(&self, first: &str, second: Option<&str>) -> bool;
    /// It sends, but a single syllable stands in front, where a refusal would.
    fn has_short_opener(&self, text: &str) -> bool;
}

/// A third reading, of cleaned sound. It may only ever lead to harmless commands (`host::hearing`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rescued {
    pub text: String,
    pub by: &'static str,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AsrOutput {
    pub text: String,
    pub provider: &'static str,
    pub elapsed_ms: u64,
    /// The same sound read as Cantonese, when that was asked for (`host::hearing`).
    pub second: Option<Result<String, String>>,
    pub tokens: Vec<Token>,
    /// What the sound holds besides the words of a sending sentence (`AsrRouter::around`). `None`: nothing in it
    /// sends.
    pub around: Option<Around>,
    /// Whose voice it is, for a sentence that may send.
    pub owner: OwnerCheck,
    pub rescued: Option<Rescued>,
}

pub trait AsrProvider: Send {
    fn name(&self) -> &'static str;
    fn transcribe(&mut self, request: &AsrRequest) -> Result<AsrOutput, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsrMode {
    /// The configured local model; nothing leaves the computer.
    Auto,
    /// Cloud first, local when it is late, broken or not configured.
    CloudFirst,
    /// SenseVoiceSmall whatever other local model is configured.
    LocalSenseVoice,
}

impl AsrMode {
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "cloud_first" => Self::CloudFirst,
            "local_sensevoice" => Self::LocalSenseVoice,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::CloudFirst => "cloud_first",
            Self::LocalSenseVoice => "local_sensevoice",
        }
    }
}

/// Chooses the provider for each sentence.
pub struct AsrRouter {
    local: Arc<Mutex<LocalAsr>>,
    cloud: Option<CloudAsr>,
    alone: AloneCheck,
    front: VoiceFront,
}

impl AsrRouter {
    pub fn new(lib: Arc<SherpaLib>, local: Arc<Mutex<LocalAsr>>, front: VoiceFront, cfg: &AppConfig) -> Result<Self, String> {
        Ok(Self { front, local, cloud: CloudAsr::from_config(cfg), alone: AloneCheck::new(lib, &cfg.silero_vad_model)? })
    }

    pub fn warm(&self) {
        if let Ok(mut local) = self.local.lock() {
            let _ = local.warm();
        }
    }

    /// Takes over changed settings for the next sentence.
    pub fn reconfigure(&mut self, cfg: &AppConfig) {
        if let Ok(mut local) = self.local.lock() {
            local.reconfigure(cfg);
        }
        self.cloud = CloudAsr::from_config(cfg);
    }

    fn hears_cantonese(&self) -> bool {
        self.local.lock().is_ok_and(|mut l| l.ensure_loaded().is_ok() && l.speaks_cantonese())
    }

    /// Reads the sentence as Mandarin, and once more as Cantonese if the card wants that.
    pub fn read(&mut self, request: &AsrRequest, card: &dyn Meaning) -> Result<AsrOutput, String> {
        let mut first = self.transcribe(request)?;
        let again = card.again(&first.text);
        let twice = match again {
            Again::No => false,
            Again::Meaningless => request.pcm_16k.len() <= MAX_SECOND_SAMPLES,
            Again::Sends => true,
        };
        let second = (twice && self.hears_cantonese())
            .then(|| self.transcribe_local(&AsrRequest { language: Spoken::Cantonese, ..*request }));
        first.elapsed_ms += second.as_ref().and_then(|s| s.as_ref().ok()).map_or(0, |o| o.elapsed_ms);
        first.around = match (again, &second) {
            (Again::Sends, _) => Some(self.around(request, &first, card)),
            (_, Some(Ok(second))) if card.again(&second.text) == Again::Sends => {
                Some(self.around(&AsrRequest { language: Spoken::Cantonese, ..*request }, second, card))
            }
            _ => None,
        };
        first.second = second.map(|s| s.map(|o| o.text));
        if first.around == Some(Around::Nothing) {
            first.owner = self.front.owner_check(request.pcm_16k);
        }
        let short = request.pcm_16k.len() <= MAX_SECOND_SAMPLES;
        let heard = first.second.as_ref().and_then(|s| s.as_deref().ok());
        if again == Again::Meaningless && short && card.needs_rescue(&first.text, heard) {
            first.rescued = self.rescue(request);
        }
        Ok(first)
    }

    fn rescue(&mut self, request: &AsrRequest) -> Option<Rescued> {
        let started = Instant::now();
        let (sound, by) = self.front.rescue(request.pcm_16k)?;
        let read = self.transcribe_local(&AsrRequest { pcm_16k: &sound, ..*request }).ok()?;
        let ms = started.elapsed().as_millis() as u64;
        logger::log_event("rescue_reading", json!({ "by": by, "ms": ms, "empty": read.text.is_empty() }));
        Some(Rescued { text: read.text, by })
    }

    /// What the sound holds besides the words of `read`, before they may send. Looks at it that do not share the
    /// weakness of a second language: every voice in it is explained by a character, no noise is loud enough to
    /// have covered one (`alone`), and read a little slower, which gives a swallowed 「不」 or 「吗」 more room, it
    /// still sends. In a quiet room it is enough that nothing more is read then.
    fn around(&mut self, request: &AsrRequest, read: &AsrOutput, card: &dyn Meaning) -> Around {
        let of_cloud = read.provider == cloud::PROVIDER;
        // The cloud says nothing about times, so the local reading has to agree and lends its own.
        let local = if of_cloud { self.transcribe_local(request).ok() } else { None };
        let timed = local.as_ref().unwrap_or(read);
        if of_cloud && bench::comparable(&timed.text) != bench::comparable(&read.text) {
            return Around::Voice;
        }
        let characters = timed.tokens.len();
        if let Some(extra) = self.alone.extra(request.pcm_16k, &timed.tokens, &timed.text) {
            logger::log_event("other_voice", json!({ "where": format!("{extra:?}"), "characters": characters }));
            return Around::Voice;
        }
        if let Some(noise) = alone::noisy(request.pcm_16k, &timed.tokens) {
            logger::log_event("send_in_noise", json!({ "where": format!("{noise:?}"), "characters": characters }));
            return Around::Noise;
        }
        if card.has_short_opener(&timed.text) {
            logger::log_event("send_after_opener", json!({ "characters": characters }));
            return Around::Opener;
        }
        let quiet = alone::is_quiet_around(request.pcm_16k, &timed.tokens);
        let slower = alone::slower(request.pcm_16k);
        let length = |text: &str| bench::comparable(text).chars().count();
        let same = self.transcribe_local(&AsrRequest { pcm_16k: &slower, ..*request }).is_ok_and(|slow| {
            length(&slow.text) <= length(&timed.text) && (quiet || card.again(&slow.text) == Again::Sends)
        });
        if same {
            return Around::Nothing;
        }
        logger::log_event("send_reading_unsteady", json!({ "characters": characters }));
        Around::Voice
    }

    fn transcribe_local(&self, request: &AsrRequest) -> Result<AsrOutput, String> {
        self.local.lock().map_err(|_| "local_asr_poisoned".to_string())?.transcribe(request)
    }
}

impl AsrProvider for AsrRouter {
    fn name(&self) -> &'static str {
        "router"
    }

    /// With the cloud switched on both run at once, so falling back costs no extra time.
    fn transcribe(&mut self, request: &AsrRequest) -> Result<AsrOutput, String> {
        // The second reading is a check on the first one; it never leaves the computer.
        let cloud = self.cloud.as_ref().filter(|_| request.language == Spoken::Mandarin);
        let Some(cloud) = cloud else {
            return self.transcribe_local(request);
        };
        let job = cloud.prepare(request);
        cloud_or(move || job.run(), || self.transcribe_local(request))
    }
}

/// Requests that may be under way at once; the next sentence is then read on this computer only.
pub const MAX_CLOUD_REQUESTS: usize = 2;
static CLOUD_REQUESTS: AtomicUsize = AtomicUsize::new(0);

struct CloudSlot;

impl CloudSlot {
    fn take() -> Option<Self> {
        let mut held = CLOUD_REQUESTS.load(Ordering::SeqCst);
        while held < MAX_CLOUD_REQUESTS {
            match CLOUD_REQUESTS.compare_exchange_weak(held, held + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return Some(Self),
                Err(now) => held = now,
            }
        }
        None
    }
}

impl Drop for CloudSlot {
    fn drop(&mut self) {
        CLOUD_REQUESTS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The cloud text if it arrives in time and is not empty, else the local one.
pub fn cloud_or(
    cloud: impl FnOnce() -> Result<AsrOutput, String> + Send + 'static,
    local: impl FnOnce() -> Result<AsrOutput, String>,
) -> Result<AsrOutput, String> {
    let started = Instant::now();
    let Some(slot) = CloudSlot::take() else {
        logger::log_event("cloud_asr_fallback", json!({ "reason": "busy" }));
        return local();
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let answer = cloud();
        drop(slot);
        let _ = tx.send(answer);
    });
    let local = local();
    let left = CLOUD_DEADLINE.saturating_sub(started.elapsed());
    let problem = match rx.recv_timeout(left) {
        Ok(Ok(out)) if !out.text.trim().is_empty() => return Ok(out),
        Ok(Ok(_)) => "empty".to_string(),
        Ok(Err(e)) => e,
        Err(_) => "deadline".to_string(),
    };
    logger::log_event("cloud_asr_fallback", json!({ "reason": problem }));
    local
}

pub fn shared_local(lib: Arc<SherpaLib>, cfg: &AppConfig) -> Arc<Mutex<LocalAsr>> {
    Arc::new(Mutex::new(LocalAsr::new(lib, cfg)))
}
