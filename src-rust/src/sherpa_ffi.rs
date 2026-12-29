use libloading::{Library, Symbol};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOnlineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOnlineParaformerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOnlineZipformer2CtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOnlineNemoCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOnlineToneCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxKaldiModelConfig {
    model_dir: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOnlineModelConfig {
    transducer: SherpaOnnxOnlineTransducerModelConfig,
    paraformer: SherpaOnnxOnlineParaformerModelConfig,
    zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    tokens_buf: *const c_char,
    tokens_buf_size: i32,
    nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig,
    t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig,
    kaldi: SherpaOnnxKaldiModelConfig,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxKeywordSpotterConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOnlineModelConfig,
    max_active_paths: i32,
    num_trailing_blanks: i32,
    keywords_score: c_float,
    keywords_threshold: c_float,
    keywords_file: *const c_char,
    keywords_buf: *const c_char,
    keywords_buf_size: i32,
}

#[repr(C)]
struct SherpaOnnxKeywordResult {
    keyword: *const c_char,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    count: i32,
    timestamps: *mut c_float,
    start_time: c_float,
    json: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxSileroVadModelConfig {
    model: *const c_char,
    threshold: c_float,
    min_silence_duration: c_float,
    min_speech_duration: c_float,
    window_size: i32,
    max_speech_duration: c_float,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxTenVadModelConfig {
    model: *const c_char,
    threshold: c_float,
    min_silence_duration: c_float,
    min_speech_duration: c_float,
    window_size: i32,
    max_speech_duration: c_float,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxVadModelConfig {
    silero_vad: SherpaOnnxSileroVadModelConfig,
    sample_rate: i32,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    ten_vad: SherpaOnnxTenVadModelConfig,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SherpaOnnxOnlineCtcFstDecoderConfig {
    graph: *const c_char,
    max_active: i32,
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
struct SherpaOnnxOnlineRecognizerConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOnlineModelConfig,
    decoding_method: *const c_char,
    max_active_paths: i32,
    enable_endpoint: i32,
    rule1_min_trailing_silence: c_float,
    rule2_min_trailing_silence: c_float,
    rule3_min_utterance_length: c_float,
    hotwords_file: *const c_char,
    hotwords_score: c_float,
    ctc_fst_decoder_config: SherpaOnnxOnlineCtcFstDecoderConfig,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: c_float,
    hotwords_buf: *const c_char,
    hotwords_buf_size: i32,
    hr: SherpaOnnxHomophoneReplacerConfig,
}

#[repr(C)]
struct SherpaOnnxOnlineRecognizerResult {
    text: *const c_char,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    timestamps: *mut c_float,
    count: i32,
    json: *const c_char,
}

type FnCreateOnlineRec =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizerConfig) -> *const c_void;
type FnDestroyOnlineRec = unsafe extern "C" fn(*const c_void);
type FnCreateOnlineStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FnIsOnlineStreamReady = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type FnDecodeOnlineStream = unsafe extern "C" fn(*const c_void, *const c_void);
type FnGetOnlineStreamResult =
    unsafe extern "C" fn(*const c_void, *const c_void) -> *const SherpaOnnxOnlineRecognizerResult;
type FnDestroyOnlineRecResult = unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizerResult);
type FnResetOnlineStream = unsafe extern "C" fn(*const c_void, *const c_void);
type FnIsOnlineEndpoint = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;

#[repr(C)]
struct SherpaOnnxSpeechSegment {
    start: i64,
    samples: *mut c_float,
    n: i32,
}

type FnGetVersion = unsafe extern "C" fn() -> *const c_char;

type FnCreateKws = unsafe extern "C" fn(*const SherpaOnnxKeywordSpotterConfig) -> *const c_void;
type FnDestroyKws = unsafe extern "C" fn(*const c_void);
type FnCreateKwsStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FnDestroyOnlineStream = unsafe extern "C" fn(*const c_void);
type FnOnlineAcceptWave = unsafe extern "C" fn(*const c_void, i32, *const c_float, i32);
type FnIsKwsReady = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type FnDecodeKws = unsafe extern "C" fn(*const c_void, *const c_void);
type FnResetKws = unsafe extern "C" fn(*const c_void, *const c_void);
type FnGetKwsResult =
    unsafe extern "C" fn(*const c_void, *const c_void) -> *const SherpaOnnxKeywordResult;
type FnDestroyKwsResult = unsafe extern "C" fn(*const SherpaOnnxKeywordResult);

type FnCreateVad = unsafe extern "C" fn(*const SherpaOnnxVadModelConfig, c_float) -> *const c_void;
type FnDestroyVad = unsafe extern "C" fn(*const c_void);
type FnVadAccept = unsafe extern "C" fn(*const c_void, *const c_float, i32);
type FnVadEmpty = unsafe extern "C" fn(*const c_void) -> c_int;
type FnVadDetected = unsafe extern "C" fn(*const c_void) -> c_int;
type FnVadPop = unsafe extern "C" fn(*const c_void);
type FnVadClear = unsafe extern "C" fn(*const c_void);
type FnVadReset = unsafe extern "C" fn(*const c_void);
type FnVadFront = unsafe extern "C" fn(*const c_void) -> *const SherpaOnnxSpeechSegment;
type FnDestroySegment = unsafe extern "C" fn(*const SherpaOnnxSpeechSegment);

pub struct SherpaLib {
    _ort: Library,
    pub(crate) lib: Library,
}

impl SherpaLib {
    pub fn load(libs_dir: &str) -> Result<Self, String> {
        let dir = Path::new(libs_dir);
        let wide: Vec<u16> = libs_dir.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW(wide.as_ptr());
        }
        let ort_path = dir.join("onnxruntime.dll");
        let sherpa_path = dir.join("sherpa-onnx-c-api.dll");
        let ort = unsafe { Library::new(&ort_path) }
            .map_err(|e| format!("Failed to load {:?}: {}", ort_path, e))?;
        let lib = unsafe { Library::new(&sherpa_path) }
            .map_err(|e| format!("Failed to load {:?}: {}", sherpa_path, e))?;
        Ok(Self { _ort: ort, lib })
    }

    pub fn version(&self) -> String {
        unsafe {
            if let Ok(f) = self.lib.get::<FnGetVersion>(b"SherpaOnnxGetVersionStr\0") {
                let p = f();
                if !p.is_null() {
                    return CStr::from_ptr(p).to_string_lossy().into_owned();
                }
            }
        }
        "unknown".to_string()
    }
}

/// A function of the library, which stays loaded as long as `lib` is held.
pub fn symbol<F: Copy>(lib: &SherpaLib, name: &[u8]) -> Result<F, String> {
    let found: Symbol<F> = unsafe { lib.lib.get(name) }.map_err(|e| e.to_string())?;
    Ok(*found)
}

pub struct KeywordSpotter {
    lib: Arc<SherpaLib>,
    kws: *const c_void,
    stream: *const c_void,
}

unsafe impl Send for KeywordSpotter {}

impl KeywordSpotter {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        lib: Arc<SherpaLib>,
        encoder: &str,
        decoder: &str,
        joiner: &str,
        tokens: &str,
        keywords_file: &str,
        keywords_score: f32,
        keywords_threshold: f32,
        num_threads: i32,
    ) -> Result<Self, String> {
        let c_enc = CString::new(encoder).map_err(|e| e.to_string())?;
        let c_dec = CString::new(decoder).map_err(|e| e.to_string())?;
        let c_joi = CString::new(joiner).map_err(|e| e.to_string())?;
        let c_tok = CString::new(tokens).map_err(|e| e.to_string())?;
        let c_kw = CString::new(keywords_file).map_err(|e| e.to_string())?;
        let c_prov = CString::new("cpu").unwrap();

        let mut cfg: SherpaOnnxKeywordSpotterConfig = unsafe { std::mem::zeroed() };
        cfg.feat_config.sample_rate = 16000;
        cfg.feat_config.feature_dim = 80;
        cfg.model_config.transducer.encoder = c_enc.as_ptr();
        cfg.model_config.transducer.decoder = c_dec.as_ptr();
        cfg.model_config.transducer.joiner = c_joi.as_ptr();
        cfg.model_config.tokens = c_tok.as_ptr();
        cfg.model_config.num_threads = num_threads;
        cfg.model_config.provider = c_prov.as_ptr();
        cfg.model_config.debug = 0;
        cfg.max_active_paths = 8;
        cfg.num_trailing_blanks = 1;
        cfg.keywords_score = keywords_score;
        cfg.keywords_threshold = keywords_threshold;
        cfg.keywords_file = c_kw.as_ptr();

        let kws = unsafe {
            let create: Symbol<FnCreateKws> = lib
                .lib
                .get(b"SherpaOnnxCreateKeywordSpotter\0")
                .map_err(|e| e.to_string())?;
            create(&cfg)
        };
        if kws.is_null() {
            return Err(format!(
                "SherpaOnnxCreateKeywordSpotter returned null (keywords_file={})",
                keywords_file
            ));
        }
        let stream = unsafe {
            let create_st: Symbol<FnCreateKwsStream> = lib
                .lib
                .get(b"SherpaOnnxCreateKeywordStream\0")
                .map_err(|e| e.to_string())?;
            create_st(kws)
        };
        if stream.is_null() {
            unsafe {
                if let Ok(d) = lib.lib.get::<FnDestroyKws>(b"SherpaOnnxDestroyKeywordSpotter\0") {
                    d(kws);
                }
            }
            return Err("SherpaOnnxCreateKeywordStream returned null".to_string());
        }
        Ok(Self { lib, kws, stream })
    }

    /// Feed 16kHz mono float samples and return triggered keyword label (if any).
    pub fn accept_and_decode(&mut self, samples_16k: &[f32]) -> Option<String> {
        if samples_16k.is_empty() {
            return None;
        }
        unsafe {
            let accept: Symbol<FnOnlineAcceptWave> = self
                .lib
                .lib
                .get(b"SherpaOnnxOnlineStreamAcceptWaveform\0")
                .ok()?;
            let is_ready: Symbol<FnIsKwsReady> = self
                .lib
                .lib
                .get(b"SherpaOnnxIsKeywordStreamReady\0")
                .ok()?;
            let decode: Symbol<FnDecodeKws> = self
                .lib
                .lib
                .get(b"SherpaOnnxDecodeKeywordStream\0")
                .ok()?;
            let get_res: Symbol<FnGetKwsResult> = self
                .lib
                .lib
                .get(b"SherpaOnnxGetKeywordResult\0")
                .ok()?;
            let destroy_res: Symbol<FnDestroyKwsResult> = self
                .lib
                .lib
                .get(b"SherpaOnnxDestroyKeywordResult\0")
                .ok()?;
            let reset_fn: Symbol<FnResetKws> = self
                .lib
                .lib
                .get(b"SherpaOnnxResetKeywordStream\0")
                .ok()?;

            accept(
                self.stream,
                16000,
                samples_16k.as_ptr(),
                samples_16k.len() as i32,
            );
            let mut hit: Option<String> = None;
            while is_ready(self.kws, self.stream) != 0 {
                decode(self.kws, self.stream);
                let res = get_res(self.kws, self.stream);
                if !res.is_null() {
                    if !(*res).keyword.is_null() {
                        let kw = CStr::from_ptr((*res).keyword)
                            .to_string_lossy()
                            .trim()
                            .to_string();
                        if !kw.is_empty() {
                            hit = Some(kw);
                            reset_fn(self.kws, self.stream);
                        }
                    }
                    destroy_res(res);
                }
                if hit.is_some() {
                    break;
                }
            }
            hit
        }
    }

    /// Cleanly rebuild stream to eliminate long-idle state drift.
    pub fn reset_stream(&mut self) {
        unsafe {
            if !self.stream.is_null() {
                if let Ok(destroy_st) = self
                    .lib
                    .lib
                    .get::<FnDestroyOnlineStream>(b"SherpaOnnxDestroyOnlineStream\0")
                {
                    destroy_st(self.stream);
                }
                self.stream = ptr::null();
            }
            if let Ok(create_st) = self
                .lib
                .lib
                .get::<FnCreateKwsStream>(b"SherpaOnnxCreateKeywordStream\0")
            {
                self.stream = create_st(self.kws);
            }
        }
    }
}

impl Drop for KeywordSpotter {
    fn drop(&mut self) {
        unsafe {
            if !self.stream.is_null() {
                if let Ok(d) = self
                    .lib
                    .lib
                    .get::<FnDestroyOnlineStream>(b"SherpaOnnxDestroyOnlineStream\0")
                {
                    d(self.stream);
                }
                self.stream = ptr::null();
            }
            if !self.kws.is_null() {
                if let Ok(d) = self
                    .lib
                    .lib
                    .get::<FnDestroyKws>(b"SherpaOnnxDestroyKeywordSpotter\0")
                {
                    d(self.kws);
                }
                self.kws = ptr::null();
            }
        }
    }
}

pub struct SileroVad {
    lib: Arc<SherpaLib>,
    vad: *const c_void,
}

unsafe impl Send for SileroVad {}

impl SileroVad {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        lib: Arc<SherpaLib>,
        model_path: &str,
        threshold: f32,
        min_silence_duration: f32,
        min_speech_duration: f32,
        max_speech_duration: f32,
    ) -> Result<Self, String> {
        let c_model = CString::new(model_path).map_err(|e| e.to_string())?;
        let c_prov = CString::new("cpu").unwrap();
        let mut cfg: SherpaOnnxVadModelConfig = unsafe { std::mem::zeroed() };
        cfg.silero_vad.model = c_model.as_ptr();
        cfg.silero_vad.threshold = threshold;
        cfg.silero_vad.min_silence_duration = min_silence_duration;
        cfg.silero_vad.min_speech_duration = min_speech_duration;
        cfg.silero_vad.window_size = 512;
        cfg.silero_vad.max_speech_duration = max_speech_duration;
        cfg.sample_rate = 16000;
        cfg.num_threads = 1;
        cfg.provider = c_prov.as_ptr();
        cfg.debug = 0;

        let vad = unsafe {
            let create: Symbol<FnCreateVad> = lib
                .lib
                .get(b"SherpaOnnxCreateVoiceActivityDetector\0")
                .map_err(|e| e.to_string())?;
            create(&cfg, 30.0)
        };
        if vad.is_null() {
            return Err("SherpaOnnxCreateVoiceActivityDetector returned null".to_string());
        }
        Ok(Self { lib, vad })
    }

    pub fn accept_waveform(&mut self, samples: &[f32]) {
        unsafe {
            if let Ok(f) = self
                .lib
                .lib
                .get::<FnVadAccept>(b"SherpaOnnxVoiceActivityDetectorAcceptWaveform\0")
            {
                f(self.vad, samples.as_ptr(), samples.len() as i32);
            }
        }
    }

    pub fn is_speech_detected(&self) -> bool {
        unsafe {
            if let Ok(f) = self
                .lib
                .lib
                .get::<FnVadDetected>(b"SherpaOnnxVoiceActivityDetectorDetected\0")
            {
                return f(self.vad) != 0;
            }
        }
        false
    }

    pub fn reset(&mut self) {
        unsafe {
            if let Ok(f) = self
                .lib
                .lib
                .get::<FnVadReset>(b"SherpaOnnxVoiceActivityDetectorReset\0")
            {
                f(self.vad);
            }
            if let Ok(f) = self
                .lib
                .lib
                .get::<FnVadClear>(b"SherpaOnnxVoiceActivityDetectorClear\0")
            {
                f(self.vad);
            }
        }
    }

    pub fn drain_segments(&mut self) {
        unsafe {
            let empty_fn: Symbol<FnVadEmpty> = match self
                .lib
                .lib
                .get(b"SherpaOnnxVoiceActivityDetectorEmpty\0")
            {
                Ok(f) => f,
                Err(_) => return,
            };
            let front_fn: Symbol<FnVadFront> = match self
                .lib
                .lib
                .get(b"SherpaOnnxVoiceActivityDetectorFront\0")
            {
                Ok(f) => f,
                Err(_) => return,
            };
            let pop_fn: Symbol<FnVadPop> = match self
                .lib
                .lib
                .get(b"SherpaOnnxVoiceActivityDetectorPop\0")
            {
                Ok(f) => f,
                Err(_) => return,
            };
            let destroy_fn: Symbol<FnDestroySegment> =
                match self.lib.lib.get(b"SherpaOnnxDestroySpeechSegment\0") {
                    Ok(f) => f,
                    Err(_) => return,
                };

            while empty_fn(self.vad) == 0 {
                let seg = front_fn(self.vad);
                if !seg.is_null() {
                    destroy_fn(seg);
                }
                pop_fn(self.vad);
            }
        }
    }
}

