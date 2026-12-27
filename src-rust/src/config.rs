use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const CURRENT_CONFIG_VERSION: u32 = 6;
pub const DEFAULT_WAKE_WORD: &str = "小冰小冰";
pub const DEFAULT_CONTINUOUS_LISTEN_SEC: u64 = 30;

pub fn sanitize_continuous_listen_sec(sec: u64) -> u64 {
    match sec {
        0 | 10 | 15 | 30 => sec,
        _ => DEFAULT_CONTINUOUS_LISTEN_SEC,
    }
}

/// P1-3: Tolerant deserializer for `continuous_listen_sec` so negative numbers, strings, nulls,
/// or out-of-range integers NEVER fail whole-config deserialization and wipe user settings!
fn deserialize_continuous_listen_sec<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    Ok(val
        .as_u64()
        .map(sanitize_continuous_listen_sec)
        .unwrap_or(DEFAULT_CONTINUOUS_LISTEN_SEC))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub config_version: u32,
    pub wake_word: String,
    pub models_dir: String,
    pub libs_dir: String,
    pub llama_dir: String,

    pub kws_encoder: String,
    pub kws_decoder: String,
    pub kws_joiner: String,
    pub kws_tokens: String,
    pub kws_wake_keywords: String,
    pub kws_cmd_keywords: String,
    pub kws_score: f32,
    pub kws_threshold: f32,

    pub asr_encoder: String,
    pub asr_decoder: String,
    pub asr_joiner: String,
    pub asr_tokens: String,

    pub sensevoice_model: String,
    pub sensevoice_tokens: String,
    pub sensevoice_idle_unload_sec: u64,

    /// "ctrl_alt_space" | "alt_shift_space" | "f9" | "disabled"
    pub wake_hotkey: String,

    pub silero_vad_model: String,
    pub qwen_gguf_model: String,
    pub llama_server_exe: String,

    pub noise_floor_gate: f32,
    pub agc_target_rms: f32,
    pub agc_max_gain: f32,
    pub agc_hold_sec: f32,

    pub vad_threshold: f32,
    pub vad_min_silence_sec: f32,
    pub vad_min_speech_sec: f32,

    pub wetype_silence_release_sec: f32,
    pub wetype_no_speech_timeout_sec: f32,
    pub wetype_max_hold_sec: f32,

    pub dedup_window_sec: u64,
    /// v6.2.0: Car-style continuous conversation standby window in seconds (`0 | 10 | 15 | 30`, default `30`).
    #[serde(deserialize_with = "deserialize_continuous_listen_sec")]
    pub continuous_listen_sec: u64,
    pub llm_idle_unload_sec: u64,
    pub llm_threads: u32,
    pub llm_ctx_size: u32,

    /// "local_qwen3_0.6b" or "cloud_api"
    pub router_backend: String,
    /// "responses" (OpenAI Responses / Codex) or "chat_completions" (OpenAI compatible)
    pub cloud_wire_api: String,
    pub cloud_base_url: String,
    pub cloud_model: String,
    /// "none" | "low" | "medium" | "high"
    pub cloud_reasoning_effort: String,

    /// Sender display name passed to `orca orchestration send --from`.
    /// Empty string falls back to `%ORCAVOICE_SENDER%` or `%USERNAME%` or `"User"`.
    pub sender_name: String,

    pub high_risk_bots: Vec<String>,
    pub ipc_port: u16,
    pub llama_port: u16,
    pub dry_run: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let base = Self::default_base_dir();
        let models = base.join("models");
        let libs = base.join("libs");
        let llama = base.join("llama");
        let kws = models.join("kws-zipformer");
        let asr = models
            .join("asr-streaming-zh")
            .join("sherpa-onnx-streaming-zipformer-zh-14M-2023-02-23");
        let sv = models.join("sensevoice-small");
        let vad = models.join("silero-vad");
        let qwen = models.join("qwen3-0.6b");

        Self {
            config_version: CURRENT_CONFIG_VERSION,
            wake_word: DEFAULT_WAKE_WORD.to_string(),
            models_dir: models.to_string_lossy().to_string(),
            libs_dir: libs.to_string_lossy().to_string(),
            llama_dir: llama.to_string_lossy().to_string(),

            kws_encoder: kws
                .join("encoder-epoch-12-avg-2-chunk-16-left-64.onnx")
                .to_string_lossy()
                .to_string(),
            kws_decoder: kws
                .join("decoder-epoch-12-avg-2-chunk-16-left-64.onnx")
                .to_string_lossy()
                .to_string(),
            kws_joiner: kws
                .join("joiner-epoch-12-avg-2-chunk-16-left-64.onnx")
                .to_string_lossy()
                .to_string(),
            kws_tokens: kws.join("tokens.txt").to_string_lossy().to_string(),
            kws_wake_keywords: kws
                .join("keywords_wake.txt")
                .to_string_lossy()
                .to_string(),
            kws_cmd_keywords: kws
                .join("keywords_cmd.txt")
                .to_string_lossy()
                .to_string(),
            kws_score: 2.2,
            kws_threshold: 0.18,

            asr_encoder: asr
                .join("encoder-epoch-99-avg-1.int8.onnx")
                .to_string_lossy()
                .to_string(),
            asr_decoder: asr
                .join("decoder-epoch-99-avg-1.int8.onnx")
                .to_string_lossy()
                .to_string(),
            asr_joiner: asr
                .join("joiner-epoch-99-avg-1.int8.onnx")
                .to_string_lossy()
                .to_string(),
            asr_tokens: asr.join("tokens.txt").to_string_lossy().to_string(),

            sensevoice_model: sv.join("model.int8.onnx").to_string_lossy().to_string(),
            sensevoice_tokens: sv.join("tokens.txt").to_string_lossy().to_string(),
            sensevoice_idle_unload_sec: 60,

            wake_hotkey: "ctrl_alt_space".to_string(),

            silero_vad_model: vad.join("silero_vad.onnx").to_string_lossy().to_string(),
            qwen_gguf_model: qwen
                .join("Qwen3-0.6B-Q4_K_M.gguf")
                .to_string_lossy()
                .to_string(),
            llama_server_exe: llama
                .join("llama-server.exe")
                .to_string_lossy()
                .to_string(),

            noise_floor_gate: 0.00035,
            agc_target_rms: 0.075,
            agc_max_gain: 12.0,
            agc_hold_sec: 1.2,

            vad_threshold: 0.38,
            vad_min_silence_sec: 0.45,
            vad_min_speech_sec: 0.12,

            wetype_silence_release_sec: 1.8,
            wetype_no_speech_timeout_sec: 12.0,
            wetype_max_hold_sec: 45.0,

            dedup_window_sec: 10,
            continuous_listen_sec: DEFAULT_CONTINUOUS_LISTEN_SEC,
            llm_idle_unload_sec: 60,
            llm_threads: 6,
            llm_ctx_size: 1536,

            router_backend: "local_qwen3_0.6b".to_string(),
            cloud_wire_api: "responses".to_string(),
            cloud_base_url: String::new(),
            cloud_model: String::new(),
            cloud_reasoning_effort: "none".to_string(),
            sender_name: String::new(),

            high_risk_bots: vec!["OpsBot".to_string()],
            ipc_port: 18742,
            llama_port: 18741,
            dry_run: false,
        }
    }
}

