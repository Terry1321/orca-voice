//! Layer 2: whole-sentence speech recognition behind one trait (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §三).
//! Every complete sentence the microphone layer cuts goes through exactly one `AsrRouter`.
pub mod bench;
pub mod cloud;
pub mod local;
mod offline_ffi;
pub mod worker;

use crate::config::AppConfig;
use crate::logger;
use crate::sherpa_ffi::SherpaLib;
use cloud::CloudAsr;
use local::LocalAsr;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// A cloud answer later than this is dropped and the local text, which is already there, is used.
pub const CLOUD_DEADLINE: Duration = Duration::from_millis(2500);

pub struct AsrRequest<'a> {
    pub pcm_16k: &'a [f32],
    /// Names that may occur: bots, bookmarks, contacts. Only providers that can use them do.
    pub hotwords: &'a [String],
    pub context_hint: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsrOutput {
    pub text: String,
    pub provider: &'static str,
    pub elapsed_ms: u64,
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
}

impl AsrRouter {
    pub fn new(local: Arc<Mutex<LocalAsr>>, cfg: &AppConfig) -> Self {
        Self { local, cloud: CloudAsr::from_config(cfg) }
    }

    pub fn warm(&self) {
        if let Ok(mut local) = self.local.lock() {
            let _ = local.ensure_loaded();
        }
    }

    /// Takes over changed settings for the next sentence.
    pub fn reconfigure(&mut self, cfg: &AppConfig) {
        if let Ok(mut local) = self.local.lock() {
            local.reconfigure(cfg);
        }
        self.cloud = CloudAsr::from_config(cfg);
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
        let Some(cloud) = &self.cloud else {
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
