//! Recordings of the user's own short commands, to compare recognisers on this computer. Off unless the
//! user switches it on. They stay here, hold no recognised words, and are deleted after a day.
use crate::config::AppConfig;
use crate::enrollment::save_wav_16k;
use crate::logger;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const KEEP: Duration = Duration::from_secs(24 * 3600);
/// Longer than any command. Dictation is never recorded, whatever its length.
pub const MAX_SAMPLES: usize = 16000 * 34 / 10;

/// All that is written down next to the sound. No words, no names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Local time, to the millisecond.
    pub at: String,
    /// The card that was open.
    pub state: String,
    pub since_card_ms: u64,
    pub engine: String,
}

/// The sounds and notes in `dir`, and nothing else that may lie there.
fn ours(dir: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let ours = |p: &PathBuf| {
        let kind = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        name.starts_with("cmd_") && matches!(kind, "wav" | "json") && p.is_file()
    };
    files.filter(ours).collect()
}

fn remove(files: impl Iterator<Item = PathBuf>) -> usize {
    files.filter(|p| std::fs::remove_file(p).is_ok()).count()
}

/// Deletes what is older than a day. A date in the future proves nothing, so that file goes too.
pub fn purge(dir: &Path, now: SystemTime) -> usize {
    let fresh = |p: &PathBuf| {
        let written = std::fs::metadata(p).and_then(|m| m.modified()).ok();
        written.and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age < KEEP)
    };
    remove(ours(dir).into_iter().filter(|p| !fresh(p)))
}

pub fn clear(dir: &Path) -> usize {
    remove(ours(dir).into_iter())
}

pub fn sounds(dir: &Path) -> Vec<PathBuf> {
    ours(dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "wav")).collect()
}

pub fn count(dir: &Path) -> usize {
    sounds(dir).len()
}

pub fn store(dir: &Path, pcm: &[f32], note: &Note) -> Result<(), String> {
    if pcm.is_empty() || pcm.len() > MAX_SAMPLES {
        return Ok(());
    }
    let stamp: String = note.at.chars().filter(char::is_ascii_digit).collect();
    let stem = dir.join(format!("cmd_{stamp}_{}", note.state));
    save_wav_16k(&stem.with_extension("wav"), pcm)?;
    let text = serde_json::to_string(note).map_err(|e| e.to_string())?;
    std::fs::write(stem.with_extension("json"), text).map_err(|e| e.kind().to_string())
}

pub fn read_note(wav: &Path) -> Option<Note> {
    serde_json::from_str(&std::fs::read_to_string(wav.with_extension("json")).ok()?).ok()
}

/// Off the microphone loop. Old files go first.
pub fn store_later(pcm: std::sync::Arc<Vec<f32>>, state: &str, since_card_ms: u64, engine: &str) {
    let at = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f").to_string();
    let note = Note { at, state: state.to_string(), since_card_ms, engine: engine.to_string() };
    std::thread::spawn(move || {
        let dir = AppConfig::eval_recordings_dir();
        purge(&dir, SystemTime::now());
        if let Err(e) = store(&dir, &pcm, &note) {
            logger::log_event("eval_recording_failed", json!({ "error": e }));
        }
    });
}

pub fn purge_later() {
    std::thread::spawn(|| {
        let gone = purge(&AppConfig::eval_recordings_dir(), SystemTime::now());
        if gone > 0 {
            logger::log_event("eval_recordings_purged", json!({ "files": gone }));
        }
    });
}
