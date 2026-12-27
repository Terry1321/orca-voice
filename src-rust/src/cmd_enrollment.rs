use crate::audio::compute_rms;
use crate::command_parser::{
    extract_mentioned_digits, has_negation_or_edit_intent, has_open_window_prefix,
    is_command_allowed_in_state, ordinal_keyword_index,
};
use crate::enrollment::{
    dtw_cosine_similarity, extract_log_mel_cmvn, save_wav_16k, trim_speech_edges,
};
use crate::logger;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::Path;

const SAMPLE_RATE: f32 = 16000.0;
const NUM_MELS: usize = 32;
pub const CMD_DTW_MIN_RMS: f32 = 0.0012;
pub const CMD_DTW_MARGIN: f32 = 0.045;
const MAX_TAKES_PER_CMD: usize = 2;

#[derive(Debug, Clone, Copy)]
pub struct CmdEnrollSpec {
    pub slug: &'static str,
    pub label: &'static str,
    pub canonical_cmd: &'static str,
    pub min_dur_sec: f32,
    pub single_char: bool,
}

/// Curated 12 high-frequency commands for optional personal DTW acoustic calibration (v6.1.2).
/// Stored strictly under `%LOCALAPPDATA%\OrcaVoice\enrollment\commands\` — NEVER touches wake enrollment!
pub const CMD_ENROLL_SPECS: &[CmdEnrollSpec] = &[
    CmdEnrollSpec {
        slug: "ord1",
        label: "第一个",
        canonical_cmd: "第一个",
        min_dur_sec: 0.22,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "ord2",
        label: "第二个",
        canonical_cmd: "第二个",
        min_dur_sec: 0.22,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "ord3",
        label: "第三个",
        canonical_cmd: "第三个",
        min_dur_sec: 0.22,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "ord4",
        label: "第四个",
        canonical_cmd: "第四个",
        min_dur_sec: 0.22,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "ord5",
        label: "第五个",
        canonical_cmd: "第五个",
        min_dur_sec: 0.22,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "ord6",
        label: "第六个",
        canonical_cmd: "第六个",
        min_dur_sec: 0.22,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "scroll_up",
        label: "上",
        canonical_cmd: "往上滚",
        min_dur_sec: 0.14,
        single_char: true,
    },
    CmdEnrollSpec {
        slug: "scroll_down",
        label: "下",
        canonical_cmd: "往下滚",
        min_dur_sec: 0.14,
        single_char: true,
    },
    CmdEnrollSpec {
        slug: "scroll_bottom",
        label: "到底部",
        canonical_cmd: "滚到底部",
        min_dur_sec: 0.22,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "switch_bot",
        label: "切换机器人",
        canonical_cmd: "切换机器人",
        min_dur_sec: 0.30,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "send",
        label: "发送",
        canonical_cmd: "发送",
        min_dur_sec: 0.18,
        single_char: false,
    },
    CmdEnrollSpec {
        slug: "close",
        label: "关闭",
        canonical_cmd: "关闭",
        min_dur_sec: 0.18,
        single_char: false,
    },
];

pub fn find_spec_by_slug(slug: &str) -> Option<&'static CmdEnrollSpec> {
    CMD_ENROLL_SPECS.iter().find(|s| s.slug == slug)
}