impl Drop for SileroVad {
    fn drop(&mut self) {
        if !self.vad.is_null() {
            unsafe {
                if let Ok(destroy) = self
                    .lib
                    .lib
                    .get::<FnDestroyVad>(b"SherpaOnnxDestroyVoiceActivityDetector\0")
                {
                    destroy(self.vad);
                }
            }
            self.vad = ptr::null();
        }
    }
}

/// Official sherpa-onnx streaming Chinese Zipformer ASR (14M int8, ~25 MB on D:).
/// Runs ONLY during active interactive card states (0% CPU in Standby!).
pub struct StreamingAsr {
    lib: Arc<SherpaLib>,
    rec: *const c_void,
    stream: *const c_void,
}

unsafe impl Send for StreamingAsr {}

impl StreamingAsr {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        lib: Arc<SherpaLib>,
        encoder: &str,
        decoder: &str,
        joiner: &str,
        tokens: &str,
        num_threads: i32,
    ) -> Result<Self, String> {
        for p in [encoder, decoder, joiner, tokens] {
            let meta = std::fs::metadata(p)
                .map_err(|_| format!("Streaming ASR model file missing: {}", p))?;
            if meta.len() < 1024 {
                return Err(format!("Streaming ASR model file corrupt/empty: {}", p));
            }
        }
        let c_enc = CString::new(encoder).map_err(|e| e.to_string())?;
        let c_dec = CString::new(decoder).map_err(|e| e.to_string())?;
        let c_joi = CString::new(joiner).map_err(|e| e.to_string())?;
        let c_tok = CString::new(tokens).map_err(|e| e.to_string())?;
        let c_prov = CString::new("cpu").unwrap();
        let c_method = CString::new("greedy_search").unwrap();

        let mut cfg: SherpaOnnxOnlineRecognizerConfig = unsafe { std::mem::zeroed() };
        cfg.feat_config.sample_rate = 16000;
        cfg.feat_config.feature_dim = 80;
        cfg.model_config.transducer.encoder = c_enc.as_ptr();
        cfg.model_config.transducer.decoder = c_dec.as_ptr();
        cfg.model_config.transducer.joiner = c_joi.as_ptr();
        cfg.model_config.tokens = c_tok.as_ptr();
        cfg.model_config.num_threads = num_threads;
        cfg.model_config.provider = c_prov.as_ptr();
        cfg.model_config.debug = 0;
        cfg.decoding_method = c_method.as_ptr();
        cfg.max_active_paths = 4;
        cfg.enable_endpoint = 1;
        cfg.rule1_min_trailing_silence = 1.6;
        cfg.rule2_min_trailing_silence = 0.65;
        cfg.rule3_min_utterance_length = 12.0;

        let rec = unsafe {
            let create: Symbol<FnCreateOnlineRec> = lib
                .lib
                .get(b"SherpaOnnxCreateOnlineRecognizer\0")
                .map_err(|e| e.to_string())?;
            create(&cfg)
        };
        if rec.is_null() {
            return Err("SherpaOnnxCreateOnlineRecognizer returned null".to_string());
        }
        let stream = unsafe {
            let create_st: Symbol<FnCreateOnlineStream> = lib
                .lib
                .get(b"SherpaOnnxCreateOnlineStream\0")
                .map_err(|e| e.to_string())?;
            create_st(rec)
        };
        if stream.is_null() {
            unsafe {
                if let Ok(d) = lib
                    .lib
                    .get::<FnDestroyOnlineRec>(b"SherpaOnnxDestroyOnlineRecognizer\0")
                {
                    d(rec);
                }
            }
            return Err("SherpaOnnxCreateOnlineStream returned null".to_string());
        }
        Ok(Self { lib, rec, stream })
    }

    /// Feed 16kHz float samples and return `(current_text, is_endpoint)`.
    pub fn accept_and_decode(&mut self, samples_16k: &[f32]) -> (String, bool) {
        if samples_16k.is_empty() {
            return (String::new(), false);
        }
        unsafe {
            let accept: Symbol<FnOnlineAcceptWave> = match self
                .lib
                .lib
                .get(b"SherpaOnnxOnlineStreamAcceptWaveform\0")
            {
                Ok(f) => f,
                Err(_) => return (String::new(), false),
            };
            let is_ready: Symbol<FnIsOnlineStreamReady> =
                match self.lib.lib.get(b"SherpaOnnxIsOnlineStreamReady\0") {
                    Ok(f) => f,
                    Err(_) => return (String::new(), false),
                };
            let decode: Symbol<FnDecodeOnlineStream> =
                match self.lib.lib.get(b"SherpaOnnxDecodeOnlineStream\0") {
                    Ok(f) => f,
                    Err(_) => return (String::new(), false),
                };
            let get_res: Symbol<FnGetOnlineStreamResult> =
                match self.lib.lib.get(b"SherpaOnnxGetOnlineStreamResult\0") {
                    Ok(f) => f,
                    Err(_) => return (String::new(), false),
                };
            let destroy_res: Symbol<FnDestroyOnlineRecResult> = match self
                .lib
                .lib
                .get(b"SherpaOnnxDestroyOnlineRecognizerResult\0")
            {
                Ok(f) => f,
                Err(_) => return (String::new(), false),
            };
            let is_ep: Symbol<FnIsOnlineEndpoint> =
                match self.lib.lib.get(b"SherpaOnnxOnlineStreamIsEndpoint\0") {
                    Ok(f) => f,
                    Err(_) => return (String::new(), false),
                };
            let reset_fn: Symbol<FnResetOnlineStream> =
                match self.lib.lib.get(b"SherpaOnnxOnlineStreamReset\0") {
                    Ok(f) => f,
                    Err(_) => return (String::new(), false),
                };

            accept(
                self.stream,
                16000,
                samples_16k.as_ptr(),
                samples_16k.len() as i32,
            );
            while is_ready(self.rec, self.stream) != 0 {
                decode(self.rec, self.stream);
            }
            let res_ptr = get_res(self.rec, self.stream);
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
            let endpoint = is_ep(self.rec, self.stream) != 0;
            if endpoint {
                reset_fn(self.rec, self.stream);
            }
            (text, endpoint)
        }
    }

    /// Cleanly rebuild OnlineStream to flush ALL residual fbank/encoder frames (v6.0.1 Bug 2:
    /// prevents previous utterance tail syllables like "闭"/"个" bleeding into the next state!).
    pub fn reset(&mut self) {
        unsafe {
            if !self.stream.is_null() {
                if let Ok(destroy_st) = self
                    .lib
                    .lib
                    .get::<FnDestroyOnlineStream>(b"SherpaOnnxDestroyOnlineStream\0")
                {
                    destroy_st(self.stream);
                }
                self.stream = ptr::null();
            }
            if let Ok(create_st) = self
                .lib
                .lib
                .get::<FnCreateOnlineStream>(b"SherpaOnnxCreateOnlineStream\0")
            {
                self.stream = create_st(self.rec);
            }
        }
    }
}

impl Drop for StreamingAsr {
    fn drop(&mut self) {
        unsafe {
            if !self.stream.is_null() {
                if let Ok(d) = self
                    .lib
                    .lib
                    .get::<FnDestroyOnlineStream>(b"SherpaOnnxDestroyOnlineStream\0")
                {
                    d(self.stream);
                }
                self.stream = ptr::null();
            }
            if !self.rec.is_null() {
                if let Ok(d) = self
                    .lib
                    .lib
                    .get::<FnDestroyOnlineRec>(b"SherpaOnnxDestroyOnlineRecognizer\0")
                {
                    d(self.rec);
                }
                self.rec = ptr::null();
            }
        }
    }
}
