//! Every card ends by itself: idle limits and recovery from answers that never came.
use super::{VoiceState, VoiceStateMachine};
use crate::logger;
use serde_json::json;
use std::time::{Duration, Instant};

const WETYPE_FINAL_WAIT_TIMEOUT_SECS: f32 = 3.0;
const FALLBACK_ASR_TIMEOUT_SECS: f32 = 15.0;
const ENROLLING_TIMEOUT_SECS: u64 = 60;
const COMMAND_PALETTE_IDLE_SECS: u64 = 60;
const LOADING_NEEDS_YOU_TIMEOUT_SECS: u64 = 8;
const REVIEWING_NEEDS_YOU_IDLE_SECS: u64 = 180;
const PROCESSING_TIMEOUT_SECS: u64 = 25;
const CHOOSING_BOT_IDLE_SECS: u64 = 90;
const CONFIRM_IDLE_SECS: u64 = 120;
const SENDING_TIMEOUT_SECS: u64 = 12;
const OPENING_BOT_TIMEOUT_SECS: u64 = 6;
const READING_ORCA_IDLE_SECS: u64 = 35;
const CHOOSING_BOT_TO_OPEN_IDLE_SECS: u64 = 60;

impl VoiceStateMachine {
    pub fn tick(&mut self, vad_speech_only: bool) -> (bool, Option<String>) {
        self.tick_at(Instant::now(), vad_speech_only)
    }