/// v6.1.3 Calibrated effective DTW threshold based on 12x12 personal template matrix:
/// - Ordinals (`ord1..6`): tightly capped at `0.36` (inter-class floor `0.302` between ord5/ord6).
/// - Single-char scroll (`scroll_up`/`scroll_down`): `0.40` (inter-class distance `0.479`, others `>= 0.647`).
/// - Non-ordinal control (`scroll_bottom`/`switch_bot`/`send`/`close`): `0.42` (inter-class floor `>= 0.521`).
///
/// Dynamically lifts older saved thresholds without modifying any user template on disk!
pub fn effective_threshold_for_slug(slug: &str, saved_thr: f32) -> f32 {
    match slug {
        "ord1" | "ord2" | "ord3" | "ord4" | "ord5" | "ord6" => saved_thr.clamp(0.24, 0.36),
        "scroll_up" | "scroll_down" => saved_thr.clamp(0.40, 0.42),
        _ => saved_thr.clamp(0.42, 0.44),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CmdTakeTemplate {
    pub wav_file: String,
    pub duration_sec: f32,
    pub raw_rms: f32,
    pub frames: Vec<[f32; NUM_MELS]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrolledCommandEntry {
    pub slug: String,
    pub label: String,
    pub canonical_cmd: String,
    pub takes: Vec<CmdTakeTemplate>,
    pub threshold: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommandEnrollmentProfile {
    pub version: u32,
    pub updated_at: String,
    pub commands: Vec<EnrolledCommandEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CmdEnrollItemSummary {
    pub slug: String,
    pub label: String,
    pub canonical_cmd: String,
    pub takes: usize,
    pub enrolled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandDtwEval {
    pub accepted: bool,
    pub best_cmd: Option<String>,
    pub best_dist: f32,
    pub second_cmd: Option<String>,
    pub second_dist: f32,
    pub threshold: f32,
    pub margin: f32,
    pub reject_reason: String,
}

impl CommandEnrollmentProfile {
    pub fn load(cmd_dir: &Path) -> Self {
        let p = cmd_dir.join("cmd_profiles.json");
        if let Ok(txt) = fs::read_to_string(&p) {
            if let Ok(prof) = serde_json::from_str::<Self>(&txt) {
                return prof;
            }
        }
        Self {
            version: 1,
            updated_at: String::new(),
            commands: Vec::new(),
        }
    }

    pub fn save(&self, cmd_dir: &Path) -> Result<(), String> {
        fs::create_dir_all(cmd_dir).map_err(|e| format!("create cmd_dir: {}", e))?;
        let pretty = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(cmd_dir.join("cmd_profiles.json"), pretty)
            .map_err(|e| format!("write cmd_profiles.json: {}", e))
    }

    pub fn is_empty(&self) -> bool {
        self.commands.iter().all(|c| c.takes.is_empty())
    }

    pub fn enrolled_count(&self) -> usize {
        self.commands.iter().filter(|c| !c.takes.is_empty()).count()
    }

    pub fn item_summaries(&self) -> Vec<CmdEnrollItemSummary> {
        CMD_ENROLL_SPECS
            .iter()
            .map(|spec| {
                let takes = self
                    .commands
                    .iter()
                    .find(|c| c.slug == spec.slug)
                    .map(|c| c.takes.len())
                    .unwrap_or(0);
                CmdEnrollItemSummary {
                    slug: spec.slug.to_string(),
                    label: spec.label.to_string(),
                    canonical_cmd: spec.canonical_cmd.to_string(),
                    takes,
                    enrolled: takes > 0,
                }
            })
            .collect()
    }

    /// Add or replace a recording take for one of the 12 curated commands (keeps up to 2 takes).
    pub fn record_take(
        &mut self,
        cmd_dir: &Path,
        slug: &str,
        raw_samples: &[f32],
    ) -> Result<(usize, f32), String> {
        let spec =
            find_spec_by_slug(slug).ok_or_else(|| format!("未知常用口令标识：{}", slug))?;
        let trimmed = trim_speech_edges(raw_samples);
        let dur_sec = trimmed.len() as f32 / SAMPLE_RATE;
        let seg_rms = compute_rms(trimmed);
        if dur_sec < spec.min_dur_sec || seg_rms < CMD_DTW_MIN_RMS * 0.5 {
            return Err(format!(
                "声音偏轻或偏短（{:.2}s），请自然说一遍「{}」",
                dur_sec, spec.label
            ));
        }
        if dur_sec > 2.2 {
            return Err(format!(
                "录音偏长（{:.2}s），请只说「{}」",
                dur_sec, spec.label
            ));
        }
        let frames = extract_log_mel_cmvn(raw_samples);
        if frames.len() < 4 {
            return Err(format!("无法提取有效声学特征，请重说「{}」", spec.label));
        }

        let _ = fs::create_dir_all(cmd_dir);
        let entry = match self.commands.iter_mut().find(|c| c.slug == slug) {
            Some(e) => e,
            None => {
                self.commands.push(EnrolledCommandEntry {
                    slug: spec.slug.to_string(),
                    label: spec.label.to_string(),
                    canonical_cmd: spec.canonical_cmd.to_string(),
                    takes: Vec::new(),
                    threshold: if spec.single_char { 0.32 } else { 0.36 },
                });
                self.commands.last_mut().unwrap()
            }
        };

        // P2-2: Rotate WAV slots (1 <-> 2) cleanly without overwriting the surviving take or leaking orphan WAVs!
        if entry.takes.len() >= MAX_TAKES_PER_CMD {
            let removed = entry.takes.remove(0);
            let old_wav = cmd_dir.join(&removed.wav_file);
            if old_wav.exists() {
                let _ = fs::remove_file(&old_wav);
            }
        }
        let slot1_name = format!("{}_1.wav", spec.slug);
        let slot = if entry.takes.iter().any(|t| t.wav_file == slot1_name) {
            2
        } else {
            1
        };
        let wav_name = format!("{}_{}.wav", spec.slug, slot);
        save_wav_16k(&cmd_dir.join(&wav_name), raw_samples)?;
        entry.takes.push(CmdTakeTemplate {
            wav_file: wav_name,
            duration_sec: dur_sec,
            raw_rms: seg_rms,
            frames,
        });

        let base_thr = effective_threshold_for_slug(spec.slug, 0.36);
        if entry.takes.len() >= 2 {
            let sim = dtw_cosine_similarity(&entry.takes[0].frames, &entry.takes[1].frames);
            let self_dist = (1.0 - sim).clamp(0.0, 2.0);
            entry.threshold = (self_dist + 0.14).clamp(0.24, base_thr);
        } else {
            entry.threshold = base_thr;
        }
        let count = entry.takes.len();
        let thr = entry.threshold;
        self.version = 1;
        self.updated_at = chrono::Local::now().to_rfc3339();
        self.save(cmd_dir)?;
        Ok((count, thr))
    }

    pub fn clear_command(&mut self, cmd_dir: &Path, slug: &str) {
        if let Some(pos) = self.commands.iter().position(|c| c.slug == slug) {
            let removed = self.commands.remove(pos);
            for t in removed.takes {
                let p = cmd_dir.join(&t.wav_file);
                if p.exists() {
                    let _ = fs::remove_file(p);
                }
            }
            self.updated_at = chrono::Local::now().to_rfc3339();
            let _ = self.save(cmd_dir);
        }
    }

    pub fn clear_all(&mut self, cmd_dir: &Path) {
        for c in self.commands.drain(..) {
            for t in c.takes {
                let p = cmd_dir.join(&t.wav_file);
                if p.exists() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        let p = cmd_dir.join("cmd_profiles.json");
        if p.exists() {
            let _ = fs::remove_file(p);
        }
    }

    /// Evaluate a finalized card utterance against state-allowed personal command templates.
    /// Zero-cost early skip when empty; strict duration/RMS, state-whitelist, high-risk,
    /// negation, threshold, and second-best margin guards!
    pub fn match_utterance(
        &self,
        raw_pcm: &[f32],
        state_str: &str,
        asr_text: &str,
        high_risk_confirm: bool,
    ) -> CommandDtwEval {
        let empty_eval = |reason: &str| CommandDtwEval {
            accepted: false,
            best_cmd: None,
            best_dist: 2.0,
            second_cmd: None,
            second_dist: 2.0,
            threshold: 0.36,
            margin: CMD_DTW_MARGIN,
            reject_reason: reason.to_string(),
        };

        if self.is_empty() {
            return empty_eval("no_enrolled_commands");
        }
        let norm = crate::llama::strip_punct_and_space(asr_text);
        let norm_len = norm.chars().count();
        if !norm.is_empty() && has_negation_or_edit_intent(asr_text) {
            return empty_eval("negation_or_edit_intent");
        }
        // P2-1: Reject long casual sentences (>6 chars) from ever being rescued by short-command DTW
        if norm_len > 6 {
            return empty_eval("asr_too_long");
        }
        let open_prefix = !norm.is_empty() && has_open_window_prefix(asr_text);
        let digits = extract_mentioned_digits(&norm);

        let trimmed = trim_speech_edges(raw_pcm);
        let dur_sec = trimmed.len() as f32 / SAMPLE_RATE;
        if !(0.14..=2.20).contains(&dur_sec) {
            return empty_eval("duration_out_of_range");
        }
        let seg_rms = compute_rms(trimmed);
        if seg_rms < CMD_DTW_MIN_RMS {
            return empty_eval("rms_below_floor");
        }

        let query_frames = extract_log_mel_cmvn(raw_pcm);
        if query_frames.len() < 4 {
            return empty_eval("too_few_mel_frames");
        }

        let mut scored: Vec<(String, f32, f32)> = Vec::new();
        for entry in &self.commands {
            if entry.takes.is_empty() {
                continue;
            }
            if !is_command_allowed_in_state(&entry.canonical_cmd, state_str) {
                continue;
            }
            // High-risk production guard: NEVER let short personal DTW "发送" bypass "确认发送"!
            if high_risk_confirm && entry.canonical_cmd == "发送" {
                continue;
            }
            // P2-1 depth-defense guards:
            // 1) Open-window prefix ("打开xxx" / "看看他的回复") must NEVER be rescued into a non-open command!
            if open_prefix && !entry.canonical_cmd.starts_with("打开:") {
                continue;
            }
            // 2) Multi-digit ASR conflict ("第一第二个") must NEVER be rescued into an ordinal!
            if ordinal_keyword_index(&entry.canonical_cmd).is_some() && digits.len() > 1 {
                continue;
            }
            // 3) Single-char scroll commands ("上"/"下") require short ASR (<= 2 chars, blocks "上面那条"/"下面再说")!
            let is_single = find_spec_by_slug(&entry.slug)
                .map(|s| s.single_char)
                .unwrap_or(false);
            if is_single && norm_len > 2 {
                continue;
            }

            let mut best_entry_dist = 2.0f32;
            for tpl in &entry.takes {
                let ratio = dur_sec / tpl.duration_sec.max(0.05);
                if !(0.42..=2.35).contains(&ratio) {
                    continue;
                }
                let sim = dtw_cosine_similarity(&query_frames, &tpl.frames);
                if sim > 0.0 {
                    let dist = (1.0 - sim).clamp(0.0, 2.0);
                    if dist < best_entry_dist {
                        best_entry_dist = dist;
                    }
                }
            }
            if best_entry_dist < 1.99 {
                let eff_thr = effective_threshold_for_slug(&entry.slug, entry.threshold);
                scored.push((entry.canonical_cmd.clone(), best_entry_dist, eff_thr));
            }
        }

        if scored.is_empty() {
            return empty_eval("no_allowed_candidates");
        }

        scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        let (best_cmd, best_dist, best_thr) = scored[0].clone();
        let (second_cmd, second_dist) = if scored.len() >= 2 {
            (Some(scored[1].0.clone()), scored[1].1)
        } else {
            (None, 2.0)
        };

        let mut accepted = true;
        let mut reject_reason = String::new();
        if best_dist > best_thr {
            accepted = false;
            reject_reason = format!("dist_above_threshold({:.3}>{:.3})", best_dist, best_thr);
        } else if second_cmd.is_some() && (second_dist - best_dist) < CMD_DTW_MARGIN {
            accepted = false;
            reject_reason = format!(
                "margin_too_small({:.3}-{:.3}<{:.3})",
                second_dist, best_dist, CMD_DTW_MARGIN
            );
        }

        logger::log_event(
            "cmd_dtw_eval",
            json!({
                "state": state_str,
                "asr": asr_text,
                "best_cmd": best_cmd,
                "best_dist": best_dist,
                "second_cmd": second_cmd,
                "second_dist": second_dist,
                "threshold": best_thr,
                "margin": CMD_DTW_MARGIN,
                "accepted": accepted,
                "reject_reason": reject_reason,
            }),
        );

        CommandDtwEval {
            accepted,
            best_cmd: Some(best_cmd),
            best_dist,
            second_cmd,
            second_dist,
            threshold: best_thr,
            margin: CMD_DTW_MARGIN,
            reject_reason,
        }
    }
}

/// Interactive recording state machine for single-command or 12-command sequential batch enrollment.
pub struct CmdEnrollSession {
    pub active: bool,
    pub queue: Vec<&'static str>,
    pub queue_pos: usize,
    pub in_speech: bool,
    pub buf: Vec<f32>,
    pub silence_frames: u32,
    pub preroll: Vec<f32>,
}

impl CmdEnrollSession {
    pub fn new() -> Self {
        Self {
            active: false,
            queue: Vec::new(),
            queue_pos: 0,
            in_speech: false,
            buf: Vec::with_capacity(16000 * 3),
            silence_frames: 0,
            preroll: Vec::with_capacity(4096),
        }
    }

    pub fn start_single(&mut self, slug: &str) -> Option<&'static CmdEnrollSpec> {
        let spec = find_spec_by_slug(slug)?;
        self.active = true;
        self.queue = vec![spec.slug];
        self.queue_pos = 0;
        self.reset_utterance();
        Some(spec)
    }

    pub fn start_batch_all(&mut self) -> &'static CmdEnrollSpec {
        self.active = true;
        self.queue = CMD_ENROLL_SPECS.iter().map(|s| s.slug).collect();
        self.queue_pos = 0;
        self.reset_utterance();
        &CMD_ENROLL_SPECS[0]
    }

    pub fn current_spec(&self) -> Option<&'static CmdEnrollSpec> {
        if !self.active {
            return None;
        }
        self.queue
            .get(self.queue_pos)
            .and_then(|s| find_spec_by_slug(s))
    }

    pub fn reset_utterance(&mut self) {
        self.in_speech = false;
        self.buf.clear();
        self.silence_frames = 0;
    }

    pub fn stop(&mut self) {
        self.active = false;
        self.queue.clear();
        self.queue_pos = 0;
        self.reset_utterance();
    }
}
