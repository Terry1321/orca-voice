//! OrcaVoice core. Layers: `wake_audio` → `asr` → `host` + `plugins` → `session`, wired by `daemon`
//! (docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md §二).
mod asr;
mod audio_front;
mod cloud_api;
mod cmd_enrollment;
mod config;
mod daemon;
mod dpapi;
mod enrollment;
mod eval;
mod eval_recordings;
mod host;
mod ipc;
mod llama;
mod logger;
mod owner_voice;
mod plugins;
mod session;
mod sherpa_ffi;
#[cfg(test)]
mod tests;
mod wake_audio;

use config::AppConfig;
use serde_json::json;

type Check = fn(&AppConfig) -> Result<(), String>;

const CHECKS: &[(&str, Check)] = &[
    ("--e2e-gate1-audio", eval::gate1::run_audio),
    ("--e2e-ordinal-matrix", |cfg| eval::ordinal::run(&mut eval::listener::Listener::new(cfg)?)),
    ("--e2e-app-switch", eval::app_switch::run),
    ("--e2e-v631", eval::v631::run),
    ("--e2e-v700", eval::v700::run),
    ("--e2e-v701", eval::v701::run),
    ("--e2e-v701-yue", eval::v701_yue::run),
    ("--e2e-v701-zh", eval::v701_yue::run_mandarin),
    ("--e2e-v710-send", eval::v710::run_send),
    ("--e2e-v710-rescue", eval::v710::run_rescue),
    ("--e2e-v710-owner", eval::v710::run_owner),
    ("--e2e-v710-masked", eval::v710_masked::run_masked),
    ("--e2e-v710-people", eval::v710_masked::run_people),
    ("--bench-asr", asr::bench::run),
    ("--e2e-gate3-chaos", eval::chaos::run_gate3_chaos),
    ("--e2e-v61-open-live", eval::chaos::run_v61_open_live),
];

fn run(args: &[String], cfg: AppConfig) -> Result<(), String> {
    if let Some(dir) = args.iter().position(|a| a == "--bench-asr").and_then(|i| args.get(i + 1)) {
        return eval::asr_dir::run(&cfg, std::path::Path::new(dir));
    }
    if let Some((_, check)) = CHECKS.iter().find(|(name, _)| args.iter().any(|a| a == name)) {
        return check(&cfg);
    }
    if let Some(i) = args.iter().position(|a| a == "--e2e-gate1-mic-silence") {
        return eval::gate1::run_mic_silence(&cfg, args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(30));
    }
    let dry_run = cfg.dry_run || args.iter().any(|a| a == "--dry-run");
    daemon::run(cfg, dry_run)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = AppConfig::load_or_create();
    logger::init();
    if let Err(e) = run(&args, cfg) {
        logger::log_event("fatal", json!({ "error": e }));
        eprintln!("FAILED: {e}");
        std::process::exit(1);
    }
}
