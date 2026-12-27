use crate::app_control::{correct_bar_scroll, is_app_reading_state};
use crate::app_retry::{
    worth_retry, AppRetry, FinishedRetry, RetryGate, UTTERANCE_CAP_SAMPLES,
};
use crate::app_switch::{arbitrate_switch, SwitchArbitration, SwitchCatalog};
use crate::audio::{AudioChunkStats, SmoothHoldAgc, FRAME_SAMPLES};
use crate::card_arbitration::{
    arbitrate_card_final_command_v613_with_bots, is_confirm_state, is_irreversible_send_cmd,
    is_ordinal_selection_cmd,
};
#[cfg(test)]
pub use crate::card_arbitration::{
    arbitrate_card_final_command, arbitrate_card_final_command_full,
    arbitrate_card_final_command_v611, arbitrate_card_final_command_v612,
    arbitrate_card_final_command_v613,
};
pub use crate::card_arbitration::CardArbitrationOutcome;
use crate::cmd_enrollment::{CommandEnrollmentProfile, CMD_DTW_MIN_RMS};
use crate::command_parser::{
    is_bot_name_command, is_command_allowed_in_state, is_scroll_command,
};
use crate::config::AppConfig;
use crate::enrollment::EnrollmentProfile;
use crate::logger;
use crate::orca_cli::BotEntry;
use crate::sherpa_ffi::{KeywordSpotter, SileroVad, StreamingAsr};
use crate::state_machine::VoiceState;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 256ms preroll ring buffer (8 frames * 512 samples @ 16kHz).
pub const PREROLL_FRAMES: usize = 8;
/// 320ms silence (10 frames) triggers 640ms (20 frames = 10240 zeros) deterministic tail flush!
pub const CMD_SILENCE_FLUSH_FRAMES: u32 = 10;
pub const CMD_TAIL_FLUSH_SAMPLES: usize = 20 * FRAME_SAMPLES; // 640ms
/// Default card entry tail-bleed guard (250ms) and PreviewConfirm/ConfirmingNeedsYouReply guard (800ms, v6.2.0).
pub const CARD_ENTRY_GUARD_MS: u64 = 250;
pub const CONFIRM_ENTRY_GUARD_MS: u64 = 800;
const FALLBACK_MAX_SAMPLES: usize = 16000 * 45;

