//! FFI of the sherpa-onnx speaker embedding extractor: a sentence as a direction that belongs to a voice.
use crate::sherpa_ffi::{symbol, SherpaLib};
use std::ffi::CString;
use std::os::raw::{c_char, c_float, c_void};
use std::path::Path;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpeakerConfig {
    pub model: *const c_char,
    pub num_threads: i32,
    pub debug: i32,
    pub provider: *const c_char,
}

type FnCreate = unsafe extern "C" fn(*const SpeakerConfig) -> *const c_void;
type FnDestroy = unsafe extern "C" fn(*const c_void);
type FnDim = unsafe extern "C" fn(*const c_void) -> i32;
type FnCreateStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FnDestroyStream = unsafe extern "C" fn(*const c_void);
type FnAccept = unsafe extern "C" fn(*const c_void, i32, *const c_float, i32);
type FnFinished = unsafe extern "C" fn(*const c_void);
type FnReady = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;
type FnCompute = unsafe extern "C" fn(*const c_void, *const c_void) -> *const c_float;
type FnFree = unsafe extern "C" fn(*const c_float);

/// Length one, so two of them are compared by their product alone.
pub type Voice = Vec<f32>;

pub fn unit(mut v: Voice) -> Option<Voice> {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !len.is_finite() || len <= f32::EPSILON {
        return None;
    }
    v.iter_mut().for_each(|x| *x /= len);
    Some(v)
}

/// The middle of several voices.
pub fn mean(voices: &[Voice]) -> Option<Voice> {
    let mut sum = vec![0.0; voices.first()?.len()];
    for v in voices {
        if v.len() != sum.len() {
            return None;
        }
        sum.iter_mut().zip(v).for_each(|(s, x)| *s += x);
    }
    unit(sum)
}

/// 1 for the same direction, about 0 for strangers.
pub fn likeness(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() { -1.0 } else { a.iter().zip(b).map(|(x, y)| x * y).sum() }
}

pub struct SpeakerModel {
    lib: Arc<SherpaLib>,
    ptr: *const c_void,
    dim: usize,
}

unsafe impl Send for SpeakerModel {}

impl SpeakerModel {
    /// The file must have been checked (`models::verified`).
    pub fn new(lib: Arc<SherpaLib>, model: &Path) -> Result<Self, String> {
        let c = |s: &str| CString::new(s).map_err(|e| e.to_string());
        let (name, provider) = (c(&model.to_string_lossy())?, c("cpu")?);
        let cfg = SpeakerConfig { model: name.as_ptr(), num_threads: 1, debug: 0, provider: provider.as_ptr() };
        let create: FnCreate = symbol(&lib, b"SherpaOnnxCreateSpeakerEmbeddingExtractor\0")?;
        let dim: FnDim = symbol(&lib, b"SherpaOnnxSpeakerEmbeddingExtractorDim\0")?;
        let ptr = unsafe { create(&cfg) };
        if ptr.is_null() {
            return Err("speaker_model_not_created".to_string());
        }
        let size = unsafe { dim(ptr) };
        let made = Self { lib, ptr, dim: size.max(0) as usize };
        if made.dim == 0 { Err("speaker_model_no_dimension".to_string()) } else { Ok(made) }
    }

    /// Always from the sound as it was recorded: cleaning it first makes voices more alike.
    pub fn voice_of(&mut self, pcm: &[f32]) -> Result<Voice, String> {
        let create: FnCreateStream = symbol(&self.lib, b"SherpaOnnxSpeakerEmbeddingExtractorCreateStream\0")?;
        let destroy: FnDestroyStream = symbol(&self.lib, b"SherpaOnnxDestroyOnlineStream\0")?;
        let accept: FnAccept = symbol(&self.lib, b"SherpaOnnxOnlineStreamAcceptWaveform\0")?;
        let finished: FnFinished = symbol(&self.lib, b"SherpaOnnxOnlineStreamInputFinished\0")?;
        let ready: FnReady = symbol(&self.lib, b"SherpaOnnxSpeakerEmbeddingExtractorIsReady\0")?;
        let compute: FnCompute = symbol(&self.lib, b"SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding\0")?;
        let free: FnFree = symbol(&self.lib, b"SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding\0")?;
        unsafe {
            let stream = create(self.ptr);
            if stream.is_null() {
                return Err("speaker_no_stream".to_string());
            }
            accept(stream, 16000, pcm.as_ptr(), pcm.len() as i32);
            finished(stream);
            let found = if ready(self.ptr, stream) != 0 { compute(self.ptr, stream) } else { std::ptr::null() };
            let voice = (!found.is_null()).then(|| std::slice::from_raw_parts(found, self.dim).to_vec());
            if !found.is_null() {
                free(found);
            }
            destroy(stream);
            voice.and_then(unit).ok_or_else(|| "speaker_too_short".to_string())
        }
    }
}

impl Drop for SpeakerModel {
    fn drop(&mut self) {
        if let Ok(destroy) = symbol::<FnDestroy>(&self.lib, b"SherpaOnnxDestroySpeakerEmbeddingExtractor\0") {
            unsafe { destroy(self.ptr) };
        }
    }
}
