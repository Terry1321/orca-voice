use crate::audio::{AudioChunkStats, SmoothHoldAgc, FRAME_SAMPLES};
use crate::command_parser::{
    asr_supports_ordinal_index, extract_mentioned_digits, has_negation_or_edit_intent,
    has_open_window_prefix, is_bot_name_command, is_command_allowed_in_state, is_scroll_command,
    ordinal_keyword_index, parse_spoken_card_command_with_bots,
};
use crate::config::AppConfig;
use crate::enrollment::EnrollmentProfile;
use crate::logger;
use crate::orca_cli::BotEntry;
use crate::sherpa_ffi::{KeywordSpotter, SileroVad, StreamingAsr};
use crate::state_machine::VoiceState;
use serde_json::json;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// 256ms preroll ring buffer (8 frames * 512 samples @ 16kHz).
pub const PREROLL_FRAMES: usize = 8;
/// 320ms silence (10 frames) triggers 640ms (20 frames = 10240 zeros) deterministic tail flush!
pub const CMD_SILENCE_FLUSH_FRAMES: u32 = 10;
pub const CMD_TAIL_FLUSH_SAMPLES: usize = 20 * FRAME_SAMPLES; // 640ms
const FALLBACK_MAX_SAMPLES: usize = 16000 * 45;

#[derive(Debug, Clone)]
pub struct AudioPipelineContext<'a> {
    pub state: VoiceState,
    pub settings_visible: bool,
    pub fallback_asr_recording: bool,
    pub enroll_profile: Option<&'a EnrollmentProfile>,
    pub bots: &'a [BotEntry],
}

#[derive(Debug, Clone)]
pub enum AudioAction {
    None,
    WakeKws {
        keyword: String,
        raw_rms: f32,
        agc_gain: f32,
    },
    WakeDtw {
        hits: usize,
        avg_score: f32,
        max_score: f32,
        threshold: f32,
        raw_rms_peak: f32,
        dur_ms: u64,
    },
    SettingsVoiceHide {
        keyword: String,
    },
    ListeningFastCommand {
        keyword: String,
    },
    CardCommand {
        keyword: String,
        spoken_display: String,
        source: &'static str,
    },
    /// v6.0.2: Non-empty ASR lacked corroboration for an ambiguous KWS ordinal (e.g. ASR="这个" vs KWS="@第二个").
    /// Refuses to misroute to the wrong bot; UI displays a gentle amber retry hint instead!
    AmbiguousOrdinalHint {
        spoken_display: String,
    },
}

#[derive(Debug, Clone)]
pub struct CaptionUpdate {
    pub text: String,
    pub is_final: bool,
    pub rms_level: f32,
}

#[derive(Debug, Clone)]
pub struct AudioFrameOutput {
    pub stats: AudioChunkStats,
    pub vad_speech: bool,
    pub action: AudioAction,
    pub caption: Option<CaptionUpdate>,
}

/// Single authoritative production audio pipeline shared 100% identically by:
/// - `run_daemon` (real WASAPI mic)
/// - `--e2e-gate1-audio` (CE-1 / CE-2 / Gate 1 deterministic audio verification)
///
/// ZERO test backdoors, ZERO VAD bypasses, ZERO `flush_offline()`.
pub struct AudioPipeline {
    pub agc: SmoothHoldAgc,
    pub vad: SileroVad,
    pub kws_wake: KeywordSpotter,
    pub kws_cmd: KeywordSpotter,
    pub asr_live: Option<StreamingAsr>,

    // Preroll rings (256ms = 8 frames)
    standby_raw_preroll: VecDeque<Vec<f32>>,
    cmd_agc_preroll: VecDeque<Vec<f32>>,

    // Standby wake tracking
    standby_in_speech: bool,
    standby_speech_start: Option<Instant>,
    standby_peak_rms: f32,
    standby_peak_gain: f32,
    standby_woke_during_speech: bool,
    standby_speech_buf: Vec<f32>,
    wake_silence_frames: u32,
    last_wake_reset: Instant,

    // Command card tracking (preroll + 320ms silence -> 640ms tail flush)
    cmd_in_speech: bool,
    cmd_silence_frames: u32,
    ema_noise_rms: f32,
    last_caption_text: String,
    last_cmd_fire: Instant,
    cmd_flushed_idle: bool,
    pending_confirm_send_kws: Option<String>,
    pending_ordinal_kws: Vec<String>,
    pending_bot_kws: Vec<String>,
    pending_scroll_kws: Option<String>,
    pending_reply_kws: Option<String>,
    listening_kws_muted_until: Option<Instant>,
    card_audio_guard_until: Option<Instant>,
    card_guard_pending_reset: bool,

