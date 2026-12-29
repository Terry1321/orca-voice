//! FFI of the sherpa-onnx offline speech denoiser: GTCRN against noise, VoxLock to keep one known voice.
//! Checked field by field against c-api.h of the shipped v2.0.4; the layout test holds the offsets.
use crate::sherpa_ffi::{symbol, SherpaLib};
use std::ffi::CString;
use std::os::raw::{c_char, c_float, c_void};
use std::path::Path;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GtcrnConfig {
    pub model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DpdfNetConfig {
    pub model: *const c_char,
    pub attenuation_limit_db: c_float,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VoxLockConfig {
    pub enroll_model: *const c_char,
    pub chunk_model: *const c_char,
    pub voice_sample: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DenoiserConfig {
    pub gtcrn: GtcrnConfig,
    pub num_threads: i32,
    pub debug: i32,
    pub provider: *const c_char,
    pub dpdfnet: DpdfNetConfig,
    pub voxlock: VoxLockConfig,
}

#[repr(C)]
pub struct DenoisedAudio {
    pub samples: *const c_float,
    pub n: i32,
    pub sample_rate: i32,
}

type FnCreate = unsafe extern "C" fn(*const DenoiserConfig) -> *const c_void;
type FnDestroy = unsafe extern "C" fn(*const c_void);
type FnRun = unsafe extern "C" fn(*const c_void, *const c_float, i32, i32) -> *const DenoisedAudio;
type FnDestroyAudio = unsafe extern "C" fn(*const DenoisedAudio);
type FnSetVoice = unsafe extern "C" fn(*const c_void, *const c_float, i32, i32) -> i32;

const RATE: i32 = 16000;

/// What is taken out of the sound.
pub enum Cleaner<'a> {
    Noise { model: &'a Path },
    /// Everyone but the voice in `sample`, of which the library needs three seconds.
    OtherVoices { enroll: &'a Path, chunk: &'a Path, sample: &'a [f32] },
}

pub struct Denoiser {
    lib: Arc<SherpaLib>,
    ptr: *const c_void,
}

unsafe impl Send for Denoiser {}

impl Denoiser {
    /// The files must have been checked (`models::verified`).
    pub fn new(lib: Arc<SherpaLib>, what: &Cleaner, threads: i32) -> Result<Self, String> {
        let c = |p: &Path| CString::new(p.to_string_lossy().as_ref()).map_err(|e| e.to_string());
        let provider = CString::new("cpu").map_err(|e| e.to_string())?;
        let mut cfg: DenoiserConfig = unsafe { std::mem::zeroed() };
        cfg.num_threads = threads.max(1);
        cfg.provider = provider.as_ptr();
        // Both strings live until the call below is over.
        let names = match what {
            Cleaner::Noise { model } => [c(model)?, CString::default()],
            Cleaner::OtherVoices { enroll, chunk, .. } => [c(enroll)?, c(chunk)?],
        };
        match what {
            Cleaner::Noise { .. } => cfg.gtcrn.model = names[0].as_ptr(),
            Cleaner::OtherVoices { .. } => {
                cfg.voxlock.enroll_model = names[0].as_ptr();
                cfg.voxlock.chunk_model = names[1].as_ptr();
            }
        }
        let create: FnCreate = symbol(&lib, b"SherpaOnnxCreateOfflineSpeechDenoiser\0")?;
        let ptr = unsafe { create(&cfg) };
        if ptr.is_null() {
            return Err("denoiser_not_created".to_string());
        }
        let made = Self { lib, ptr };
        if let Cleaner::OtherVoices { sample, .. } = what {
            let set: FnSetVoice = symbol(&made.lib, b"SherpaOnnxOfflineSpeechDenoiserSetVoiceSample\0")?;
            // Non-zero: too short, or no voice in it. Without a voice it would let everybody through.
            if unsafe { set(made.ptr, sample.as_ptr(), sample.len() as i32, RATE) } != 0 {
                return Err("voice_sample_refused".to_string());
            }
        }
        Ok(made)
    }

    /// 16 kHz in, 16 kHz out.
    pub fn clean(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String> {
        let run: FnRun = symbol(&self.lib, b"SherpaOnnxOfflineSpeechDenoiserRun\0")?;
        let free: FnDestroyAudio = symbol(&self.lib, b"SherpaOnnxDestroyDenoisedAudio\0")?;
        unsafe {
            let out = run(self.ptr, pcm.as_ptr(), pcm.len() as i32, RATE);
            if out.is_null() {
                return Err("denoiser_no_output".to_string());
            }
            let (samples, n, rate) = ((*out).samples, (*out).n, (*out).sample_rate);
            let sound = if samples.is_null() || n <= 0 { Vec::new() } else { std::slice::from_raw_parts(samples, n as usize).to_vec() };
            free(out);
            if rate != RATE || sound.is_empty() {
                return Err("denoiser_bad_output".to_string());
            }
            Ok(sound)
        }
    }
}

impl Drop for Denoiser {
    fn drop(&mut self) {
        if let Ok(destroy) = symbol::<FnDestroy>(&self.lib, b"SherpaOnnxDestroyOfflineSpeechDenoiser\0") {
            unsafe { destroy(self.ptr) };
        }
    }
}
