//! `--bench-asr`: the sentence recogniser against the 14M streaming model it replaced, on the same audio.
//! `<test audio dir>\asr_bench.tsv` holds one `relative.wav<TAB>spoken text` per line. This is the only
//! place that still loads the streaming model.
use super::local::LocalAsr;
use super::{AsrProvider, AsrRequest};
use crate::wake_audio::capture::{load_wav_16k, SmoothHoldAgc, FRAME_SAMPLES};
use crate::config::AppConfig;
use crate::sherpa_ffi::{SherpaLib, StreamingAsr};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Lower case, no punctuation, Arabic numbers up to 99 as Chinese ones: 「第1个。」 equals 「第一个」.
pub fn comparable(text: &str) -> String {
    let chars: Vec<char> = text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let run = chars[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if run == 0 {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let digits: String = chars[i..i + run].iter().collect();
        out.push_str(&chinese_number(&digits));
        i += run;
    }
    out
}

fn chinese_number(digits: &str) -> String {
    let word = |d: usize| ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"][d];
    match digits.parse::<usize>() {
        Ok(n @ 0..=9) => word(n).to_string(),
        Ok(n @ 10..=99) => {
            let tens = if n < 20 { "" } else { word(n / 10) };
            let ones = if n % 10 == 0 { "" } else { word(n % 10) };
            format!("{tens}十{ones}")
        }
        _ => digits.to_string(),
    }
}

/// Chinese characters one by one, a run of Latin letters as one word.
fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut in_word = false;
    for c in text.chars() {
        match (c.is_ascii_alphanumeric(), in_word) {
            (true, true) => out.last_mut().into_iter().for_each(|w| w.push(c)),
            _ => out.push(c.to_string()),
        }
        in_word = c.is_ascii_alphanumeric();
    }
    out
}

pub fn edit_distance<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let next = (diagonal + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

#[derive(Default)]
struct Score {
    chars: usize,
    char_errors: usize,
    words: usize,
    word_errors: usize,
    exact: usize,
    clips: usize,
    times: Vec<Duration>,
}

impl Score {
    fn add(&mut self, want: &str, heard: &str, time: Duration) -> bool {
        let (want, heard) = (comparable(want), comparable(heard));
        let (a, b): (Vec<char>, Vec<char>) = (want.chars().collect(), heard.chars().collect());
        let (wa, wb) = (words(&want), words(&heard));
        self.chars += a.len();
        self.char_errors += edit_distance(&a, &b);
        self.words += wa.len();
        self.word_errors += edit_distance(&wa, &wb);
        self.exact += usize::from(want == heard);
        self.clips += 1;
        self.times.push(time);
        want == heard
    }

    fn cer(&self) -> f64 {
        self.char_errors as f64 * 100.0 / self.chars.max(1) as f64
    }

    fn print(&mut self, name: &str) {
        self.times.sort();
        let at = |p: usize| self.times.get((self.times.len() * p / 100).min(self.times.len().saturating_sub(1)));
        let ms = |d: Option<&Duration>| d.map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        println!(
            "  [ASR Bench] {name}: CER={:.2}% WER={:.2}% exact={}/{} ({:.1}%) P50={:.0}ms P95={:.0}ms",
            self.cer(),
            self.word_errors as f64 * 100.0 / self.words.max(1) as f64,
            self.exact,
            self.clips,
            self.exact as f64 * 100.0 / self.clips.max(1) as f64,
            ms(at(50)),
            ms(at(95)),
        );
    }
}

/// The old recogniser exactly as v6 used it: automatic gain, 32ms frames, 640ms of silence at the end.
fn stream(asr: &mut StreamingAsr, agc: &mut SmoothHoldAgc, pcm: &[f32]) -> String {
    asr.reset();
    agc.reset();
    let mut text = String::new();
    for chunk in pcm.chunks(FRAME_SAMPLES) {
        let mut frame = chunk.to_vec();
        frame.resize(FRAME_SAMPLES, 0.0);
        let (loud, _, _) = agc.process_frame(&frame);
        let (t, _) = asr.accept_and_decode(&loud);
        if !t.is_empty() {
            text = t;
        }
    }
    let (t, _) = asr.accept_and_decode(&vec![0.0; 20 * FRAME_SAMPLES]);
    if t.is_empty() { text } else { t }
}

pub fn run(cfg: &AppConfig) -> Result<(), String> {
    let dir = AppConfig::test_audio_dir();
    let list = std::fs::read_to_string(dir.join("asr_bench.tsv")).map_err(|e| format!("asr_bench.tsv: {e}"))?;
    let lib = Arc::new(SherpaLib::load(&cfg.libs_dir)?);
    let mut local = LocalAsr::new(Arc::clone(&lib), cfg);
    let started = Instant::now();
    local.ensure_loaded()?;
    println!("  [ASR Bench] {} loaded in {}ms", local.name(), started.elapsed().as_millis());
    let mut old = StreamingAsr::new(lib, &cfg.asr_encoder, &cfg.asr_decoder, &cfg.asr_joiner, &cfg.asr_tokens, 2)?;
    let mut agc = SmoothHoldAgc::new(cfg);
    let (mut new_score, mut old_score) = (Score::default(), Score::default());
    for (file, want) in list.lines().filter_map(|l| l.split_once('\t')) {
        let pcm = load_wav_16k(&dir.join(file).to_string_lossy())?;
        let request = AsrRequest { pcm_16k: &pcm, hotwords: &[], context_hint: "", language: Default::default() };
        let started = Instant::now();
        let new_text = local.transcribe(&request)?.text;
        let new_ok = new_score.add(want, &new_text, started.elapsed());
        let started = Instant::now();
        let old_text = stream(&mut old, &mut agc, &pcm);
        let old_ok = old_score.add(want, &old_text, started.elapsed());
        if !new_ok || !old_ok {
            let mark = |ok| if ok { "ok" } else { "XX" };
            println!("    {file:32} want={want} | new[{}]={new_text} | old[{}]={old_text}", mark(new_ok), mark(old_ok));
        }
    }
    old_score.print("old streaming zipformer 14M");
    new_score.print(local.name());
    if new_score.cer() >= old_score.cer() {
        return Err("ASR BENCH FAIL: the sentence recogniser is not better".to_string());
    }
    Ok(())
}
