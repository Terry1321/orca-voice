//! Offline provider: SenseVoiceSmall by default, any other configured sherpa-onnx offline model instead.
use super::language::{is_foreign, Spoken};
use super::offline_ffi::{ModelFamily, OfflineModel, OfflineRecognizer};
use super::{AsrMode, AsrOutput, AsrProvider, AsrRequest, Token};
use crate::config::AppConfig;
use crate::logger;
use crate::sherpa_ffi::SherpaLib;
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

const THREADS: i32 = 4;
/// A one-syllable command is shorter than the network's receptive field; silence around it helps.
const PAD_SAMPLES: usize = 16000 / 5;
/// With fewer left the model is loaded again on the next wake (see `OfflineRecognizer`).
const ENOUGH_SENTENCES: usize = 128;
const TARGET_PEAK: f32 = 0.5;
const MAX_GAIN: f32 = 30.0;

/// Loaded on wake, unloaded after a while in standby.
pub struct LocalAsr {
    lib: Arc<SherpaLib>,
    models: Vec<OfflineModel>,
    idle_unload: Duration,
    engine: Option<(OfflineRecognizer, &'static str)>,
    last_used: Instant,
}

/// The configured order: the chosen model first, SenseVoiceSmall as the safety net.
fn candidates(cfg: &AppConfig) -> Vec<OfflineModel> {
    let sensevoice = OfflineModel {
        family: ModelFamily::SenseVoice,
        model: cfg.sensevoice_model.clone(),
        tokens: cfg.sensevoice_tokens.clone(),
    };
    let paraformer = OfflineModel {
        family: ModelFamily::Paraformer,
        model: cfg.paraformer_model.clone(),
        tokens: cfg.paraformer_tokens.clone(),
    };
    let wanted = AsrMode::parse(&cfg.asr_mode) != AsrMode::LocalSenseVoice && !paraformer.model.trim().is_empty();
    if wanted { vec![paraformer, sensevoice] } else { vec![sensevoice] }
}

/// Louder for the network, with the silence it needs around short words.
fn prepare(pcm: &[f32]) -> Vec<f32> {
    let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let gain = if peak > 0.0 { (TARGET_PEAK / peak).clamp(1.0, MAX_GAIN) } else { 1.0 };
    let mut out = vec![0.0; PAD_SAMPLES];
    out.extend(pcm.iter().map(|s| s * gain));
    out.resize(out.len() + PAD_SAMPLES, 0.0);
    out
}

impl LocalAsr {
    pub fn new(lib: Arc<SherpaLib>, cfg: &AppConfig) -> Self {
        Self {
            lib,
            models: candidates(cfg),
            idle_unload: Duration::from_secs(cfg.sensevoice_idle_unload_sec.max(15)),
            engine: None,
            last_used: Instant::now(),
        }
    }

    /// Takes over changed settings; the engine is only dropped when its model changed.
    pub fn reconfigure(&mut self, cfg: &AppConfig) {
        let models = candidates(cfg);
        if models != self.models {
            self.models = models;
            self.engine = None;
        }
    }

    pub fn ensure_loaded(&mut self) -> Result<(), String> {
        self.last_used = Instant::now();
        if self.engine.is_some() {
            return Ok(());
        }
        let started = Instant::now();
        let mut problem = "no_local_model".to_string();
        for model in &self.models {
            let name = match model.family {
                ModelFamily::SenseVoice => "local_sensevoice",
                ModelFamily::Paraformer => "local_paraformer",
            };
            match OfflineRecognizer::new(Arc::clone(&self.lib), model, THREADS) {
                Ok(engine) => {
                    let load_ms = started.elapsed().as_millis() as u64;
                    logger::log_event("local_asr_loaded", json!({ "provider": name, "load_ms": load_ms }));
                    self.engine = Some((engine, name));
                    return Ok(());
                }
                Err(e) => {
                    logger::log_event("local_asr_load_failed", json!({ "provider": name, "error": e }));
                    problem = e;
                }
            }
        }
        Err(problem)
    }

    fn sentences_left(&self) -> Option<usize> {
        self.engine.as_ref().and_then(|(engine, _)| engine.sentences_left())
    }

    fn reload(&mut self) -> Result<(), String> {
        self.engine = None;
        self.ensure_loaded()
    }

    /// On wake: ready for a whole session, however many sentences it has.
    pub fn warm(&mut self) -> Result<(), String> {
        if self.sentences_left().is_some_and(|n| n < ENOUGH_SENTENCES) {
            self.engine = None;
        }
        self.ensure_loaded()
    }

    /// Whether the loaded model can read Cantonese too.
    pub fn speaks_cantonese(&self) -> bool {
        self.engine.as_ref().is_some_and(|(engine, _)| engine.speaks(Spoken::Cantonese))
    }

    pub fn unload_if_idle(&mut self) {
        if self.engine.is_some() && self.last_used.elapsed() >= self.idle_unload {
            self.engine = None;
            logger::log_event("local_asr_unloaded", json!({}));
        }
    }
}

impl AsrProvider for LocalAsr {
    fn name(&self) -> &'static str {
        self.engine.as_ref().map_or("local", |(_, name)| name)
    }

    fn transcribe(&mut self, request: &AsrRequest) -> Result<AsrOutput, String> {
        self.ensure_loaded()?;
        if self.sentences_left() == Some(0) {
            self.reload()?;
        }
        let started = Instant::now();
        let (engine, provider) = self.engine.as_mut().ok_or("local_asr_not_loaded")?;
        let provider = *provider;
        let (text, tokens) = engine.transcribe(&prepare(request.pcm_16k), request.language)?;
        let (text, tokens) = if is_foreign(&text) { Default::default() } else { (text, tokens) };
        let pad = (PAD_SAMPLES / 16) as i32;
        let tokens = tokens.into_iter().map(|t| Token { at_ms: t.at_ms - pad, ..t }).collect();
        self.last_used = Instant::now();
        Ok(AsrOutput { text, provider, elapsed_ms: started.elapsed().as_millis() as u64, tokens, ..Default::default() })
    }
}