impl AppConfig {
    /// Resolve runtime asset root:
    /// 1) `%ORCAVOICE_HOME%` if explicitly set;
    /// 2) Current executable directory if `<exe_dir>\models` exists;
    /// 3) `%LOCALAPPDATA%\OrcaVoice` default.
    pub fn default_base_dir() -> PathBuf {
        if let Ok(home) = std::env::var("ORCAVOICE_HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                if parent.join("models").exists() {
                    return parent.to_path_buf();
                }
            }
        }
        Self::app_data_dir()
    }

    pub fn test_audio_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("ORCAVOICE_TEST_AUDIO") {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        Self::default_base_dir().join("test_audio")
    }

    pub fn resolved_sender_name(&self) -> String {
        let trimmed = self.sender_name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
        std::env::var("ORCAVOICE_SENDER")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("USERNAME")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| "User".to_string())
    }

    pub fn app_data_dir() -> PathBuf {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(local).join("OrcaVoice")
    }

    pub fn settings_path() -> PathBuf {
        Self::app_data_dir().join("settings.json")
    }

    pub fn log_dir() -> PathBuf {
        Self::app_data_dir().join("logs")
    }

    pub fn enrollment_dir() -> PathBuf {
        Self::app_data_dir().join("enrollment")
    }

    /// v6.1.2: Isolated personal command DTW templates directory (NEVER touches wake enrollment!).
    pub fn cmd_enrollment_dir() -> PathBuf {
        Self::enrollment_dir().join("commands")
    }

    pub fn dpapi_key_path() -> PathBuf {
        Self::app_data_dir().join("api_key.dpapi")
    }

    pub fn save(&self) -> Result<(), String> {
        let _ = fs::create_dir_all(Self::app_data_dir());
        let pretty = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(Self::settings_path(), pretty).map_err(|e| format!("save settings.json: {}", e))
    }

    /// Smoothly migrate legacy v5 (or older) JSON into v6 while preserving user preferences.
    /// P1-3: Repairs invalid/negative/non-integer `continuous_listen_sec` in-place BEFORE deserializing
    /// so malformed values NEVER wipe other user settings and always get healed back to disk.
    pub fn migrate_from_json_str(text: &str) -> Result<(Self, bool), String> {
        let mut old_val: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("parse settings.json: {}", e))?;
        let ver = old_val
            .get("config_version")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;

        let mut migrated = false;
        if let Some(obj) = old_val.as_object_mut() {
            if let Some(raw_cont) = obj.get("continuous_listen_sec") {
                let valid = raw_cont
                    .as_u64()
                    .map(|n| matches!(n, 0 | 10 | 15 | 30))
                    .unwrap_or(false);
                if !valid {
                    obj.insert(
                        "continuous_listen_sec".to_string(),
                        serde_json::json!(DEFAULT_CONTINUOUS_LISTEN_SEC),
                    );
                    migrated = true;
                }
            }
        }

        let mut cfg =
            serde_json::from_value::<Self>(old_val.clone()).unwrap_or_else(|_| Self::default());

        if ver < CURRENT_CONFIG_VERSION {
            migrated = true;
            cfg.config_version = CURRENT_CONFIG_VERSION;
            // Upgrade legacy 1.5s / 8.0s defaults smoothly to v6 deterministic timings
            if cfg.wetype_silence_release_sec < 1.8 {
                cfg.wetype_silence_release_sec = 1.8;
            }
            if cfg.wetype_no_speech_timeout_sec < 12.0 {
                cfg.wetype_no_speech_timeout_sec = 12.0;
            }
            if cfg.agc_max_gain > 12.0 || cfg.agc_max_gain < 1.0 {
                cfg.agc_max_gain = 12.0;
            }
            if cfg.sensevoice_model.trim().is_empty() {
                cfg.sensevoice_model = Self::default().sensevoice_model;
            }
            if cfg.sensevoice_tokens.trim().is_empty() {
                cfg.sensevoice_tokens = Self::default().sensevoice_tokens;
            }
            if cfg.sensevoice_idle_unload_sec == 0 {
                cfg.sensevoice_idle_unload_sec = 60;
            }
        }

        if cfg.wake_word.trim().is_empty() || cfg.wake_word.trim() == "小卡同学" {
            cfg.wake_word = DEFAULT_WAKE_WORD.to_string();
            migrated = true;
        }
        let sanitized_cont = sanitize_continuous_listen_sec(cfg.continuous_listen_sec);
        if sanitized_cont != cfg.continuous_listen_sec {
            cfg.continuous_listen_sec = sanitized_cont;
            migrated = true;
        }
        if cfg.high_risk_bots.is_empty() && old_val.get("high_risk_bots").is_none() {
            cfg.high_risk_bots = Self::default().high_risk_bots;
        }
        Ok((cfg, migrated))
    }

    pub fn load_or_create() -> Self {
        let dir = Self::app_data_dir();
        let _ = fs::create_dir_all(&dir);
        let _ = fs::create_dir_all(Self::log_dir());
        let _ = fs::create_dir_all(Self::enrollment_dir());
        let path = Self::settings_path();

        if path.exists() {
            if let Ok(text) = fs::read_to_string(&path) {
                if let Ok((cfg, migrated)) = Self::migrate_from_json_str(&text) {
                    if migrated {
                        let _ = cfg.save();
                    }
                    return cfg;
                }
            }
        }

        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    /// Single source of truth for high-risk bots (strictly config-driven, zero hardcoded overrides).
    pub fn is_high_risk(&self, bot_name: &str) -> bool {
        self.high_risk_bots.iter().any(|b| b == bot_name)
    }

    /// v6.2.0: Resolve effective KWS command keywords path, safely merging optional local
    /// `keywords_custom.txt` (in `%LOCALAPPDATA%\OrcaVoice` or `%ORCAVOICE_HOME%`) so personal
    /// bot aliases never enter the open-source repository.
    pub fn resolve_effective_cmd_keywords_path(&self) -> PathBuf {
        let base = PathBuf::from(&self.kws_cmd_keywords);
        let mut custom_paths = vec![Self::app_data_dir().join("keywords_custom.txt")];
        let home_custom = Self::default_base_dir().join("keywords_custom.txt");
        if home_custom != custom_paths[0] {
            custom_paths.push(home_custom);
        }
        let merged_out = Self::app_data_dir().join("keywords_cmd.merged.txt");
        let tokens_path = std::path::Path::new(&self.kws_tokens);
        match build_merged_cmd_keywords_file(&base, &custom_paths, Some(tokens_path), &merged_out) {
            Ok((path, added)) => {
                if added > 0 {
                    crate::logger::log_event(
                        "keywords_custom_merged",
                        serde_json::json!({ "custom_lines_added": added }),
                    );
                }
                path
            }
            Err(_) => base,
        }
    }
}