    /// Deterministic all-state watchdog tick (P0-4, CE-3):
    /// - Independent 3.0s recovery timeout AFTER `wetype_release_requested == true`
    /// - Watchdogs for EVERY non-Standby state so nothing can ever deadlock!
    pub fn tick_at(&mut self, now: Instant, vad_speech_only: bool) -> (bool, Option<String>) {
        let mut changed = false;
        let mut release_reason: Option<String> = None;

        if matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) && self.wetype_active
        {
            let dt_ms = self
                .last_tick_at
                .map(|prev| now.saturating_duration_since(prev).as_millis() as u64)
                .unwrap_or(50)
                .clamp(10, 250);
            self.last_tick_at = Some(now);

            // INDEPENDENT hard recovery after wetype_release_requested:
            // - WeType IPC wait: 3.0s
            // - Local SenseVoiceSmall cold-load + inference: 15.0s (prevents P0-1 premature kill!)
            if self.wetype_release_requested {
                let req_at = self
                    .wetype_release_requested_at
                    .or(self.listening_started_at)
                    .unwrap_or(now);
                let is_fb = self.fallback_asr_transcribing;
                let limit_secs = if is_fb {
                    FALLBACK_ASR_TIMEOUT_SECS
                } else {
                    WETYPE_FINAL_WAIT_TIMEOUT_SECS
                };
                if now.saturating_duration_since(req_at).as_secs_f32() >= limit_secs {
                    let reason_tag = if is_fb {
                        "watchdog_fallback_asr_15s"
                    } else {
                        "watchdog_wetype_final_3s"
                    };
                    logger::log_event(
                        "watchdog_recovered",
                        json!({
                            "state": self.state.as_str(),
                            "epoch": self.epoch,
                            "reason": reason_tag,
                        }),
                    );
                    self.wetype_active = false;
                    self.wetype_release_requested = false;
                    self.wetype_release_requested_at = None;
                    self.fallback_asr_transcribing = false;
                    if is_fb {
                        self.dictation_channel = "failed".to_string();
                        self.dictation_channel_note = "本机语音识别超时（15s）".to_string();
                    }
                    let why = if is_fb { "本机语音识别超时" } else { "收音连接超时" };
                    if self.reopen_draft(why, reason_tag) {
                        return (true, Some(reason_tag.to_string()));
                    }
                    if self.state == VoiceState::ListeningNeedsYouCustom {
                        self.status_hint = if is_fb {
                            "本机语音识别超时（15s），已自动返回选项".to_string()
                        } else {
                            "自定义收音超时，已自动返回选项".to_string()
                        };
                        self.set_state(VoiceState::ReviewingNeedsYou, reason_tag);
                    } else if self.selected_bot.is_some() {
                        self.retry_prompt_only = true;
                        self.status_hint = if is_fb {
                            "本机语音识别超时（15s），说「重说」或点击重试".to_string()
                        } else {
                            "收音连接超时已自动恢复，说「重说」或点击重试".to_string()
                        };
                        self.set_state(VoiceState::ChoosingBot, reason_tag);
                    } else {
                        self.toast_ok = false;
                        self.toast_text = if is_fb {
                            "本机语音识别超时（15s），请重试".to_string()
                        } else {
                            "收音连接超时，已自动恢复".to_string()
                        };
                        self.toast_until = Some(now + Duration::from_millis(2000));
                        self.set_state(VoiceState::Toast, reason_tag);
                    }
                    return (true, Some(reason_tag.to_string()));
                }
            } else if let Some(started) = self.listening_started_at {
                let total_elapsed = now.saturating_duration_since(started).as_secs_f32();
                if total_elapsed >= 0.40 {
                    if !self.speech_started_in_listening {
                        if vad_speech_only {
                            self.listening_speech_run_ms =
                                self.listening_speech_run_ms.saturating_add(dt_ms);
                            if self.listening_speech_run_ms >= 200 {
                                self.speech_started_in_listening = true;
                                self.last_speech_at = Some(now);
                            }
                        } else {
                            self.listening_speech_run_ms = 0;
                        }
                    } else if vad_speech_only {
                        self.last_speech_at = Some(now);
                    }
                }

                let post_silence = self.cfg.wetype_silence_release_sec.max(1.8);
                let wait_open = self.cfg.wetype_no_speech_timeout_sec.max(12.0);
                if total_elapsed >= self.cfg.wetype_max_hold_sec {
                    self.request_wetype_release(now);
                    release_reason = Some("watchdog_45s".to_string());
                } else if self.speech_started_in_listening {
                    if let Some(last_sp) = self.last_speech_at {
                        if now.saturating_duration_since(last_sp).as_secs_f32() >= post_silence {
                            self.request_wetype_release(now);
                            release_reason = Some("post_speech_silence".to_string());
                        }
                    }
                } else if total_elapsed >= wait_open {
                    self.wetype_active = false;
                    self.request_wetype_release(now);
                    if self.reopen_draft("没有录到新内容", "draft_continue_12s_timeout") {
                        return (true, Some("no_speech_12s_timeout".to_string()));
                    }
                    if self.state == VoiceState::ListeningNeedsYouCustom {
                        self.status_hint = "未录到内容，请说编号或点击「0 其他」重录".to_string();
                        self.set_state(
                            VoiceState::ReviewingNeedsYou,
                            "needs_you_custom_12s_timeout",
                        );
                        return (true, Some("needs_you_custom_12s_timeout".to_string()));
                    }
                    if self.selected_bot.is_some() {
                        self.retry_prompt_only = true;
                        self.status_hint =
                            "未录到内容，说「重说」再次开启语音，或说「关闭」退出".to_string();
                        self.set_state(VoiceState::ChoosingBot, "no_speech_12s_retry_or_close");
                        return (true, Some("no_speech_12s_timeout".to_string()));
                    }
                    self.toast_ok = false;
                    self.toast_text = "未录到内容，请重新呼出「小冰小冰」".to_string();
                    self.toast_until = Some(now + Duration::from_millis(2000));
                    self.set_state(VoiceState::Toast, "no_speech_12s_toast");
                    return (true, Some("no_speech_12s_timeout".to_string()));
                }
            }
        }

        // Non-listening state watchdogs (Contract ②)
        let state_age = now.saturating_duration_since(self.state_entered_at);
        let idle_age = now.saturating_duration_since(self.last_activity_at);