    // Fallback SenseVoiceSmall recording buffer (pre-recorded from 0ms of Listening until WeType confirmed active)
    fallback_buf: Vec<f32>,
    fallback_primed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardArbitrationOutcome {
    Command(String, &'static str),
    AmbiguousOrdinal,
    None,
}

fn is_irreversible_send_cmd(kw: &str) -> bool {
    matches!(kw, "发送" | "发出去" | "确认发送")
}

fn is_confirm_state(state_str: &str) -> bool {
    matches!(state_str, "preview_confirm" | "confirming_needs_you_reply")
}

fn is_ordinal_selection_cmd(kw: &str) -> bool {
    ordinal_keyword_index(kw).is_some()
}

/// Deterministic ASR-first arbitration for finalized card utterances (v6.0.2 + Bug 3 + P1-3):
/// 1) `StreamingAsr` via `parse_spoken_card_command` ALWAYS takes priority when it parses a valid command.
/// 2) Multi-candidate KWS ordinals NEVER blindly take "last wins": if both `#1` and `#2` appear without
///    explicit `#2` phonetic support in ASR, `#2` is strictly forbidden.
/// 3) When `StreamingAsr` produced non-empty text (e.g. `"这个"`, `"那个"`, `"分手怎么了"`), a KWS
///    ordinal fallback is ONLY accepted if ASR text contains corroborating digit/phonetic support
///    (`asr_supports_ordinal_index`) and no contradicting digit; otherwise returns `AmbiguousOrdinal`
///    instead of misrouting to the wrong (potentially high-risk) bot!
/// 4) Emits structured `ordinal_arbitration` JSONL audit event on every ordinal arbitration.
#[cfg(test)]
pub fn arbitrate_card_final_command(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_send_kws: Option<&str>,
    state_str: &str,
) -> CardArbitrationOutcome {
    arbitrate_card_final_command_full(asr_text, pending_ordinal_kws, &[], pending_send_kws, state_str)
}

#[cfg(test)]
pub fn arbitrate_card_final_command_full(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_bot_kws: &[String],
    pending_send_kws: Option<&str>,
    state_str: &str,
) -> CardArbitrationOutcome {
    arbitrate_card_final_command_v611_with_bots(
        asr_text,
        pending_ordinal_kws,
        pending_bot_kws,
        pending_send_kws,
        None,
        None,
        state_str,
        &[],
    )
}

#[cfg(test)]
pub fn arbitrate_card_final_command_v611(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_bot_kws: &[String],
    pending_send_kws: Option<&str>,
    pending_scroll_kws: Option<&str>,
    pending_reply_kws: Option<&str>,
    state_str: &str,
) -> CardArbitrationOutcome {
    arbitrate_card_final_command_v611_with_bots(
        asr_text,
        pending_ordinal_kws,
        pending_bot_kws,
        pending_send_kws,
        pending_scroll_kws,
        pending_reply_kws,
        state_str,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
pub fn arbitrate_card_final_command_v611_with_bots(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_bot_kws: &[String],
    pending_send_kws: Option<&str>,
    pending_scroll_kws: Option<&str>,
    pending_reply_kws: Option<&str>,
    state_str: &str,
    bots: &[BotEntry],
) -> CardArbitrationOutcome {
    if !asr_text.is_empty() {
        if let Some(cmd) = parse_spoken_card_command_with_bots(asr_text, state_str, bots) {
            if is_command_allowed_in_state(&cmd, state_str)
                && (!is_irreversible_send_cmd(&cmd) || !has_negation_or_edit_intent(asr_text))
            {
                if is_ordinal_selection_cmd(&cmd) || !pending_ordinal_kws.is_empty() {
                    logger::log_event(
                        "ordinal_arbitration",
                        json!({
                            "state": state_str,
                            "asr_text": asr_text,
                            "kws_candidates": pending_ordinal_kws,
                            "decision": cmd,
                            "reason": "streaming_asr_priority",
                        }),
                    );
                }
                return CardArbitrationOutcome::Command(cmd, "streaming_asr");
            }
        }
    }

    if !pending_ordinal_kws.is_empty() {
        let norm = crate::llama::strip_punct_and_space(asr_text);
        let norm_len = norm.chars().count();
        let digits = extract_mentioned_digits(&norm);

        // Deduplicate candidates by canonical index, preferring 3-char hits (e.g. "第一个") over 2-char
        let mut by_idx: Vec<(usize, String)> = Vec::new();
        for kw in pending_ordinal_kws {
            if let Some(idx) = ordinal_keyword_index(kw) {
                if let Some(existing) = by_idx.iter_mut().find(|(i, _)| *i == idx) {
                    if kw.chars().count() > existing.1.chars().count() {
                        existing.1 = kw.clone();
                    }
                } else {
                    by_idx.push((idx, kw.clone()));
                }
            }
        }

        // If #1 and #2 both fired in KWS without explicit #2 phonetic support in ASR, drop #2!
        let has_1 = by_idx.iter().any(|(i, _)| *i == 1);
        let has_2 = by_idx.iter().any(|(i, _)| *i == 2);
        if has_1 && has_2 && !asr_supports_ordinal_index(&norm, 2) {
            by_idx.retain(|(i, _)| *i != 2);
        }

        if by_idx.len() > 1 {
            logger::log_event(
                "ordinal_arbitration",
                json!({
                    "state": state_str,
                    "asr_text": asr_text,
                    "kws_candidates": pending_ordinal_kws,
                    "decision": "ambiguous_hint",
                    "reason": "multiple_conflicting_kws_ordinals",
                }),
            );
            return CardArbitrationOutcome::AmbiguousOrdinal;
        }

        if let Some((target_idx, ord_kw)) = by_idx.into_iter().next() {
            let contradicts = digits.iter().any(|&d| d != target_idx);
            let negation = has_negation_or_edit_intent(&norm);
            let has_open_prefix = matches!(state_str, "command_palette" | "reading_orca_chat")
                && has_open_window_prefix(asr_text);
            // P1-2: In reading_orca_chat, bare ordinals WITHOUT an open/switch prefix are NEVER allowed
            // (neither as bot selection nor as ambiguous ordinal hints).
            if state_str == "reading_orca_chat" && !has_open_prefix {
                return CardArbitrationOutcome::None;
            }
            let max_corrob_len = if has_open_prefix { 8 } else { 6 };
            let asr_corroborates = norm_len == 0
                || (norm_len <= max_corrob_len && asr_supports_ordinal_index(&norm, target_idx));
            if asr_corroborates && !contradicts && !negation {
                if has_open_prefix {
                    if (1..=6).contains(&target_idx) {
                        let open_cmd = format!("打开:{}", target_idx);
                        if is_command_allowed_in_state(&open_cmd, state_str) {
                            logger::log_event(
                                "ordinal_arbitration",
                                json!({
                                    "state": state_str,
                                    "asr_text": asr_text,
                                    "kws_candidates": pending_ordinal_kws,
                                    "decision": open_cmd,
                                    "reason": "asr_prefix_plus_kws_ordinal",
                                }),
                            );
                            return CardArbitrationOutcome::Command(
                                open_cmd,
                                "asr_prefix_plus_kws_ordinal",
                            );
                        }
                    }
                    // P1-1: Never fall back to selecting bot / launching WeType when open-window prefix was spoken!
                    return CardArbitrationOutcome::None;
                }
                if is_command_allowed_in_state(&ord_kw, state_str) {
                    logger::log_event(
                        "ordinal_arbitration",
                        json!({
                            "state": state_str,
                            "asr_text": asr_text,
                            "kws_candidates": pending_ordinal_kws,
                            "decision": ord_kw,
                            "reason": if norm_len == 0 { "kws_empty_asr_fallback" } else { "kws_corroborated_by_asr" },
                        }),
                    );
                    return CardArbitrationOutcome::Command(ord_kw, "kws_ordinal_tail_verified");
                }
            }
            if has_open_prefix {
                return CardArbitrationOutcome::None;
            }
            logger::log_event(
                "ordinal_arbitration",
                json!({
                    "state": state_str,
                    "asr_text": asr_text,
                    "kws_candidates": pending_ordinal_kws,
                    "decision": "rejected_ambiguous",
                    "reason": if contradicts {
                        "asr_digit_contradicts_kws"
                    } else if negation {
                        "negation_or_edit_intent"
                    } else {
                        "asr_text_lacks_ordinal_phonetic_support"
                    },
                }),
            );
            // If short ambiguous utterance like "这个" triggered an unsupported KWS ordinal,
            // give gentle retry hint rather than misrouting or staying silently broken.
            if !contradicts && !negation && norm_len <= 4 {
                return CardArbitrationOutcome::AmbiguousOrdinal;
            }
        }
    }

    if !pending_bot_kws.is_empty() && !has_negation_or_edit_intent(asr_text) {
        let mut uniq_bots: Vec<&str> = Vec::new();
        for kw in pending_bot_kws {
            let s = kw.as_str();
            if !uniq_bots.contains(&s) {
                uniq_bots.push(s);
            }
        }
        if uniq_bots.len() == 1 {
            let bkw = uniq_bots[0];
            if matches!(state_str, "command_palette" | "reading_orca_chat")
                && has_open_window_prefix(asr_text)
            {
                let target = bkw.strip_prefix("机器人:").unwrap_or(bkw).trim();
                if !target.is_empty() {
                    let okw = format!("打开:{}", target);
                    if is_command_allowed_in_state(&okw, state_str) {
                        return CardArbitrationOutcome::Command(
                            okw,
                            "asr_prefix_plus_kws_bot",
                        );
                    }
                }
            } else if !has_open_window_prefix(asr_text) && is_command_allowed_in_state(bkw, state_str)
            {
                return CardArbitrationOutcome::Command(
                    bkw.to_string(),
                    "kws_bot_tail_verified",
                );
            }
        }
    }

    if let Some(send_kw) = pending_send_kws {
        let norm_len = crate::llama::strip_punct_and_space(asr_text).chars().count();
        let clean_send =
            !has_negation_or_edit_intent(asr_text) && (norm_len == 0 || norm_len <= 6);
        if clean_send && is_command_allowed_in_state(send_kw, state_str) {
            return CardArbitrationOutcome::Command(send_kw.to_string(), "kws_cmd_tail_verified");
        }
        logger::log_event(
            "confirm_send_blocked_mid_sentence",
            json!({
                "state": state_str,
                "deferred_kw": send_kw,
                "full_utterance": asr_text,
            }),
        );
    }

    if let Some(skw) = pending_scroll_kws {
        let norm_len = crate::llama::strip_punct_and_space(asr_text).chars().count();
        if !has_negation_or_edit_intent(asr_text)
            && (norm_len == 0 || norm_len <= 6)
            && is_command_allowed_in_state(skw, state_str)
        {
            return CardArbitrationOutcome::Command(skw.to_string(), "kws_scroll_tail_verified");
        }
    }

    if let Some(rkw) = pending_reply_kws {
        let norm_len = crate::llama::strip_punct_and_space(asr_text).chars().count();
        if state_str == "reading_orca_chat"
            && !has_negation_or_edit_intent(asr_text)
            && !has_open_window_prefix(asr_text)
            && (norm_len == 0 || norm_len <= 4)
            && is_command_allowed_in_state(rkw, state_str)
        {
            return CardArbitrationOutcome::Command(rkw.to_string(), "kws_reply_tail_verified");
        }
    }

    CardArbitrationOutcome::None
}

impl AudioPipeline {
    pub fn new(
        cfg: &AppConfig,
        vad: SileroVad,
        kws_wake: KeywordSpotter,
        kws_cmd: KeywordSpotter,
        asr_live: Option<StreamingAsr>,
    ) -> Self {
        let now = Instant::now();
        Self {
            agc: SmoothHoldAgc::new(cfg),
            vad,
            kws_wake,
            kws_cmd,
            asr_live,
            standby_raw_preroll: VecDeque::with_capacity(PREROLL_FRAMES + 1),
            cmd_agc_preroll: VecDeque::with_capacity(PREROLL_FRAMES + 1),
            standby_in_speech: false,
            standby_speech_start: None,
            standby_peak_rms: 0.0,
            standby_peak_gain: 1.0,
            standby_woke_during_speech: false,
            standby_speech_buf: Vec::with_capacity(16000 * 4),
            wake_silence_frames: 0,
            last_wake_reset: now,
            cmd_in_speech: false,
            cmd_silence_frames: 0,
            ema_noise_rms: 0.00012,
            last_caption_text: String::new(),
            last_cmd_fire: now - Duration::from_secs(5),
            cmd_flushed_idle: true,
            pending_confirm_send_kws: None,
            pending_ordinal_kws: Vec::new(),
            pending_bot_kws: Vec::new(),
            pending_scroll_kws: None,
            pending_reply_kws: None,
            listening_kws_muted_until: None,
            card_audio_guard_until: None,
            card_guard_pending_reset: false,
            fallback_buf: Vec::new(),
            fallback_primed: false,
        }
    }

    pub fn reset_for_state_change(&mut self, reset_agc: bool) {
        self.vad.reset();
        self.kws_cmd.reset_stream();
        if let Some(ref mut asr) = self.asr_live {
            asr.reset();
        }
        if reset_agc {
            self.agc.reset();
            self.kws_wake.reset_stream();
        }
        self.cmd_in_speech = false;
        self.cmd_silence_frames = 0;
        self.cmd_flushed_idle = true;
        self.last_caption_text.clear();
        self.pending_confirm_send_kws = None;
        self.pending_ordinal_kws.clear();
        self.pending_bot_kws.clear();
        self.pending_scroll_kws = None;
        self.pending_reply_kws = None;
        self.cmd_agc_preroll.clear();
        self.standby_raw_preroll.clear();
        self.standby_in_speech = false;
        self.standby_speech_buf.clear();
        self.standby_woke_during_speech = false;
        self.card_audio_guard_until = None;
        self.card_guard_pending_reset = false;
    }

    /// Arm 500ms listening KWS mute (v6.0.1 Bug 1): resets `kws_cmd` and ignores WeType activation chime /
    /// trailing audio from the previous state while still recording `fallback_buf`.
    pub fn arm_listening_kws_mute(&mut self, now: Instant, dur: Duration) {
        self.kws_cmd.reset_stream();
        self.cmd_agc_preroll.clear();
        self.cmd_in_speech = false;
        self.cmd_silence_frames = 0;
        self.listening_kws_muted_until = Some(now + dur);
    }

    /// Arm 250ms interactive card entry guard (v6.0.1 Bug 2): clears `asr_live` + `preroll_ring` now
    /// and once more after 250ms so previous-state tail syllables ("同学"/"第一个" -> "个") never bleed in!
    pub fn arm_card_entry_guard(&mut self, now: Instant) {
        self.reset_for_state_change(false);
        self.card_audio_guard_until = Some(now + Duration::from_millis(250));
        self.card_guard_pending_reset = true;
    }

    pub fn clear_fallback_buffer(&mut self) {
        self.fallback_buf.clear();
        self.fallback_primed = false;
    }

    pub fn take_fallback_buffer(&mut self) -> Vec<f32> {
        self.fallback_primed = false;
        std::mem::take(&mut self.fallback_buf)
    }

    fn push_ring(ring: &mut VecDeque<Vec<f32>>, frame: &[f32]) {
        if ring.len() >= PREROLL_FRAMES {
            ring.pop_front();
        }
        ring.push_back(frame.to_vec());
    }

    /// Adaptive voice gate for command card states (uses decoupled VAD + EMA noise floor).
    fn is_adaptive_cmd_voice(&self, vad_sp: bool, raw_rms: f32) -> bool {
        if !vad_sp {
            return false;
        }
        let adaptive_floor = (self.ema_noise_rms * 1.45).clamp(0.00008, 0.00045);
        raw_rms >= adaptive_floor
    }

    /// The SINGLE production frame processor used by both live daemon and E2E verification!
    pub fn process_audio_frame(
        &mut self,
        frame: &[f32],
        now: Instant,
        ctx: &AudioPipelineContext<'_>,
    ) -> AudioFrameOutput {
        let (agc_frame, vad_frame, stats) = self.agc.process_frame(frame);

        // Decoupled low-gain (<= 6x) stream feeds Silero VAD (I-1: prevents noise-floor gluing!)
        self.vad.accept_waveform(&vad_frame);
        let vad_sp = self.vad.is_speech_detected();
        self.vad.drain_segments();

        if !vad_sp {
            self.ema_noise_rms =
                (self.ema_noise_rms * 0.96 + stats.raw_rms * 0.04).clamp(0.00003, 0.0005);
        }

        let mut action = AudioAction::None;
        let mut caption: Option<CaptionUpdate> = None;

        match ctx.state {
            VoiceState::Standby => {
                action = self.process_standby(frame, &agc_frame, &stats, vad_sp, now, ctx);
            }
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom => {
                action = self.process_listening(frame, &agc_frame, &stats, vad_sp, now, ctx);
            }
            VoiceState::CommandPalette
            | VoiceState::PreviewConfirm
            | VoiceState::ChoosingBot
            | VoiceState::ReviewingNeedsYou
            | VoiceState::ConfirmingNeedsYouReply
            | VoiceState::ReadingOrcaChat
            | VoiceState::Toast => {
                let (act, cap) = self.process_card_state(
                    &agc_frame,
                    &stats,
                    vad_sp,
                    now,
                    ctx.state.as_str(),
                    ctx.bots,
                );
                action = act;
                caption = cap;
            }
            _ => {
                // Enrolling or transient states handled separately; maintain preroll cleanly
                Self::push_ring(&mut self.standby_raw_preroll, frame);
            }
        }

        AudioFrameOutput {
            stats,
            vad_speech: vad_sp,
            action,
            caption,
        }
    }

    fn process_standby(
        &mut self,
        raw_frame: &[f32],
        agc_frame: &[f32],
        stats: &AudioChunkStats,
        vad_sp: bool,
        now: Instant,
        ctx: &AudioPipelineContext<'_>,
    ) -> AudioAction {
        if vad_sp {
            self.wake_silence_frames = 0;
            if !self.standby_in_speech {
                self.standby_in_speech = true;
                self.standby_speech_start = Some(now);
                self.standby_peak_rms = stats.raw_rms;
                self.standby_peak_gain = stats.agc_gain;
                self.standby_woke_during_speech = false;
                self.standby_speech_buf.clear();
                for pf in &self.standby_raw_preroll {
                    self.standby_speech_buf.extend_from_slice(pf);
                }
            } else {
                self.standby_peak_rms = self.standby_peak_rms.max(stats.raw_rms);
                self.standby_peak_gain = self.standby_peak_gain.max(stats.agc_gain);
            }
            if self.standby_speech_buf.len() < 16000 * 4 {
                self.standby_speech_buf.extend_from_slice(raw_frame);
            }
        } else {
            self.wake_silence_frames = self.wake_silence_frames.saturating_add(1);
            Self::push_ring(&mut self.standby_raw_preroll, raw_frame);

            if self.standby_in_speech {
                let dur_ms = self
                    .standby_speech_start
                    .map(|s| now.saturating_duration_since(s).as_millis() as u64)
                    .unwrap_or(0);
                let mut dtw_action = AudioAction::None;
                let mut dtw_log_info: Option<(String, Vec<f32>, f32, f32)> = None;

                if !self.standby_woke_during_speech && dur_ms >= 280 {
                    if let Some(prof) = ctx.enroll_profile {
                        let mr = prof.match_audio(&self.standby_speech_buf, self.standby_peak_rms);
                        if mr.matched {
                            dtw_action = AudioAction::WakeDtw {
                                hits: mr.hits,
                                avg_score: mr.avg_score,
                                max_score: mr.max_score,
                                threshold: mr.threshold,
                                raw_rms_peak: self.standby_peak_rms,
                                dur_ms,
                            };
                        } else {
                            dtw_log_info = Some((
                                mr.reject_reason,
                                mr.scores,
                                mr.max_score,
                                mr.threshold,
                            ));
                        }
                    }
                }

                if !self.standby_woke_during_speech
                    && matches!(dtw_action, AudioAction::None)
                    && dur_ms >= 250
                {
                    let (rej, scores, max_s, thr) = dtw_log_info
                        .unwrap_or_else(|| ("no_profile".to_string(), Vec::new(), 0.0, 0.0));
                    logger::log_event(
                        "standby_speech_no_wake",
                        json!({
                            "dur_ms": dur_ms,
                            "raw_rms_peak": self.standby_peak_rms,
                            "agc_gain_peak": self.standby_peak_gain,
                            "vad_detected": true,
                            "dtw_reject_reason": rej,
                            "dtw_scores": scores,
                            "dtw_max": max_s,
                            "dtw_threshold": thr,
                        }),
                    );
                }

                self.standby_in_speech = false;
                self.standby_speech_buf.clear();
                if !matches!(dtw_action, AudioAction::None) {
                    self.kws_wake.reset_stream();
                    self.last_wake_reset = now;
                    return dtw_action;
                }
            }

            // Invariant I-1: ONLY reset kws_wake after >= 1.2s continuous silence (38 frames) AND >= 3s since last reset!
            if self.wake_silence_frames >= 38
                && now.saturating_duration_since(self.last_wake_reset) >= Duration::from_secs(3)
            {
                self.kws_wake.reset_stream();
                self.last_wake_reset = now;
            }
        }

        // Hands-free settings hide in Standby when SettingsWindow is open
        if ctx.settings_visible {
            let real_voice = self.is_adaptive_cmd_voice(vad_sp, stats.raw_rms);
            if real_voice {
                if !self.cmd_in_speech {
                    self.cmd_in_speech = true;
                    for pf in &self.cmd_agc_preroll {
                        let _ = self.kws_cmd.accept_and_decode(pf);
                    }
                }
                self.cmd_silence_frames = 0;
                if let Some(hit) = self.kws_cmd.accept_and_decode(agc_frame) {
                    if hit == "关闭" {
                        self.kws_cmd.reset_stream();
                        self.cmd_in_speech = false;
                        return AudioAction::SettingsVoiceHide { keyword: hit };
                    }
                }
            } else if self.cmd_in_speech {
                self.cmd_silence_frames += 1;
                if let Some(hit) = self.kws_cmd.accept_and_decode(agc_frame) {
                    if hit == "关闭" {
                        self.kws_cmd.reset_stream();
                        self.cmd_in_speech = false;
                        return AudioAction::SettingsVoiceHide { keyword: hit };
                    }
                }
                if self.cmd_silence_frames >= CMD_SILENCE_FLUSH_FRAMES {
                    let tail = vec![0.0f32; CMD_TAIL_FLUSH_SAMPLES];
                    let hit = self.kws_cmd.accept_and_decode(&tail);
                    self.kws_cmd.reset_stream();
                    self.cmd_in_speech = false;
                    self.cmd_silence_frames = 0;
                    if hit.as_deref() == Some("关闭") {
                        return AudioAction::SettingsVoiceHide {
                            keyword: "关闭".to_string(),
                        };
                    }
                }
            } else {
                Self::push_ring(&mut self.cmd_agc_preroll, agc_frame);
            }
        }

        // Channel A: Fast streaming Zipformer KWS (~40ms)
        if let Some(hit) = self.kws_wake.accept_and_decode(agc_frame) {
            self.standby_woke_during_speech = true;
            self.standby_in_speech = false;
            self.standby_speech_buf.clear();
            self.kws_wake.reset_stream();
            self.last_wake_reset = now;
            return AudioAction::WakeKws {
                keyword: hit,
                raw_rms: stats.raw_rms,
                agc_gain: stats.agc_gain,
            };
        }

        AudioAction::None
    }

    fn process_listening(
        &mut self,
        raw_frame: &[f32],
        agc_frame: &[f32],
        stats: &AudioChunkStats,
        vad_sp: bool,
        now: Instant,
        ctx: &AudioPipelineContext<'_>,
    ) -> AudioAction {
        // Capture audio for local SenseVoiceSmall fallback when active
        if ctx.fallback_asr_recording {
            if !self.fallback_primed {
                self.fallback_primed = true;
                for pf in &self.standby_raw_preroll {
                    self.fallback_buf.extend_from_slice(pf);
                }
            }
            if self.fallback_buf.len() < FALLBACK_MAX_SAMPLES {
                self.fallback_buf.extend_from_slice(raw_frame);
            }
        } else {
            Self::push_ring(&mut self.standby_raw_preroll, raw_frame);
        }

        // v6.0.1 Bug 1: Respect 500ms listening KWS mute window (WeType chime / transition tail guard)
        if let Some(until) = self.listening_kws_muted_until {
            if now < until {
                return AudioAction::None;
            }
            self.listening_kws_muted_until = None;
            self.kws_cmd.reset_stream();
            self.cmd_agc_preroll.clear();
            self.cmd_in_speech = false;
            self.cmd_silence_frames = 0;
        }

        let state_str = ctx.state.as_str();
        let real_voice = self.is_adaptive_cmd_voice(vad_sp, stats.raw_rms);
        let mut hit: Option<String> = None;

        if real_voice {
            if !self.cmd_in_speech {
                self.cmd_in_speech = true;
                self.cmd_flushed_idle = false;
                for pf in &self.cmd_agc_preroll {
                    if hit.is_none() {
                        hit = self.kws_cmd.accept_and_decode(pf);
                    }
                }
            }
            self.cmd_silence_frames = 0;
            if hit.is_none() {
                hit = self.kws_cmd.accept_and_decode(agc_frame);
            }
        } else if self.cmd_in_speech {
            self.cmd_silence_frames += 1;
            hit = self.kws_cmd.accept_and_decode(agc_frame);
            if hit.is_none() && self.cmd_silence_frames >= CMD_SILENCE_FLUSH_FRAMES {
                let tail = vec![0.0f32; CMD_TAIL_FLUSH_SAMPLES];
                hit = self.kws_cmd.accept_and_decode(&tail);
                self.kws_cmd.reset_stream();
                self.cmd_in_speech = false;
                self.cmd_silence_frames = 0;
                self.cmd_flushed_idle = true;
            }
        } else {
            Self::push_ring(&mut self.cmd_agc_preroll, agc_frame);
        }

        if let Some(kw) = hit {
            if is_command_allowed_in_state(&kw, state_str)
                && now.saturating_duration_since(self.last_cmd_fire) >= Duration::from_millis(650)
            {
                self.last_cmd_fire = now;
                self.kws_cmd.reset_stream();
                self.cmd_in_speech = false;
                self.cmd_silence_frames = 0;
                return AudioAction::ListeningFastCommand { keyword: kw };
            }
        }

        AudioAction::None
    }

    /// Unified KWS classification for all 4 decode points in `process_card_state` (P1-1 + P1-2):
    /// - Captures raw ordinal & bot-name hits in `reading_orca_chat` BEFORE whitelist filtering so
    ///   hybrid open-bot arbitration (`打开医号`+@第一个, `切到`+@开发助手) is active.
    /// - Defers `@回复` in `reading_orca_chat` to `tail_flushed` with negation/length guards so
    ///   `不要回复 / 别回复 / 先别回复 / 看看他的回复` NEVER steal focus or launch WeType!
    fn capture_card_kws_hit(
        &mut self,
        h: String,
        state_str: &str,
        confirm_mode: bool,
        defer_bot_kws: bool,
        defer_scroll_kws: bool,
    ) -> Option<String> {
        if state_str == "reading_orca_chat" {
            if is_ordinal_selection_cmd(&h) {
                self.pending_ordinal_kws.push(h);
                return None;
            }
            if is_bot_name_command(&h) {
                self.pending_bot_kws.push(h);
                return None;
            }
        }
        if !is_command_allowed_in_state(&h, state_str) {
            return None;
        }
        if confirm_mode && is_irreversible_send_cmd(&h) {
            self.pending_confirm_send_kws = Some(h);
            None
        } else if is_ordinal_selection_cmd(&h) {
            self.pending_ordinal_kws.push(h);
            None
        } else if defer_bot_kws && is_bot_name_command(&h) {
            self.pending_bot_kws.push(h);
            None
        } else if defer_scroll_kws && is_scroll_command(&h) {
            self.pending_scroll_kws = Some(h);
            None
        } else if state_str == "reading_orca_chat" && h == "回复" {
            self.pending_reply_kws = Some(h);
            None
        } else {
            Some(h)
        }
    }

    /// Production card-state Dual-Engine (KWS + Streaming ASR) with:
    /// - 256ms (8-frame) preroll ring buffer
    /// - 320ms silence -> 640ms (20-frame) deterministic tail flush
    /// - Display-only partial captions; command parsing ONLY on finalized endpoint/tail flush!
    /// - State-scoped whitelist BEFORE consuming cooldown!
    fn process_card_state(
        &mut self,
        agc_frame: &[f32],
        stats: &AudioChunkStats,
        vad_sp: bool,
        now: Instant,
        state_str: &str,
        bots: &[BotEntry],
    ) -> (AudioAction, Option<CaptionUpdate>) {
        // v6.0.1 Bug 2: 250ms card-entry protection window swallows previous-state tail syllables
        // (e.g. "同学"/"第一个" trailing into next state as "个"), then resets ASR + preroll cleanly.
        if let Some(until) = self.card_audio_guard_until {
            if now < until {
                return (AudioAction::None, None);
            }
            self.card_audio_guard_until = None;
            if self.card_guard_pending_reset {
                self.card_guard_pending_reset = false;
                self.kws_cmd.reset_stream();
                if let Some(ref mut asr) = self.asr_live {
                    asr.reset();
                }
                self.cmd_agc_preroll.clear();
                self.cmd_in_speech = false;
                self.cmd_silence_frames = 0;
                self.last_caption_text.clear();
                self.pending_confirm_send_kws = None;
                self.pending_ordinal_kws.clear();
                self.pending_bot_kws.clear();
                self.pending_scroll_kws = None;
                self.pending_reply_kws = None;
            }
        }

        let real_voice = self.is_adaptive_cmd_voice(vad_sp, stats.raw_rms);
        let rms_vis = stats.raw_rms * stats.agc_gain;
        let cooldown_ok =
            now.saturating_duration_since(self.last_cmd_fire) >= Duration::from_millis(650);

        let mut kws_hit: Option<String> = None;
        let mut asr_text = String::new();
        let mut asr_final = false;
        let mut tail_flushed = false;
        let confirm_mode = is_confirm_state(state_str);
        let defer_bot_kws = matches!(
            state_str,
            "command_palette" | "choosing_bot" | "reading_orca_chat"
        );
        let defer_scroll_kws = matches!(state_str, "command_palette" | "reading_orca_chat");

        if real_voice {
            if !self.cmd_in_speech {
                self.cmd_in_speech = true;
                self.cmd_flushed_idle = false;
                self.pending_confirm_send_kws = None;
                self.pending_ordinal_kws.clear();
                self.pending_bot_kws.clear();
                self.pending_scroll_kws = None;
                self.pending_reply_kws = None;
                // Feed 256ms preroll ring FIRST so Zipformer never loses initial consonants!
                let preroll: Vec<Vec<f32>> = self.cmd_agc_preroll.iter().cloned().collect();
                for pf in &preroll {
                    if kws_hit.is_none() {
                        if let Some(h) = self.kws_cmd.accept_and_decode(pf) {
                            kws_hit = self.capture_card_kws_hit(
                                h,
                                state_str,
                                confirm_mode,
                                defer_bot_kws,
                                defer_scroll_kws,
                            );
                        }
                    }
                    if let Some(ref mut asr) = self.asr_live {
                        let (t, ep) = asr.accept_and_decode(pf);
                        if !t.is_empty() {
                            asr_text = t;
                        }
                        if ep {
                            asr_final = true;
                        }
                    }
                }
            }
            self.cmd_silence_frames = 0;
            if kws_hit.is_none() {
                if let Some(h) = self.kws_cmd.accept_and_decode(agc_frame) {
                    kws_hit = self.capture_card_kws_hit(
                        h,
                        state_str,
                        confirm_mode,
                        defer_bot_kws,
                        defer_scroll_kws,
                    );
                }
            }
            if let Some(ref mut asr) = self.asr_live {
                let (t, ep) = asr.accept_and_decode(agc_frame);
                if !t.is_empty() {
                    asr_text = t;
                }
                if ep {
                    asr_final = true;
                }
            }
        } else if self.cmd_in_speech {
            self.cmd_silence_frames += 1;
            if let Some(h) = self.kws_cmd.accept_and_decode(agc_frame) {
                kws_hit = self.capture_card_kws_hit(
                    h,
                    state_str,
                    confirm_mode,
                    defer_bot_kws,
                    defer_scroll_kws,
                );
            }
            if let Some(ref mut asr) = self.asr_live {
                let (t, ep) = asr.accept_and_decode(agc_frame);
                if !t.is_empty() {
                    asr_text = t;
                }
                if ep {
                    asr_final = true;
                }
            }

            // Deterministic 640ms (20-frame) tail flush after 320ms silence!
            if self.cmd_silence_frames >= CMD_SILENCE_FLUSH_FRAMES {
                let tail = vec![0.0f32; CMD_TAIL_FLUSH_SAMPLES];
                if kws_hit.is_none() {
                    if let Some(h) = self.kws_cmd.accept_and_decode(&tail) {
                        kws_hit = self.capture_card_kws_hit(
                            h,
                            state_str,
                            confirm_mode,
                            defer_bot_kws,
                            defer_scroll_kws,
                        );
                    }
                }
                if let Some(ref mut asr) = self.asr_live {
                    let (t, _) = asr.accept_and_decode(&tail);
                    if !t.is_empty() {
                        asr_text = t;
                    }
                    asr.reset();
                }
                self.kws_cmd.reset_stream();
                self.cmd_in_speech = false;
                self.cmd_silence_frames = 0;
                self.cmd_flushed_idle = true;
                asr_final = true;
                tail_flushed = true;
            }
        } else {
            Self::push_ring(&mut self.cmd_agc_preroll, agc_frame);
            if !self.cmd_flushed_idle {
                self.kws_cmd.reset_stream();
                if let Some(ref mut asr) = self.asr_live {
                    asr.reset();
                }
                self.last_caption_text.clear();
                self.pending_confirm_send_kws = None;
                self.pending_ordinal_kws.clear();
                self.pending_bot_kws.clear();
                self.pending_scroll_kws = None;
                self.pending_reply_kws = None;
                self.cmd_flushed_idle = true;
            }
        }

        // Priority 1: Safe non-ordinal, non-bot-name, non-scroll, non-reply, non-irreversible-send KWS hit
        if let Some(kw) = kws_hit {
            if cooldown_ok {
                self.last_cmd_fire = now;
                let display = if !asr_text.is_empty() {
                    asr_text.clone()
                } else {
                    kw.clone()
                };
                self.kws_cmd.reset_stream();
                if let Some(ref mut asr) = self.asr_live {
                    asr.reset();
                }
                self.cmd_in_speech = false;
                self.cmd_silence_frames = 0;
                self.last_caption_text.clear();
                self.pending_confirm_send_kws = None;
                self.pending_ordinal_kws.clear();
                self.pending_bot_kws.clear();
                self.pending_scroll_kws = None;
                self.pending_reply_kws = None;
                return (
                    AudioAction::CardCommand {
                        keyword: kw,
                        spoken_display: display.clone(),
                        source: "kws_cmd",
                    },
                    Some(CaptionUpdate {
                        text: display,
                        is_final: true,
                        rms_level: rms_vis,
                    }),
                );
            }
        }

        // Priority 2: Finalized utterance arbitration (ASR-first for scroll, reply, open-bot, ordinals, bot-names, confirm-send!)
        let final_utterance = if !asr_text.is_empty() {
            asr_text.clone()
        } else if tail_flushed {
            self.last_caption_text.clone()
        } else {
            String::new()
        };

        if tail_flushed && cooldown_ok {
            let pend_ords = std::mem::take(&mut self.pending_ordinal_kws);
            let pend_bots = std::mem::take(&mut self.pending_bot_kws);
            let pend_scroll = self.pending_scroll_kws.take();
            let pend_reply = self.pending_reply_kws.take();
            let pend_send = self.pending_confirm_send_kws.take();
            match arbitrate_card_final_command_v611_with_bots(
                &final_utterance,
                &pend_ords,
                &pend_bots,
                pend_send.as_deref(),
                pend_scroll.as_deref(),
                pend_reply.as_deref(),
                state_str,
                bots,
            ) {
                CardArbitrationOutcome::Command(cmd, src) => {
                    self.last_cmd_fire = now;
                    let display = if !final_utterance.is_empty() {
                        final_utterance
                    } else {
                        cmd.clone()
                    };
                    self.last_caption_text.clear();
                    return (
                        AudioAction::CardCommand {
                            keyword: cmd,
                            spoken_display: display.clone(),
                            source: src,
                        },
                        Some(CaptionUpdate {
                            text: display,
                            is_final: true,
                            rms_level: rms_vis,
                        }),
                    );
                }
                CardArbitrationOutcome::AmbiguousOrdinal => {
                    self.last_caption_text.clear();
                    return (
                        AudioAction::AmbiguousOrdinalHint {
                            spoken_display: final_utterance,
                        },
                        None,
                    );
                }
                CardArbitrationOutcome::None => {}
            }
        }

        if !asr_text.is_empty() {
            if asr_text != self.last_caption_text || asr_final {
                self.last_caption_text = if tail_flushed {
                    String::new()
                } else {
                    asr_text.clone()
                };
                return (
                    AudioAction::None,
                    Some(CaptionUpdate {
                        text: asr_text,
                        is_final: tail_flushed,
                        rms_level: rms_vis,
                    }),
                );
            }
        } else if tail_flushed {
            self.last_caption_text.clear();
        }

        (AudioAction::None, None)
    }
}