/// Safely validate and merge optional local `keywords_custom.txt` files on top of `base_path`.
/// Returns `(effective_path, valid_custom_lines_added)`.
/// Skips comments, blank lines, duplicates, and any line with tokens missing from `tokens_path`
/// so a typo in user's local file can NEVER break KWS startup.
pub fn build_merged_cmd_keywords_file(
    base_path: &std::path::Path,
    custom_paths: &[PathBuf],
    tokens_path: Option<&std::path::Path>,
    merged_out_path: &std::path::Path,
) -> Result<(PathBuf, usize), String> {
    let existing_customs: Vec<&PathBuf> = custom_paths.iter().filter(|p| p.exists()).collect();
    if existing_customs.is_empty() {
        return Ok((base_path.to_path_buf(), 0));
    }

    let base_raw = fs::read_to_string(base_path)
        .map_err(|e| format!("read base keywords {:?}: {}", base_path, e))?;
    let mut merged_lines: Vec<String> = base_raw
        .trim_start_matches('\u{feff}')
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();

    let valid_tokens: std::collections::HashSet<String> = tokens_path
        .and_then(|tp| fs::read_to_string(tp).ok())
        .map(|txt| {
            txt.trim_start_matches('\u{feff}')
                .lines()
                .filter_map(|l| l.split_whitespace().next().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let mut added = 0usize;
    for cp in existing_customs {
        let Ok(raw) = fs::read_to_string(cp) else {
            continue;
        };
        for line in raw.trim_start_matches('\u{feff}').lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
                continue;
            }
            let pinyin_tokens: Vec<&str> = trimmed
                .split_whitespace()
                .take_while(|t| !t.starts_with(':') && !t.starts_with('#') && !t.starts_with('@'))
                .collect();
            if pinyin_tokens.is_empty() {
                continue;
            }
            if !valid_tokens.is_empty() && !pinyin_tokens.iter().all(|t| valid_tokens.contains(*t))
            {
                crate::logger::log_event(
                    "keywords_custom_invalid_line_skipped",
                    serde_json::json!({ "token_count": pinyin_tokens.len() }),
                );
                continue;
            }
            if !merged_lines.iter().any(|existing| existing == trimmed) {
                merged_lines.push(trimmed.to_string());
                added += 1;
            }
        }
    }

    if added == 0 {
        return Ok((base_path.to_path_buf(), 0));
    }
    if let Some(parent) = merged_out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let content = format!("{}\n", merged_lines.join("\n"));
    let tmp_path = merged_out_path.with_extension("txt.tmp");
    fs::write(&tmp_path, content)
        .map_err(|e| format!("write temp merged keywords {:?}: {}", tmp_path, e))?;
    if merged_out_path.exists() {
        let _ = fs::remove_file(merged_out_path);
    }
    fs::rename(&tmp_path, merged_out_path)
        .map_err(|e| format!("commit merged keywords {:?}: {}", merged_out_path, e))?;
    Ok((merged_out_path.to_path_buf(), added))
}
