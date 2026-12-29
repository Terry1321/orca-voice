//! Which optional sound models exist, and whether the files on disk are exactly the published ones.
//! The library ends the whole process on a damaged model file, so nothing is handed to it unchecked.
use serde::Deserialize;
use std::fs::File;
use std::io::Read;
use std::os::raw::c_void;
use std::path::{Path, PathBuf};

/// Shared with `scripts/fetch-models.ps1`.
const LOCK: &str = include_str!("../../../config/models.lock.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Denoiser,
    Speaker,
    OwnerFocus,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Denoiser => "denoiser",
            Self::Speaker => "speaker",
            Self::OwnerFocus => "owner_focus",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    files: Vec<ModelFile>,
}

#[derive(Deserialize)]
struct Lock {
    models: Vec<Entry>,
}

pub fn files_of(kind: Kind) -> Vec<ModelFile> {
    let lock: Lock = serde_json::from_str(LOCK).unwrap_or(Lock { models: Vec::new() });
    lock.models.into_iter().find(|m| m.id == kind.id()).map(|m| m.files).unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Missing,
    /// Cut short, changed or another version.
    Invalid,
}

/// Cheap: names and sizes only, for showing the state without loading anything.
pub fn present(models_dir: &Path, kind: Kind) -> Result<Vec<PathBuf>, Problem> {
    let files = files_of(kind);
    if files.is_empty() {
        return Err(Problem::Missing);
    }
    files
        .iter()
        .map(|f| {
            let path = models_dir.join(&f.path);
            let len = std::fs::metadata(&path).map_err(|_| Problem::Missing)?.len();
            if len == f.bytes { Ok(path) } else { Err(Problem::Invalid) }
        })
        .collect()
}

/// Reads every byte; only right before a model is loaded.
pub fn verified(models_dir: &Path, kind: Kind) -> Result<Vec<PathBuf>, Problem> {
    let paths = present(models_dir, kind)?;
    for (path, file) in paths.iter().zip(files_of(kind)) {
        match sha256_of(path) {
            Ok(sum) if sum == file.sha256 => {}
            _ => return Err(Problem::Invalid),
        }
    }
    Ok(paths)
}

// Windows' own SHA-256; the pseudo handle needs no provider to be opened (bcrypt.h, Windows 10).
const BCRYPT_SHA256_ALG_HANDLE: *mut c_void = 0x41 as *mut c_void;

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptCreateHash(alg: *mut c_void, hash: *mut *mut c_void, object: *mut u8, object_len: u32, secret: *const u8, secret_len: u32, flags: u32) -> i32;
    fn BCryptHashData(hash: *mut c_void, input: *const u8, len: u32, flags: u32) -> i32;
    fn BCryptFinishHash(hash: *mut c_void, output: *mut u8, len: u32, flags: u32) -> i32;
    fn BCryptDestroyHash(hash: *mut c_void) -> i32;
}

struct Hasher(*mut c_void);

impl Drop for Hasher {
    fn drop(&mut self) {
        unsafe { BCryptDestroyHash(self.0) };
    }
}

pub fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| e.kind().to_string())?;
    let mut handle = std::ptr::null_mut();
    let made = unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut handle, std::ptr::null_mut(), 0, std::ptr::null(), 0, 0) };
    if made < 0 || handle.is_null() {
        return Err("sha256_unavailable".to_string());
    }
    let hasher = Hasher(handle);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.kind().to_string())?;
        if n == 0 {
            break;
        }
        if unsafe { BCryptHashData(hasher.0, buf.as_ptr(), n as u32, 0) } < 0 {
            return Err("sha256_failed".to_string());
        }
    }
    let mut out = [0u8; 32];
    if unsafe { BCryptFinishHash(hasher.0, out.as_mut_ptr(), 32, 0) } < 0 {
        return Err("sha256_failed".to_string());
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}
