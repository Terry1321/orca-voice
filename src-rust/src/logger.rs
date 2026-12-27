use crate::config::AppConfig;
use chrono::{Duration, Local};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

struct FileLogger {
    current_date: String,
    file: Option<File>,
}

static LOGGER: OnceLock<Mutex<FileLogger>> = OnceLock::new();

fn ensure_file(state: &mut FileLogger, today: &str) {
    if state.current_date == today && state.file.is_some() {
        return;
    }
    let dir = AppConfig::log_dir();
    let _ = fs::create_dir_all(&dir);

    // Prune core-*.jsonl older than 7 days
    if let Ok(entries) = fs::read_dir(&dir) {
        let cutoff = (Local::now() - Duration::days(7))
            .format("%Y%m%d")
            .to_string();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(rest) = name.strip_prefix("core-") {
                if let Some(date_part) = rest.strip_suffix(".jsonl") {
                    if date_part.len() == 8 && date_part < cutoff.as_str() {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }

    let path = dir.join(format!("core-{}.jsonl", today));
    state.file = OpenOptions::new().create(true).append(true).open(path).ok();
    state.current_date = today.to_string();
}

pub fn init() {
    let mtx = LOGGER.get_or_init(|| {
        Mutex::new(FileLogger {
            current_date: String::new(),
            file: None,
        })
    });
    if let Ok(mut guard) = mtx.lock() {
        let today = Local::now().format("%Y%m%d").to_string();
        ensure_file(&mut guard, &today);
    }
}

pub fn log_event(event: &str, data: Value) {
    let now = Local::now();
    let ts = now.format("%Y-%m-%dT%H:%M:%S%.3f%:z").to_string();
    let today = now.format("%Y%m%d").to_string();

    let record = json!({
        "ts": ts,
        "event": event,
        "data": data,
    });
    let line = match serde_json::to_string(&record) {
        Ok(s) => s,
        Err(_) => return,
    };

    let mtx = LOGGER.get_or_init(|| {
        Mutex::new(FileLogger {
            current_date: String::new(),
            file: None,
        })
    });
    if let Ok(mut guard) = mtx.lock() {
        ensure_file(&mut guard, &today);
        if let Some(ref mut f) = guard.file {
            let _ = writeln!(f, "{}", line);
            let _ = f.flush();
        }
    }
}