        match self.state {
            VoiceState::Enrolling => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(ENROLLING_TIMEOUT_SECS) {
                    logger::log_event(
                        "watchdog_recovered",
                        json!({ "state": "enrolling", "epoch": self.epoch }),
                    );
                    self.cancel_to_standby(self.epoch + 1, "watchdog_enrolling_60s");
                    return (true, None);
                }
            }
            VoiceState::CommandPalette => {
                let limit_secs = if self.continuous_mode && self.cfg.continuous_listen_sec > 0 {
                    self.cfg.continuous_listen_sec
                } else {
                    COMMAND_PALETTE_IDLE_SECS
                };
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(limit_secs) {
                    let reason = if self.continuous_mode {
                        "continuous_palette_idle"
                    } else {
                        "command_palette_60s_idle"
                    };
                    self.cancel_to_standby(self.epoch + 1, reason);
                    return (true, None);
                }
            }
            VoiceState::LoadingNeedsYou
                if state_age >= Duration::from_secs(LOADING_NEEDS_YOU_TIMEOUT_SECS) =>
            {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "loading_needs_you", "epoch": self.epoch }),
                );
                self.toast_ok = false;
                self.toast_text = "拉取待处理任务超时（8s），请重试".to_string();
                self.toast_until = Some(now + Duration::from_millis(2200));
                self.set_state(VoiceState::Toast, "watchdog_loading_needs_you_8s");
                return (true, None);
            }
            VoiceState::ReviewingNeedsYou => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(REVIEWING_NEEDS_YOU_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "reviewing_needs_you_180s_idle");
                    return (true, None);
                }
            }
            VoiceState::Processing if state_age >= Duration::from_secs(PROCESSING_TIMEOUT_SECS) => {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "processing", "epoch": self.epoch }),
                );
                self.pending_prompt = self.live_text.clone();
                if let Some(bot) = self.selected_bot.clone() {
                    self.enter_preview_confirm(bot);
                    self.status_hint = "理解超时（25s），已保留原话供直接发送".to_string();
                } else {
                    self.enter_choosing_bot("watchdog_processing_25s");
                    self.status_hint = "理解超时（25s），请直接选择机器人".to_string();
                }
                return (true, None);
            }
            VoiceState::ChoosingBot => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(CHOOSING_BOT_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "choosing_bot_90s_idle");
                    return (true, None);
                }
            }
            VoiceState::PreviewConfirm | VoiceState::ConfirmingNeedsYouReply | VoiceState::PreviewWeChatDraft => {
                if vad_speech_only {
                    self.last_activity_at = now;
                } else if idle_age >= Duration::from_secs(CONFIRM_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "confirm_120s_idle");
                    return (true, None);
                }
            }
            VoiceState::OpeningBot
                if state_age >= Duration::from_secs(OPENING_BOT_TIMEOUT_SECS) =>
            {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "opening_bot", "epoch": self.epoch }),
                );
                self.last_sent_bot = None;
                self.toast_ok = false;
                self.toast_text = "切换机器人聊天页超时（6s），请重试".to_string();
                self.toast_until = Some(now + Duration::from_millis(2400));
                self.set_state(VoiceState::Toast, "watchdog_opening_bot_6s");
                return (true, None);
            }
            VoiceState::SwitchingApp
                if state_age >= self.switching_app_timeout() =>
            {
                self.on_switching_app_timeout(now);
                return (true, None);
            }
            VoiceState::ChoosingBotToOpen => {
                if idle_age >= Duration::from_secs(CHOOSING_BOT_TO_OPEN_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "choosing_bot_to_open_60s_idle");
                    return (true, None);
                }
            }
            VoiceState::ReadingOrcaChat => {
                if idle_age >= Duration::from_secs(READING_ORCA_IDLE_SECS) {
                    self.cancel_to_standby(self.epoch + 1, "reading_orca_chat_35s_idle");
                    return (true, None);
                }
            }
            VoiceState::ReadingApp(_) => {
                if idle_age >= self.app_reading_idle() {
                    self.cancel_to_standby(self.epoch + 1, "reading_app_idle");
                    return (true, None);
                }
            }
            VoiceState::Sending if state_age >= Duration::from_secs(SENDING_TIMEOUT_SECS) => {
                logger::log_event(
                    "watchdog_recovered",
                    json!({ "state": "sending", "epoch": self.epoch }),
                );
                let was_ny = self.pending_replied.is_some();
                self.pending_send_dedup = None;
                self.pending_replied = None;
                if was_ny {
                    self.status_hint = "发送超时（12s），已保留批复正文，可立即重试或关闭".to_string();
                    self.set_state(
                        VoiceState::ConfirmingNeedsYouReply,
                        "watchdog_sending_12s_retryable_ny",
                    );
                } else {
                    self.status_hint = "发送超时（12s），已保留正文，可直接点「确认发送」重试或关闭".to_string();
                    self.set_state(VoiceState::PreviewConfirm, "watchdog_sending_12s_retryable");
                }
                return (true, None);
            }
            VoiceState::Toast => {
                if let Some(until) = self.toast_until {
                    if now >= until {
                        self.on_toast_expired();
                        changed = true;
                    }
                }
            }
            _ => {}
        }

        if self.llama.maybe_unload_if_idle(self.state == VoiceState::Standby) {
            changed = true;
        }

        (changed, release_reason)
    }
}