#[derive(Debug, Clone)]
pub struct AudioPipelineContext<'a> {
    pub state: VoiceState,
    pub settings_visible: bool,
    pub fallback_asr_recording: bool,
    pub enroll_profile: Option<&'a EnrollmentProfile>,
    pub cmd_enroll_profile: Option<&'a CommandEnrollmentProfile>,
    pub high_risk_confirm: bool,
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
    pending_switch_kws: Option<String>,
    pending_close_kws: Option<String>,
    /// v6.3.0: app-switch KWS hit (`软件:<id>`); corroborates the final ASR text, never fires alone.
    pending_app_kws: Option<String>,
    pub switch_catalog: Arc<SwitchCatalog>,
    /// v6.3.0: an unmatched short utterance waiting for the second transcription.
    app_retry: Option<AppRetry>,
    retry_gate: RetryGate,
    cmd_utterance_buf: Vec<f32>,
    cmd_speech_peak_rms: f32,
    listening_kws_muted_until: Option<Instant>,
    card_audio_guard_until: Option<Instant>,
    card_guard_pending_reset: bool,

    // Fallback SenseVoiceSmall recording buffer (pre-recorded from 0ms of Listening until WeType confirmed active)
    fallback_buf: Vec<f32>,
    fallback_primed: bool,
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
            pending_switch_kws: None,
            pending_close_kws: None,
            pending_app_kws: None,
            switch_catalog: Arc::new(SwitchCatalog::default()),
            app_retry: None,
            retry_gate: RetryGate::default(),
            cmd_utterance_buf: Vec::with_capacity(16000 * 3),
            cmd_speech_peak_rms: 0.0,
            listening_kws_muted_until: None,
            card_audio_guard_until: None,
            card_guard_pending_reset: false,
            fallback_buf: Vec::new(),
            fallback_primed: false,
        }
    }

    fn clear_pending_card_state(&mut self) {
        self.last_caption_text.clear();
        self.pending_confirm_send_kws = None;
        self.pending_ordinal_kws.clear();
        self.pending_bot_kws.clear();
        self.pending_scroll_kws = None;
        self.pending_reply_kws = None;
        self.pending_switch_kws = None;
        self.pending_close_kws = None;
        self.pending_app_kws = None;
        self.cmd_utterance_buf.clear();
        self.cmd_speech_peak_rms = 0.0;
    }

    pub fn take_app_retry(&mut self) -> Option<AppRetry> {
        self.app_retry.take()
    }

    pub fn park_app_retry(&mut self, done: FinishedRetry) {
        self.retry_gate.park(done);
    }

    /// Call after every processed frame.
    pub fn take_ready_app_retry(&mut self) -> Option<FinishedRetry> {
        let busy = self.cmd_in_speech || !self.last_caption_text.is_empty();
        self.retry_gate.take_ready(busy)
    }

    /// Nothing was said after utterance `seq` and nobody is speaking now.
    pub fn is_idle_since(&self, seq: u64) -> bool {
        self.retry_gate.seq() == seq && !self.cmd_in_speech && self.last_caption_text.is_empty()
    }

    pub fn reset_for_state_change(&mut self, reset_agc: bool) {
        self.app_retry = None;
        self.retry_gate.invalidate();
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
        self.clear_pending_card_state();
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

    /// Arm interactive card entry guard (`ms` ms): clears `asr_live` + `preroll_ring` now
    /// and once more after `ms` so previous-state tail syllables never bleed into the next card!
    pub fn arm_card_entry_guard_ms(&mut self, now: Instant, ms: u64) {
        self.reset_for_state_change(false);
        self.card_audio_guard_until = Some(now + Duration::from_millis(ms));
        self.card_guard_pending_reset = true;
    }

    /// Arm standard 250ms interactive card entry guard.
    pub fn arm_card_entry_guard(&mut self, now: Instant) {
        self.arm_card_entry_guard_ms(now, CARD_ENTRY_GUARD_MS);
    }

    /// Arm 800ms confirmation entry guard for `PreviewConfirm` / `ConfirmingNeedsYouReply` (v6.2.0)
    /// so trailing dictation audio NEVER bleeds into confirmation cards.
    pub fn arm_confirm_entry_guard(&mut self, now: Instant) {
        self.arm_card_entry_guard_ms(now, CONFIRM_ENTRY_GUARD_MS);
    }

    /// Choose 800ms guard for confirmation states or 250ms guard for other interactive cards.
    pub fn arm_entry_guard_for_state(&mut self, state: VoiceState, now: Instant) {
        self.arm_card_entry_guard_ms(now, card_entry_guard_ms_for_state(state));
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn is_card_guard_active(&self, now: Instant) -> bool {
        self.card_audio_guard_until
            .map(|until| now < until)
            .unwrap_or(false)
    }
}

/// Deterministic entry guard duration: 800ms for confirmation states (`PreviewConfirm` /
/// `ConfirmingNeedsYouReply`), 250ms for other interactive cards.
pub fn card_entry_guard_ms_for_state(state: VoiceState) -> u64 {
    if matches!(
        state,
        VoiceState::PreviewConfirm | VoiceState::ConfirmingNeedsYouReply
    ) {
        CONFIRM_ENTRY_GUARD_MS
    } else {
        CARD_ENTRY_GUARD_MS
    }
}

impl AudioPipeline {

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
        self.retry_gate.on_frame(vad_sp, stats.raw_rms);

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
            | VoiceState::ChoosingBotToOpen
            | VoiceState::ReviewingNeedsYou
            | VoiceState::ConfirmingNeedsYouReply
            | VoiceState::ReadingOrcaChat
            | VoiceState::ReadingApp(_)
            | VoiceState::Toast => {
                let (act, cap) =
                    self.process_card_state(frame, &agc_frame, &stats, vad_sp, now, ctx);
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
        if let Some(cmd) = self.switch_catalog.command_for_kws(&h) {
            if is_command_allowed_in_state(&cmd, state_str) {
                self.pending_app_kws = Some(cmd);
            }
            return None;
        }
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
        } else if matches!(state_str, "command_palette" | "reading_orca_chat")
            && matches!(h.as_str(), "切换机器人" | "换机器人")
        {
            // P1-2: Defer switch-bot KWS to tail_flushed so negation & CommandPalette "换一个" NEVER misfire!
            self.pending_switch_kws = Some(h);
            None
        } else if (matches!(state_str, "reading_orca_chat" | "reviewing_needs_you")
            || is_app_reading_state(state_str))
            && matches!(h.as_str(), "算了" | "退出" | "取消")
        {
            // v6.1.3: Defer 2-char close KWS in reading states to tail_flushed (prevents false exit!)
            self.pending_close_kws = Some(h);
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
        raw_frame: &[f32],
        agc_frame: &[f32],
        stats: &AudioChunkStats,
        vad_sp: bool,
        now: Instant,
        ctx: &AudioPipelineContext<'_>,
    ) -> (AudioAction, Option<CaptionUpdate>) {
        let state_str = ctx.state.as_str();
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
                self.standby_raw_preroll.clear();
                self.cmd_in_speech = false;
                self.cmd_silence_frames = 0;
                self.clear_pending_card_state();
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
            "command_palette" | "choosing_bot" | "choosing_bot_to_open" | "reading_orca_chat"
        );
        let defer_scroll_kws = matches!(
            state_str,
            "command_palette" | "reading_orca_chat" | "reviewing_needs_you"
        ) || is_app_reading_state(state_str);

        if real_voice {
            if !self.cmd_in_speech {
                self.cmd_in_speech = true;
                self.cmd_flushed_idle = false;
                self.retry_gate.begin_sentence(now);
                self.clear_pending_card_state();
                for rf in &self.standby_raw_preroll {
                    self.cmd_utterance_buf.extend_from_slice(rf);
                }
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
            self.cmd_speech_peak_rms = self.cmd_speech_peak_rms.max(stats.raw_rms);
            if self.cmd_utterance_buf.len() < UTTERANCE_CAP_SAMPLES {
                self.cmd_utterance_buf.extend_from_slice(raw_frame);
            }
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
            if self.cmd_utterance_buf.len() < UTTERANCE_CAP_SAMPLES {
                self.cmd_utterance_buf.extend_from_slice(raw_frame);
            }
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
            Self::push_ring(&mut self.standby_raw_preroll, raw_frame);
            if !self.cmd_flushed_idle {
                self.kws_cmd.reset_stream();
                if let Some(ref mut asr) = self.asr_live {
                    asr.reset();
                }
                self.clear_pending_card_state();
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
                self.clear_pending_card_state();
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

        // Priority 2: Finalized utterance arbitration (ASR-first + v6.1.2 single-char energy guard + personal DTW rescue!)
        let final_utterance = if !asr_text.is_empty() {
            asr_text.clone()
        } else if tail_flushed {
            self.last_caption_text.clone()
        } else {
            String::new()
        };

        if tail_flushed {
            self.app_retry = None;
            self.retry_gate.end_sentence(&final_utterance, now);
        }
        if tail_flushed && cooldown_ok {
            let pend_ords = std::mem::take(&mut self.pending_ordinal_kws);
            let pend_bots = std::mem::take(&mut self.pending_bot_kws);
            let pend_scroll = self.pending_scroll_kws.take();
            let pend_reply = self.pending_reply_kws.take();
            let pend_switch = self.pending_switch_kws.take();
            let pend_close = self.pending_close_kws.take();
            let pend_send = self.pending_confirm_send_kws.take();
            let utter_pcm = std::mem::take(&mut self.cmd_utterance_buf);
            let peak_rms = self.cmd_speech_peak_rms;
            self.cmd_speech_peak_rms = 0.0;

            let pend_app = self.pending_app_kws.take();
            let switch_arb = arbitrate_switch(
                &final_utterance,
                pend_app.as_deref(),
                state_str,
                &self.switch_catalog,
                ctx.bots,
            );
            // 「别」 … pause … 「切浏览器」: the second half alone must not act.
            let switch_arb = match switch_arb {
                SwitchArbitration::Command(..) if self.retry_gate.is_held() => {
                    SwitchArbitration::Block
                }
                other => other,
            };
            let vetoed = switch_arb == SwitchArbitration::Block;
            let switch_blocked = vetoed || switch_arb == SwitchArbitration::Unclear;
            let mut arb = match switch_arb {
                SwitchArbitration::Command(cmd, src) => CardArbitrationOutcome::Command(cmd, src),
                SwitchArbitration::Block | SwitchArbitration::Unclear => CardArbitrationOutcome::None,
                SwitchArbitration::Pass => arbitrate_card_final_command_v613_with_bots(
                    &final_utterance,
                    &pend_ords,
                    &pend_bots,
                    pend_send.as_deref(),
                    pend_scroll.as_deref(),
                    pend_reply.as_deref(),
                    pend_switch.as_deref(),
                    pend_close.as_deref(),
                    state_str,
                    ctx.bots,
                ),
            };
            if let CardArbitrationOutcome::Command(ref cmd, _) = arb {
                if let Some(top) = correct_bar_scroll(cmd, pend_scroll.as_deref(), state_str) {
                    arb = CardArbitrationOutcome::Command(top.to_string(), "kws_top_over_bottom");
                }
            }
            // v6.1.2 Single-char 上/下 room-hum energy guard (blocks 1-char noise artifacts < 0.0012 RMS)
            if let CardArbitrationOutcome::Command(ref cmd, "streaming_asr") = arb {
                let norm = crate::llama::strip_punct_and_space(&final_utterance);
                if matches!(norm.as_str(), "上" | "下")
                    && matches!(cmd.as_str(), "往上滚" | "往下滚")
                    && peak_rms < CMD_DTW_MIN_RMS
                {
                    arb = CardArbitrationOutcome::None;
                }
            }
            // v6.2.0 Personal 11-navigation-command DTW rescue (NEVER triggers any send command!)
            if !switch_blocked
                && matches!(
                    arb,
                    CardArbitrationOutcome::None | CardArbitrationOutcome::AmbiguousOrdinal
                )
            {
                if let Some(cprof) = ctx.cmd_enroll_profile {
                    if !cprof.is_empty() {
                        let ev = cprof.match_utterance(
                            &utter_pcm,
                            state_str,
                            &final_utterance,
                            ctx.high_risk_confirm,
                        );
                        if ev.accepted {
                            if let Some(best_cmd) = ev.best_cmd {
                                if !is_irreversible_send_cmd(&best_cmd) {
                                    arb = CardArbitrationOutcome::Command(
                                        best_cmd,
                                        "cmd_dtw_personal",
                                    );
                                }
                            }
                        }
                    }
                }
            }
            match arb {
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
                CardArbitrationOutcome::None => {
                    if !vetoed
                        && !self.retry_gate.is_held()
                        && worth_retry(
                            &final_utterance,
                            state_str,
                            utter_pcm.len(),
                            &self.switch_catalog,
                        )
                    {
                        self.app_retry = Some(AppRetry {
                            seq: self.retry_gate.seq(),
                            state: ctx.state,
                            heard: final_utterance,
                            kws: pend_app,
                            samples: utter_pcm,
                        });
                    }
                }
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
