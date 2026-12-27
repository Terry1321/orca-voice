use crate::logger;
use crate::sherpa_ffi::SherpaLib;
use libloading::Symbol;
use serde_json::json;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_void};
use std::ptr;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineParaformerModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineNemoEncDecCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineWhisperModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    task: *const c_char,
    tail_paddings: i32,
    enable_token_timestamps: i32,
    enable_segment_timestamps: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineTdnnModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineSenseVoiceModelConfig {
    model: *const c_char,
    language: *const c_char,
    use_itn: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineMoonshineModelConfig {
    preprocessor: *const c_char,
    encoder: *const c_char,
    uncached_decoder: *const c_char,
    cached_decoder: *const c_char,
    merged_decoder: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineFireRedAsrModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineDolphinModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineZipformerCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineCanaryModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    src_lang: *const c_char,
    tgt_lang: *const c_char,
    use_pnc: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineWenetCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineOmnilingualAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineMedAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineFunAsrNanoModelConfig {
    encoder_adaptor: *const c_char,
    llm: *const c_char,
    embedding: *const c_char,
    tokenizer: *const c_char,
    system_prompt: *const c_char,
    user_prompt: *const c_char,
    max_new_tokens: i32,
    temperature: c_float,
    top_p: c_float,
    seed: i32,
    language: *const c_char,
    itn: i32,
    hotwords: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineFireRedAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineQwen3AsrModelConfig {
    conv_frontend: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    tokenizer: *const c_char,
    max_total_len: i32,
    max_new_tokens: i32,
    temperature: c_float,
    top_p: c_float,
    seed: i32,
    hotwords: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineCohereTranscribeModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    use_punct: i32,
    use_itn: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineW2vBertCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxKaldiModelConfig {
    model_dir: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineModelConfig {
    transducer: SherpaOnnxOfflineTransducerModelConfig,
    paraformer: SherpaOnnxOfflineParaformerModelConfig,
    nemo_ctc: SherpaOnnxOfflineNemoEncDecCtcModelConfig,
    whisper: SherpaOnnxOfflineWhisperModelConfig,
    tdnn: SherpaOnnxOfflineTdnnModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    telespeech_ctc: *const c_char,
    sense_voice: SherpaOnnxOfflineSenseVoiceModelConfig,
    moonshine: SherpaOnnxOfflineMoonshineModelConfig,
    fire_red_asr: SherpaOnnxOfflineFireRedAsrModelConfig,
    dolphin: SherpaOnnxOfflineDolphinModelConfig,
    zipformer_ctc: SherpaOnnxOfflineZipformerCtcModelConfig,
    canary: SherpaOnnxOfflineCanaryModelConfig,
    wenet_ctc: SherpaOnnxOfflineWenetCtcModelConfig,
    omnilingual: SherpaOnnxOfflineOmnilingualAsrCtcModelConfig,
    medasr: SherpaOnnxOfflineMedAsrCtcModelConfig,
    funasr_nano: SherpaOnnxOfflineFunAsrNanoModelConfig,
    fire_red_asr_ctc: SherpaOnnxOfflineFireRedAsrCtcModelConfig,
    qwen3_asr: SherpaOnnxOfflineQwen3AsrModelConfig,
    cohere_transcribe: SherpaOnnxOfflineCohereTranscribeModelConfig,
    w2v_bert_ctc: SherpaOnnxOfflineW2vBertCtcModelConfig,
    kaldi: SherpaOnnxKaldiModelConfig,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineLmConfig {
    model: *const c_char,
    scale: c_float,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxHomophoneReplacerConfig {
    dict_dir: *const c_char,
    lexicon: *const c_char,
    rule_fsts: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineCtcFstDecoderConfig {
    graph: *const c_char,
    max_active: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOfflineRecognizerConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOfflineModelConfig,
    lm_config: SherpaOnnxOfflineLmConfig,
    decoding_method: *const c_char,
    max_active_paths: i32,
    hotwords_file: *const c_char,
    hotwords_score: c_float,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: c_float,
    hr: SherpaOnnxHomophoneReplacerConfig,
    ctc_fst_decoder_config: SherpaOnnxOfflineCtcFstDecoderConfig,
}

#[repr(C)]
struct SherpaOnnxOfflineRecognizerResult {
    text: *const c_char,
    timestamps: *mut c_float,
    count: i32,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    json: *const c_char,
    lang: *const c_char,
    emotion: *const c_char,
    event: *const c_char,
    durations: *mut c_float,
    ys_log_probs: *mut c_float,
    segment_timestamps: *const c_float,
    segment_durations: *const c_float,
    segment_texts: *const c_char,
    segment_texts_arr: *const *const c_char,
    segment_count: i32,
}

type FnCreateOfflineRec =
    unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerConfig) -> *const c_void;
type FnDestroyOfflineRec = unsafe extern "C" fn(*const c_void);
type FnCreateOfflineStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FnDestroyOfflineStream = unsafe extern "C" fn(*const c_void);
type FnAcceptWaveformOffline = unsafe extern "C" fn(*const c_void, i32, *const c_float, i32);
type FnDecodeOfflineStream = unsafe extern "C" fn(*const c_void, *const c_void);
type FnGetOfflineStreamResult =
    unsafe extern "C" fn(*const c_void) -> *const SherpaOnnxOfflineRecognizerResult;
type FnDestroyOfflineRecResult = unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerResult);

/// Offline SenseVoiceSmall recognizer used ONLY when WeType fails to appear (P0-3 fallback).
pub struct OfflineSenseVoiceAsr {
    lib: Arc<SherpaLib>,
    rec: *const c_void,
}

unsafe impl Send for OfflineSenseVoiceAsr {}

impl OfflineSenseVoiceAsr {
    pub fn new(
        lib: Arc<SherpaLib>,
        model_path: &str,
        tokens_path: &str,
        num_threads: i32,
    ) -> Result<Self, String> {
        for p in [model_path, tokens_path] {
            let meta = std::fs::metadata(p)
                .map_err(|_| format!("SenseVoice model file missing: {}", p))?;
            if meta.len() < 1024 {
                return Err(format!("SenseVoice model file empty/corrupt: {}", p));
            }
        }
        let c_model = CString::new(model_path).map_err(|e| e.to_string())?;
        let c_tokens = CString::new(tokens_path).map_err(|e| e.to_string())?;
        let c_lang = CString::new("zh").unwrap();
        let c_prov = CString::new("cpu").unwrap();
        let c_method = CString::new("greedy_search").unwrap();

        let mut cfg: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        cfg.feat_config.sample_rate = 16000;
        cfg.feat_config.feature_dim = 80;
        cfg.model_config.sense_voice.model = c_model.as_ptr();
        cfg.model_config.sense_voice.language = c_lang.as_ptr();
        cfg.model_config.sense_voice.use_itn = 1;
        cfg.model_config.tokens = c_tokens.as_ptr();
        cfg.model_config.num_threads = num_threads.max(1);
        cfg.model_config.provider = c_prov.as_ptr();
        cfg.model_config.debug = 0;
        cfg.decoding_method = c_method.as_ptr();
        cfg.max_active_paths = 4;

        let rec = unsafe {
            let create: Symbol<FnCreateOfflineRec> = lib
                .lib
                .get(b"SherpaOnnxCreateOfflineRecognizer\0")
                .map_err(|e| e.to_string())?;
            create(&cfg)
        };
        if rec.is_null() {
            return Err("SherpaOnnxCreateOfflineRecognizer(SenseVoice) returned null".to_string());
        }
        Ok(Self { lib, rec })
    }

    pub fn transcribe(&self, samples_16k: &[f32]) -> Result<String, String> {
        if samples_16k.len() < 800 {
            return Ok(String::new());
        }
        unsafe {
            let create_st: Symbol<FnCreateOfflineStream> = self
                .lib
                .lib
                .get(b"SherpaOnnxCreateOfflineStream\0")
                .map_err(|e| e.to_string())?;
            let destroy_st: Symbol<FnDestroyOfflineStream> = self
                .lib
                .lib
                .get(b"SherpaOnnxDestroyOfflineStream\0")
                .map_err(|e| e.to_string())?;
            let accept: Symbol<FnAcceptWaveformOffline> = self
                .lib
                .lib
                .get(b"SherpaOnnxAcceptWaveformOffline\0")
                .map_err(|e| e.to_string())?;
            let decode: Symbol<FnDecodeOfflineStream> = self
                .lib
                .lib
                .get(b"SherpaOnnxDecodeOfflineStream\0")
                .map_err(|e| e.to_string())?;
            let get_res: Symbol<FnGetOfflineStreamResult> = self
                .lib
                .lib
                .get(b"SherpaOnnxGetOfflineStreamResult\0")
                .map_err(|e| e.to_string())?;
            let destroy_res: Symbol<FnDestroyOfflineRecResult> = self
                .lib
                .lib
                .get(b"SherpaOnnxDestroyOfflineRecognizerResult\0")
                .map_err(|e| e.to_string())?;

            let stream = create_st(self.rec);
            if stream.is_null() {
                return Err("SherpaOnnxCreateOfflineStream returned null".to_string());
            }
            accept(stream, 16000, samples_16k.as_ptr(), samples_16k.len() as i32);
            decode(self.rec, stream);
            let res_ptr = get_res(stream);
            let mut text = String::new();
            if !res_ptr.is_null() {
                if !(*res_ptr).text.is_null() {
                    text = CStr::from_ptr((*res_ptr).text)
                        .to_string_lossy()
                        .trim()
                        .to_string();
                }
                destroy_res(res_ptr);
            }
            destroy_st(stream);
            Ok(text)
        }
    }
}

impl Drop for OfflineSenseVoiceAsr {
    fn drop(&mut self) {
        if !self.rec.is_null() {
            unsafe {
                if let Ok(d) = self
                    .lib
                    .lib
                    .get::<FnDestroyOfflineRec>(b"SherpaOnnxDestroyOfflineRecognizer\0")
                {
                    d(self.rec);
                }
            }
            self.rec = ptr::null();
        }
    }
}

/// Lazy on-demand SenseVoiceSmall manager:
/// - 0 MB standby memory (never loaded at boot!).
/// - Loads on first WeType fallback, unloads automatically after `idle_unload_sec` (60s) in Standby.
pub struct LazySenseVoiceManager {
    lib: Arc<SherpaLib>,
    model_path: String,
    tokens_path: String,
    idle_unload_sec: u64,
    engine: Option<OfflineSenseVoiceAsr>,
    last_used: Option<Instant>,
}

impl LazySenseVoiceManager {
    pub fn new(
        lib: Arc<SherpaLib>,
        model_path: String,
        tokens_path: String,
        idle_unload_sec: u64,
    ) -> Self {
        Self {
            lib,
            model_path,
            tokens_path,
            idle_unload_sec: idle_unload_sec.max(15),
            engine: None,
            last_used: None,
        }
    }

    #[allow(dead_code)]
    pub fn is_loaded(&self) -> bool {
        self.engine.is_some()
    }

    pub fn ensure_loaded(&mut self) -> Result<(), String> {
        let t0 = Instant::now();
        if self.engine.is_none() {
            let eng = OfflineSenseVoiceAsr::new(
                Arc::clone(&self.lib),
                &self.model_path,
                &self.tokens_path,
                4,
            )?;
            logger::log_event(
                "sensevoice_lifecycle",
                json!({ "action": "lazy_loaded", "load_ms": t0.elapsed().as_millis() as u64 }),
            );
            self.engine = Some(eng);
        }
        self.last_used = Some(Instant::now());
        Ok(())
    }

    pub fn transcribe(&mut self, samples_16k: &[f32]) -> Result<String, String> {
        self.ensure_loaded()?;
        let dec_t0 = Instant::now();
        let text = self
            .engine
            .as_ref()
            .ok_or_else(|| "SenseVoice not loaded".to_string())?
            .transcribe(samples_16k)?;
        logger::log_event(
            "sensevoice_transcribe",
            json!({
                "audio_ms": (samples_16k.len() as u64 * 1000) / 16000,
                "decode_ms": dec_t0.elapsed().as_millis() as u64,
                "len": text.chars().count(),
            }),
        );
        Ok(text)
    }

    pub fn maybe_unload_if_idle(&mut self, in_standby: bool) -> bool {
        if !in_standby || self.engine.is_none() {
            return false;
        }
        if let Some(lu) = self.last_used {
            if lu.elapsed() >= Duration::from_secs(self.idle_unload_sec) {
                self.engine = None;
                self.last_used = None;
                logger::log_event(
                    "sensevoice_lifecycle",
                    json!({ "action": "idle_unloaded", "idle_sec": self.idle_unload_sec }),
                );
                return true;
            }
        }
        false
    }
}
