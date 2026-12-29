//! FFI of the sherpa-onnx offline (whole sentence) recogniser. The struct layout must match the shipped DLL.
use super::language::Spoken;
use super::Token;
use crate::sherpa_ffi::{symbol, SherpaLib};
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_void};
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
type FnSetConfig = unsafe extern "C" fn(*const c_void, *const SherpaOnnxOfflineRecognizerConfig);
type FnAcceptWaveformOffline = unsafe extern "C" fn(*const c_void, i32, *const c_float, i32);
type FnDecodeOfflineStream = unsafe extern "C" fn(*const c_void, *const c_void);
type FnGetOfflineStreamResult =
    unsafe extern "C" fn(*const c_void) -> *const SherpaOnnxOfflineRecognizerResult;
type FnDestroyOfflineRecResult = unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerResult);

/// Which offline network the model file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFamily {
    SenseVoice,
    Paraformer,
}

/// Swapping the model is a matter of configuration only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineModel {
    pub family: ModelFamily,
    pub model: String,
    pub tokens: String,
}

/// Hands the C configuration of `model` to `call`; its strings live only that long.
fn with_config<T>(
    model: &OfflineModel,
    num_threads: i32,
    language: Spoken,
    call: impl FnOnce(&SherpaOnnxOfflineRecognizerConfig) -> T,
) -> Result<T, String> {
    let c = |s: &str| CString::new(s).map_err(|e| e.to_string());
    let (c_model, c_tokens) = (c(&model.model)?, c(&model.tokens)?);
    // Never "auto": with it the model writes short commands as Japanese kana or English.
    let (c_lang, c_prov, c_method) = (c(language.code())?, c("cpu")?, c("greedy_search")?);
    let mut cfg: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
    cfg.feat_config.sample_rate = 16000;
    cfg.feat_config.feature_dim = 80;
    match model.family {
        ModelFamily::SenseVoice => {
            cfg.model_config.sense_voice.model = c_model.as_ptr();
            cfg.model_config.sense_voice.language = c_lang.as_ptr();
            cfg.model_config.sense_voice.use_itn = 1;
        }
        ModelFamily::Paraformer => cfg.model_config.paraformer.model = c_model.as_ptr(),
    }
    cfg.model_config.tokens = c_tokens.as_ptr();
    cfg.model_config.num_threads = num_threads.max(1);
    cfg.model_config.provider = c_prov.as_ptr();
    cfg.decoding_method = c_method.as_ptr();
    cfg.max_active_paths = 4;
    Ok(call(&cfg))
}

/// Sentences that can be read after the first change of language, before the model must be loaded again.
const STREAMS: usize = 512;

/// One model in memory that reads Mandarin and Cantonese.
///
/// The language belongs to the recogniser, and changing it costs microseconds. But the change also resets
/// how the library computes features for streams made afterwards, which costs accuracy in both languages.
/// So the streams for later sentences are made just before the first change.
pub struct OfflineRecognizer {
    lib: Arc<SherpaLib>,
    model: OfflineModel,
    num_threads: i32,
    rec: *const c_void,
    language: Spoken,
    /// `None` until the language has been changed once.
    streams: Option<Vec<*const c_void>>,
}

unsafe impl Send for OfflineRecognizer {}

impl OfflineRecognizer {
    pub fn new(lib: Arc<SherpaLib>, model: &OfflineModel, num_threads: i32) -> Result<Self, String> {
        for p in [&model.model, &model.tokens] {
            let len = std::fs::metadata(p).map_err(|_| format!("ASR model file missing: {p}"))?.len();
            if len < 1024 {
                return Err(format!("ASR model file empty/corrupt: {p}"));
            }
        }
        let create: FnCreateOfflineRec = symbol(&lib, b"SherpaOnnxCreateOfflineRecognizer\0")?;
        let language = Spoken::Mandarin;
        let rec = with_config(model, num_threads, language, |cfg| unsafe { create(cfg) })?;
        if rec.is_null() {
            return Err("SherpaOnnxCreateOfflineRecognizer returned null".to_string());
        }
        Ok(Self { lib, model: model.clone(), num_threads, rec, language, streams: None })
    }

