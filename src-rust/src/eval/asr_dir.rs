//! `--bench-asr <directory>`: the user's own recordings, read once as `zh` and once as `zh_yue`.
//! What was said is not written down anywhere, so the measure is how often a card understood something.
//! With a `labels.tsv` (`file.wav<TAB>spoken text`) in the directory the character error rate is added.
//! Prints counts only, never what was recognised.
use super::default_eval_bots;
use crate::asr::bench::{comparable, edit_distance};
use crate::asr::language::{is_foreign, LanguageMode, Spoken, MAX_SECOND_SAMPLES};
use crate::asr::local::LocalAsr;
use crate::asr::{AsrProvider, AsrRequest};
use crate::config::AppConfig;
use crate::eval_recordings::read_note;
use crate::host::hearing::Settled;
use crate::host::planner::HostCore;
use crate::host::Verdict;
use crate::plugins::windows_desktop::apps::SwitchCatalog;
use crate::plugins::{ScreenContext, PALETTE};
use crate::sherpa_ffi::SherpaLib;
use crate::wake_audio::capture::load_wav_16k;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Tally {
    hits: usize,
    clips: usize,
}

struct Run {
    by_state: BTreeMap<String, Tally>,
    times: Vec<Duration>,
    second: usize,
    errors: usize,
    chars: usize,
    foreign: usize,
}

fn labels(dir: &Path) -> HashMap<String, String> {
    let text = std::fs::read_to_string(dir.join("labels.tsv")).unwrap_or_default();
    text.lines().filter_map(|l| l.split_once('\t')).map(|(f, t)| (f.to_string(), t.trim().to_string())).collect()
}

fn read_all(asr: &mut LocalAsr, wavs: &[PathBuf], mode: LanguageMode, dir: &Path, cfg: &AppConfig) -> Result<Run, String> {
    let (host, catalog, bots) = (HostCore::new(crate::plugins::registry()), SwitchCatalog::default(), default_eval_bots(cfg));
    let labels = labels(dir);
    let mut run = Run { by_state: BTreeMap::new(), times: Vec::new(), second: 0, errors: 0, chars: 0, foreign: 0 };
    for wav in wavs {
        let pcm = load_wav_16k(&wav.to_string_lossy())?;
        let state = read_note(wav).map_or(PALETTE.to_string(), |n| n.state);
        let ctx = ScreenContext { state: &state, catalog: &catalog, bots: &bots, choices: &[] };
        let mut read = |language| {
            asr.transcribe(&AsrRequest { pcm_16k: &pcm, hotwords: &[], context_hint: "", language }).map(|o| o.text)
        };
        let started = Instant::now();
        let first = read(Spoken::Mandarin)?;
        let doubt = host.doubt(&first, &ctx, mode == LanguageMode::Both).filter(|_| pcm.len() <= MAX_SECOND_SAMPLES);
        let words = match doubt {
            None => first,
            Some(doubt) => {
                run.second += 1;
                let second = read(Spoken::Cantonese);
                match host.settle(doubt, &first, second.as_ref().map(String::as_str).map_err(String::as_str), &ctx) {
                    Settled::Words(words) => words,
                    Settled::DoNotSend => String::new(),
                }
            }
        };
        run.times.push(started.elapsed());
        run.foreign += usize::from(is_foreign(&words));
        let understood = matches!(host.understand(&words, &ctx), Verdict::Do(_) | Verdict::Reply(_) | Verdict::Hint(_));
        let tally = run.by_state.entry(state).or_default();
        tally.clips += 1;
        tally.hits += usize::from(understood);
        let name = wav.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if let Some(want) = labels.get(name) {
            let chars = |t: &str| comparable(t).chars().collect::<Vec<_>>();
            let (want, heard) = (chars(want), chars(&words));
            run.chars += want.len();
            run.errors += edit_distance(&want, &heard);
        }
    }
    run.times.sort();
    Ok(run)
}

fn percent(part: usize, whole: usize) -> f64 {
    part as f64 * 100.0 / whole.max(1) as f64
}

pub fn run(cfg: &AppConfig, dir: &Path) -> Result<(), String> {
    let files = std::fs::read_dir(dir).map_err(|e| format!("cannot read the directory: {}", e.kind()))?;
    let mut wavs: Vec<PathBuf> =
        files.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"))).collect();
    wavs.sort();
    if wavs.is_empty() {
        return Err("no .wav files in the directory".to_string());
    }
    let lib = Arc::new(SherpaLib::load(&cfg.libs_dir)?);
    let mut asr = LocalAsr::new(lib, cfg);
    for mode in [LanguageMode::Mandarin, LanguageMode::Both] {
        asr.ensure_loaded()?;
        let run = read_all(&mut asr, &wavs, mode, dir, cfg)?;
        for (state, t) in &run.by_state {
            println!("  [ASR Dir] {:6} {state:28} understood {}/{} ({:.1}%)", mode.as_str(), t.hits, t.clips, percent(t.hits, t.clips));
        }
        let hits: usize = run.by_state.values().map(|t| t.hits).sum();
        let at = |p: usize| run.times[(run.times.len() * p / 100).min(run.times.len() - 1)].as_millis();
        let cer = if run.chars == 0 { String::new() } else { format!(" CER={:.2}%", percent(run.errors, run.chars)) };
        println!(
            "  [ASR Dir Summary] {} {}: understood {hits}/{} ({:.1}%){cer} read twice {} foreign {} P50={}ms P95={}ms",
            asr.name(),
            mode.as_str(),
            wavs.len(),
            percent(hits, wavs.len()),
            run.second,
            run.foreign,
            at(50),
            at(95),
        );
    }
    Ok(())
}