    /// Only SenseVoice can be told the language.
    pub fn speaks(&self, language: Spoken) -> bool {
        language == Spoken::Mandarin || self.model.family == ModelFamily::SenseVoice
    }

    /// Sentences left before the model has to be loaded again; `None` for no limit.
    pub fn sentences_left(&self) -> Option<usize> {
        self.streams.as_ref().map(Vec::len)
    }

    fn new_stream(&self) -> Result<*const c_void, String> {
        let create: FnCreateOfflineStream = symbol(&self.lib, b"SherpaOnnxCreateOfflineStream\0")?;
        let stream = unsafe { create(self.rec) };
        if stream.is_null() { Err("SherpaOnnxCreateOfflineStream returned null".to_string()) } else { Ok(stream) }
    }

    fn set_language(&mut self, language: Spoken) -> Result<(), String> {
        if language == self.language || !self.speaks(language) {
            return Ok(());
        }
        if self.streams.is_none() {
            let streams = (0..STREAMS).map(|_| self.new_stream()).collect::<Result<_, _>>()?;
            self.streams = Some(streams);
        }
        let set: FnSetConfig = symbol(&self.lib, b"SherpaOnnxOfflineRecognizerSetConfig\0")?;
        with_config(&self.model, self.num_threads, language, |cfg| unsafe { set(self.rec, cfg) })?;
        self.language = language;
        Ok(())
    }

    /// The text, and when each piece of it began, counted from the first sample.
    pub fn transcribe(&mut self, samples_16k: &[f32], language: Spoken) -> Result<(String, Vec<Token>), String> {
        if samples_16k.len() < 800 {
            return Ok(Default::default());
        }
        let accept: FnAcceptWaveformOffline = symbol(&self.lib, b"SherpaOnnxAcceptWaveformOffline\0")?;
        let decode: FnDecodeOfflineStream = symbol(&self.lib, b"SherpaOnnxDecodeOfflineStream\0")?;
        let get_res: FnGetOfflineStreamResult = symbol(&self.lib, b"SherpaOnnxGetOfflineStreamResult\0")?;
        let destroy_res: FnDestroyOfflineRecResult =
            symbol(&self.lib, b"SherpaOnnxDestroyOfflineRecognizerResult\0")?;
        let destroy_stream: FnDestroyOfflineStream = symbol(&self.lib, b"SherpaOnnxDestroyOfflineStream\0")?;
        self.set_language(language)?;
        let stream = match &mut self.streams {
            Some(streams) => streams.pop().ok_or("no_streams_left")?,
            None => self.new_stream()?,
        };
        unsafe {
            accept(stream, 16000, samples_16k.as_ptr(), samples_16k.len() as i32);
            decode(self.rec, stream);
            let result = get_res(stream);
            let (mut text, mut tokens) = (String::new(), Vec::new());
            if !result.is_null() {
                if !(*result).text.is_null() {
                    text = CStr::from_ptr((*result).text).to_string_lossy().trim().to_string();
                }
                let (times, names) = ((*result).timestamps, (*result).tokens_arr);
                if !times.is_null() && !names.is_null() {
                    for i in 0..(*result).count.max(0) as usize {
                        let name = *names.add(i);
                        let text = if name.is_null() { String::new() } else { CStr::from_ptr(name).to_string_lossy().trim().to_string() };
                        tokens.push(Token { text, at_ms: (*times.add(i) * 1000.0) as i32 });
                    }
                }
                destroy_res(result);
            }
            destroy_stream(stream);
            Ok((text, tokens))
        }
    }
}

impl Drop for OfflineRecognizer {
    fn drop(&mut self) {
        if let Ok(destroy) = symbol::<FnDestroyOfflineStream>(&self.lib, b"SherpaOnnxDestroyOfflineStream\0") {
            self.streams.take().into_iter().flatten().for_each(|s| unsafe { destroy(s) });
        }
        if let Ok(destroy) = symbol::<FnDestroyOfflineRec>(&self.lib, b"SherpaOnnxDestroyOfflineRecognizer\0") {
            unsafe { destroy(self.rec) };
        }
        self.rec = ptr::null();
    }
}
