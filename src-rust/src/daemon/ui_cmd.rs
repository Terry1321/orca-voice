//! Requests from the UI process: buttons, settings, enrolment, and the results of what it carried out.
use super::bg::{resolve_api_key_for_probe, spawn_async_send, spawn_refresh_bots, spawn_send_needs_you_reply, BgEvent};
use super::{Daemon, COMMANDS};
use crate::asr::language::LanguageMode;
use crate::asr::{cloud, AsrMode};
use crate::cloud_api;
use crate::config::{sanitize_continuous_listen_sec, sanitize_denoise_mode, AppConfig};
use crate::owner_voice::Level;
use crate::dpapi;
use crate::eval_recordings;
use crate::enrollment::EnrollmentProfile;
use crate::host::tool::ToolCall;
use crate::ipc::{
    CloudModelsEvent, CloudTestEvent, EnrollStatusEvent, OpenSettingsEvent, ScrollOrcaChatEvent, UiCommand,
    PROTOCOL_VERSION,
};
use crate::logger;
use crate::session::control::AppReadingMode;
use crate::session::desktop::{ACTION_RUN_PLAN, ACTION_WECHAT_COMPOSE};
use crate::session::VoiceState;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

fn save_key(path: &Path, key: Option<&str>) {
    let Some(key) = key.filter(|k| !k.trim().is_empty()) else {
        return;
    };
    if let Err(e) = dpapi::save_secret_to_file(path, key) {
        logger::log_event("dpapi_error", json!({ "error": e }));
    }
}

/// What a button of the compact bar stands for.
pub fn bar_button(bar: AppReadingMode, action: &str) -> Option<ToolCall> {
    let picked = action.strip_prefix("pick:").and_then(|n| n.parse::<usize>().ok());
    if let Some(n) = picked {
        return Some(ToolCall::new("click_number").with("number", n));
    }
    Some(match (bar, action) {
        (_, "numbers") => ToolCall::new("show_numbers"),
        (_, "hide_numbers") => ToolCall::new("hide_numbers"),
        (AppReadingMode::WeChat, "up" | "down" | "top" | "bottom") => {
            ToolCall::new("wechat_chat_scroll").with("direction", action)
        }
        (_, "up" | "down" | "top" | "bottom") => {
            ToolCall::new("scroll_region").with("pane", "main").with("direction", action)
        }
        (AppReadingMode::WeChat, "list_up") => ToolCall::new("wechat_list_scroll").with("direction", "up"),
        (AppReadingMode::WeChat, "list_down") => ToolCall::new("wechat_list_scroll").with("direction", "down"),
        (AppReadingMode::WeChat, "focus") => ToolCall::new("wechat_focus_input"),
        (AppReadingMode::WeChat, "speak") => ToolCall::new("wechat_dictate_and_send"),
        (AppReadingMode::Browser, "speak") => ToolCall::new("voice_search"),
        (AppReadingMode::Browser, "next" | "prev") => ToolCall::new("switch_tab").with("to", action),
        _ => return None,
    })
}

impl Daemon {
    fn cmd_enroll_count(&self) -> usize {
        self.cmd_enroll_profile.enrolled_count()
    }

    fn note_wake_enroll(&self, active: bool, step: usize, hint: impl Into<String>) {
        self.ipc.broadcast_json(&EnrollStatusEvent::note(active, step, hint));
    }

    /// Everything before a new session that was not asked for by voice.
    pub(super) fn interrupt(&mut self) {
        self.pending_listen = None;
        self.stop_enrolling("已退出录入");
    }

    pub(super) fn enter_enrolling(&mut self) {
        self.pending_listen = None;
        self.sm.enter_enrolling(self.next_epoch());
        self.settle();
        self.pipeline.reset(true);
        self.drain_mic();
        self.publish();
    }

    pub(super) fn handle_ui_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::Hello { protocol_version, client } => {
                let compatible = protocol_version == PROTOCOL_VERSION;
                logger::log_event(
                    "ipc_hello",
                    json!({ "client": client, "client_protocol": protocol_version, "compatible": compatible }),
                );
                self.publish();
                self.publish_settings();
                self.publish_cmd_enroll(format!("已校准 {}/{COMMANDS} 个常用口令", self.cmd_enroll_count()));
            }
            UiCommand::Ping => {
                self.publish();
                self.publish_settings();
            }
            UiCommand::OpenSettings { tab } => {
                let tab = if tab.is_empty() { "enroll".to_string() } else { tab };
                self.ipc.broadcast_json(&OpenSettingsEvent { event: "open_settings", tab });
                self.publish_settings();
            }
            UiCommand::GetSettings => self.publish_settings(),
            UiCommand::SettingsVisibility { visible } => {
                self.settings_visible = visible;
                if visible {
                    self.asr.warm();
                }
            }
            UiCommand::HotkeyStatus { mode, registered, error } => {
                logger::log_event("hotkey_status", json!({ "mode": mode, "registered": registered, "error": error }));
            }
            UiCommand::ShutdownCore => {
                logger::log_event("core_shutdown", json!({ "reason": "ui_exit" }));
                self.llama.stop();
                self.should_exit = true;
            }
            UiCommand::ClearEvalRecordings => {
                let gone = eval_recordings::clear(&AppConfig::eval_recordings_dir());
                logger::log_event("eval_recordings_cleared", json!({ "files": gone }));
                self.publish_settings();
            }
            UiCommand::RefreshBots => spawn_refresh_bots(Arc::clone(&self.orca), self.bg_tx.clone()),
            update @ UiCommand::UpdateSettings { .. } => self.update_settings(update),
            probe @ (UiCommand::FetchCloudModels { .. }
            | UiCommand::TestCloudConnection { .. }
            | UiCommand::TestAsrConnection { .. }) => self.probe_cloud(probe),
            UiCommand::StartEnroll
            | UiCommand::EnrollRetryStep
            | UiCommand::EnrollClear
            | UiCommand::EnrollCancel
            | UiCommand::GetCmdEnrollStatus
            | UiCommand::StartCmdEnroll { .. }
            | UiCommand::StartCmdEnrollAll
            | UiCommand::ClearCmdEnroll { .. }
            | UiCommand::ClearAllCmdEnroll
            | UiCommand::CancelCmdEnroll => self.enrolment(cmd),
            UiCommand::StartOwnerEnroll
            | UiCommand::CancelOwnerEnroll
            | UiCommand::ClearOwnerVoice
            | UiCommand::TestOwnerVoice
            | UiCommand::RunVoiceAb
            | UiCommand::CancelVoiceAb => self.owner_command(cmd),
            other => self.card_button(other),
        }
    }

    fn update_settings(&mut self, cmd: UiCommand) {
        let UiCommand::UpdateSettings {
            router_backend,
            cloud_wire_api,
            cloud_base_url,
            cloud_model,
            cloud_reasoning_effort,
            api_key,
            wake_hotkey,
            continuous_listen_sec,
            asr_mode,
            asr_cloud_base_url,
            asr_cloud_model,
            asr_api_key,
            asr_language_mode,
            eval_recording,
            denoise_mode,
            owner_focus_enabled,
            owner_voiceprint_enabled,
            owner_voiceprint_level,
        } = cmd
        else {
            return;
        };
        let cfg = &mut self.cfg;
        let cloud = router_backend == "cloud_api";
        cfg.router_backend = if cloud { "cloud_api" } else { "local_qwen3_0.6b" }.to_string();
        let chat = cloud_wire_api == "chat_completions";
        cfg.cloud_wire_api = if chat { "chat_completions" } else { "responses" }.to_string();
        cfg.cloud_base_url = cloud_base_url.trim().to_string();
        cfg.cloud_model = cloud_model.trim().to_string();
        cfg.cloud_reasoning_effort = match cloud_reasoning_effort.trim() {
            e @ ("low" | "medium" | "high") => e.to_string(),
            _ => "none".to_string(),
        };
        if let Some(hotkey) = wake_hotkey {
            cfg.wake_hotkey = match hotkey.trim() {
                k @ ("alt_shift_space" | "f9" | "disabled") => k.to_string(),
                _ => "ctrl_alt_space".to_string(),
            };
        }
        if let Some(sec) = continuous_listen_sec {
            cfg.continuous_listen_sec = sanitize_continuous_listen_sec(sec);
        }
        if let Some(mode) = asr_mode {
            cfg.asr_mode = AsrMode::parse(&mode).as_str().to_string();
        }
        if let Some(url) = asr_cloud_base_url {
            cfg.asr_cloud_base_url = url.trim().to_string();
        }
        if let Some(model) = asr_cloud_model {
            cfg.asr_cloud_model = model.trim().to_string();
        }
        if let Some(mode) = asr_language_mode {
            cfg.asr_language_mode = LanguageMode::parse(&mode).as_str().to_string();
        }
        if let Some(on) = eval_recording {
            cfg.eval_recording = on;
        }
        if let Some(mode) = denoise_mode {
            cfg.denoise_mode = sanitize_denoise_mode(&mode).to_string();
        }
        if let Some(on) = owner_focus_enabled {
            cfg.owner_focus_enabled = on;
        }
        if let Some(on) = owner_voiceprint_enabled {
            cfg.owner_voiceprint_enabled = on;
        }
        if let Some(level) = owner_voiceprint_level {
            cfg.owner_voiceprint_level = Level::parse(&level).as_str().to_string();
        }
        save_key(&AppConfig::dpapi_key_path(), api_key.as_deref());
        save_key(&AppConfig::asr_key_path(), asr_api_key.as_deref());
        let _ = cfg.save();
        self.sm.apply_hot_config(self.cfg.clone());
        self.asr.reconfigure(&self.cfg);
        self.configure_front();
        self.owner_gate.new_card();
        self.publish_settings();
    }

    fn probe_cloud(&self, cmd: UiCommand) {
        let tx = self.bg_tx.clone();
        match cmd {
            UiCommand::FetchCloudModels { base_url, api_key } => {
                let key = resolve_api_key_for_probe(api_key);
                std::thread::spawn(move || {
                    let (models, error) = match cloud_api::fetch_models(&base_url, key.as_deref()) {
                        Ok(models) => (models, String::new()),
                        Err(e) => (Vec::new(), e),
                    };
                    let event = CloudModelsEvent { event: "cloud_models", ok: error.is_empty(), models, error };
                    let _ = tx.send(BgEvent::CloudModelsFetched(event));
                });
            }
            UiCommand::TestCloudConnection { base_url, wire_api, model, reasoning_effort, api_key } => {
                let key = resolve_api_key_for_probe(api_key).unwrap_or_default();
                std::thread::spawn(move || {
                    let res = cloud_api::test_connection(&base_url, &wire_api, &model, &reasoning_effort, &key);
                    let _ = tx.send(BgEvent::CloudTestFinished(CloudTestEvent {
                        event: "cloud_test",
                        ok: res.ok,
                        latency_ms: res.latency_ms,
                        model: res.model,
                        message: res.message,
                    }));
                });
            }
            UiCommand::TestAsrConnection { base_url, model, api_key } => {
                std::thread::spawn(move || {
                    let (ok, latency_ms, message) = cloud::test_connection(&base_url, &model, api_key);
                    logger::log_event("asr_test", json!({ "ok": ok, "latency_ms": latency_ms }));
                    let event = CloudTestEvent { event: "asr_test", ok, latency_ms, model, message };
                    let _ = tx.send(BgEvent::CloudTestFinished(event));
                });
            }
            _ => {}
        }
    }

    fn enrolment(&mut self, cmd: UiCommand) {
        let word = self.cfg.wake_word.clone();
        if !matches!(cmd, UiCommand::GetCmdEnrollStatus) {
            self.stop_owner_session();
        }
        match cmd {
            UiCommand::StartEnroll => {
                if self.cmd_enroll_sess.active {
                    self.cmd_enroll_sess.stop();
                    self.publish_cmd_enroll(format!("已切换至唤醒词校准（当前已校准 {}/{COMMANDS}）", self.cmd_enroll_count()));
                }
                self.enroll_sess.reset_all();
                self.enter_enrolling();
                self.note_wake_enroll(true, 1, format!("请用平时自然的语气，说出「{word}」（第 1/3 遍）"));
            }
            UiCommand::EnrollRetryStep if self.sm.state == VoiceState::Enrolling => {
                self.enroll_sess.reset_current_pass();
                self.pipeline.vad.reset();
                let step = self.enroll_sess.recordings.len() + 1;
                self.note_wake_enroll(true, step, format!("已清空本遍，请自然说出「{word}」（第 {step}/3 遍）"));
            }
            UiCommand::EnrollClear => {
                EnrollmentProfile::clear(&AppConfig::enrollment_dir());
                self.enroll_profile = None;
                self.enroll_sess.reset_all();
                logger::log_event("enrollment_cleared", json!({}));
                self.publish_settings();
                self.note_wake_enroll(false, 0, "已清除专属声音模板，当前使用通用唤醒");
            }
            UiCommand::EnrollCancel if self.sm.state == VoiceState::Enrolling => {
                self.enroll_sess.reset_all();
                self.cmd_enroll_sess.stop();
                self.leave_enrolling("enroll_cancelled");
                self.note_wake_enroll(false, 0, "已退出声音校准");
            }
            UiCommand::GetCmdEnrollStatus => {
                self.publish_cmd_enroll(format!("已校准 {}/{COMMANDS} 个常用口令", self.cmd_enroll_count()));
            }
            UiCommand::StartCmdEnroll { slug } => {
                self.enroll_sess.reset_all();
                if let Some(spec) = self.cmd_enroll_sess.start_single(&slug) {
                    self.enter_enrolling();
                    self.publish_cmd_enroll(format!("请自然说一遍「{}」（说完停顿即可保存）", spec.label));
                }
            }
            UiCommand::StartCmdEnrollAll => {
                self.enroll_sess.reset_all();
                let first = self.cmd_enroll_sess.start_batch_all();
                self.enter_enrolling();
                self.publish_cmd_enroll(format!("一键连续录入已开始 · 请说「{}」（1/{COMMANDS}）", first.label));
            }
            UiCommand::ClearCmdEnroll { slug } => {
                self.cmd_enroll_profile.clear_command(&AppConfig::cmd_enrollment_dir(), &slug);
                self.publish_cmd_enroll(format!("已清除该口令模板（当前 {}/{COMMANDS}）", self.cmd_enroll_count()));
            }
            UiCommand::ClearAllCmdEnroll => {
                self.cmd_enroll_sess.stop();
                self.cmd_enroll_profile.clear_all(&AppConfig::cmd_enrollment_dir());
                self.leave_enrolling("cmd_enroll_cleared");
                self.publish_cmd_enroll("已清空全部常用口令模板（唤醒词校准未受影响）");
            }
            UiCommand::CancelCmdEnroll if self.cmd_enroll_sess.active => {
                self.cmd_enroll_sess.stop();
                self.leave_enrolling("cmd_enroll_cancelled");
                self.publish_cmd_enroll(format!("已停止录入（当前已校准 {}/{COMMANDS}）", self.cmd_enroll_count()));
            }
            _ => {}
        }
    }

    pub(super) fn leave_enrolling(&mut self, reason: &str) {
        if self.sm.state == VoiceState::Enrolling {
            self.sm.cancel_to_standby(self.next_epoch(), reason);
            self.settle_and_publish();
        }
    }

    fn card_button(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::WakeHotkey => {
                self.interrupt();
                self.pipeline.reset(true);
                self.drain_mic();
                self.wake(true, "hotkey_wake");
            }
            UiCommand::ManualClose => {
                self.interrupt();
                self.drain_mic();
                self.sm.cancel_to_standby(self.next_epoch(), "manual_close_or_esc");
                self.settle_and_publish();
            }
            UiCommand::RetrySpeak => {
                self.pending_listen = None;
                self.drain_mic();
                self.sm.retry_speak(self.next_epoch(), "user_clicked_retry");
                self.settle_and_publish();
            }
            UiCommand::WetypeProbeResult { epoch, status, reason } => {
                if self.sm.on_wetype_probe_result(epoch, &status, &reason) {
                    if status == "active" {
                        self.settle();
                    } else if status != "fallback_local_asr" {
                        self.pipeline.clear_dictation();
                    }
                    self.publish_channel(epoch);
                    self.publish();
                }
            }
            UiCommand::UpdateDraftText { text, epoch } => {
                self.owner_gate.new_card();
                self.sm.update_draft_text(&text, epoch);
            }
            UiCommand::WetypePartial { text, epoch } => {
                if self.sm.on_wetype_partial(&text, epoch) {
                    self.publish();
                }
            }
            UiCommand::WetypeProgress { len, epoch } => {
                self.sm.on_wetype_progress(len, epoch, Instant::now());
            }
            UiCommand::WetypeFinal { text, epoch } => {
                self.pipeline.clear_dictation();
                self.finish_dictation(&text, epoch);
            }
            UiCommand::ManualFinishListening { epoch } => {
                let listening = matches!(self.sm.state, VoiceState::Listening | VoiceState::ListeningNeedsYouCustom);
                if !listening || epoch != self.sm.epoch {
                    return;
                }
                if self.sm.dictation_channel == "fallback_local_asr" {
                    self.transcribe_dictation(epoch);
                } else {
                    self.sm.request_wetype_release(Instant::now());
                    self.release_wetype(epoch, "manual_finish_btn");
                }
            }
            UiCommand::CheckNeedsYou => {
                self.interrupt();
                let epoch = self.next_epoch();
                self.sm.enter_loading_needs_you(epoch, "ui_check_needs_you");
                self.settle_and_publish();
                self.fetch_needs_you(epoch);
            }
            UiCommand::NeedsYouNext => {
                if self.sm.needs_you_next() {
                    self.settle_and_publish();
                }
            }
            UiCommand::NeedsYouPrev => {
                if self.sm.needs_you_prev() {
                    self.settle_and_publish();
                }
            }
            UiCommand::SelectNeedsYouOption { index } => {
                self.pending_listen = None;
                if self.sm.select_needs_you_option(index, self.next_epoch()) {
                    self.settle_and_publish();
                }
            }
            UiCommand::StartNeedsYouCustom => {
                self.pending_listen = None;
                if self.sm.start_needs_you_custom_reply(self.next_epoch()) {
                    self.settle_and_publish();
                }
            }
            UiCommand::NeedsYouBackToOptions => {
                if self.sm.needs_you_back_to_options() {
                    self.settle_and_publish();
                }
            }
            UiCommand::ConfirmNeedsYouReply { text, epoch } => {
                let send = self.sm.prepare_needs_you_send(&text, epoch);
                self.publish();
                if let Some((epoch, item, body)) = send {
                    let (orca, session) = (Arc::clone(&self.orca), Arc::clone(&self.session_epoch));
                    spawn_send_needs_you_reply(orca, epoch, item, body, session, self.bg_tx.clone());
                }
            }
            UiCommand::ConfirmSend { text, epoch } => {
                let send = self.sm.prepare_confirmed_send(&text, epoch);
                self.publish();
                if let Some((epoch, bot, body)) = send {
                    let (orca, session) = (Arc::clone(&self.orca), Arc::clone(&self.session_epoch));
                    spawn_async_send(orca, epoch, bot, body, session, self.bg_tx.clone());
                }
            }
            UiCommand::DraftAction { action, text, epoch } => {
                if epoch != self.sm.epoch || !self.host.can_send(self.sm.state.as_str()) {
                    return;
                }
                if action == "continue" {
                    self.sm.update_draft_text(&text, epoch);
                    return self.run_command("继续说", "");
                }
                if self.sm.state != VoiceState::PreviewWeChatDraft {
                    return;
                }
                self.sm.update_draft_text(&text, epoch);
                match action.as_str() {
                    "send" => self.press(ToolCall::new("wechat_send_draft")),
                    "fill" => self.press(ToolCall::new("wechat_fill_draft")),
                    "redo" => self.run_command("重说", ""),
                    _ => {}
                }
            }
            UiCommand::ChangeBot if self.sm.state == VoiceState::PreviewConfirm => {
                self.pending_listen = None;
                self.sm.enter_choosing_bot("user_clicked_change_bot");
                self.settle_and_publish();
            }
            UiCommand::SelectBot { index } => {
                self.pending_listen = None;
                let epoch = self.next_epoch();
                let loads_tasks = self.sm.state == VoiceState::CommandPalette && index == 0;
                if self.sm.select_bot_by_index(index, epoch) {
                    self.settle_and_publish();
                    if loads_tasks {
                        self.fetch_needs_you(epoch);
                    }
                }
            }
            UiCommand::EnterSwitchBotPicker => {
                if matches!(self.sm.state, VoiceState::CommandPalette | VoiceState::ReadingOrcaChat) {
                    self.pending_listen = None;
                    self.sm.enter_choosing_bot_to_open(self.next_epoch(), "ui_click_switch_bot_picker");
                    self.settle_and_publish();
                }
            }
            UiCommand::OpenBotWindow { index } => {
                let bot = self.sm.bots.iter().find(|b| b.index == index).cloned();
                let here = matches!(self.sm.state, VoiceState::CommandPalette | VoiceState::ChoosingBotToOpen);
                self.open_bot_page(bot.filter(|_| here), "ui_click_open_bot");
            }
            UiCommand::OpenActiveBotWindow => {
                let bot = match self.sm.state {
                    VoiceState::PreviewConfirm => self.sm.selected_bot.clone(),
                    VoiceState::Toast => self.sm.last_sent_bot.clone(),
                    _ => None,
                };
                self.open_bot_page(bot, "ui_click_open_active_bot");
            }
            UiCommand::ScrollOrcaPage { direction } => self.scroll_orca_page(&direction),
            UiCommand::AppBarAction { action } => {
                if let Some(call) = self.sm.bar().and_then(|bar| bar_button(bar, &action)) {
                    self.press(call);
                }
            }
            UiCommand::ReadingStartSpeak => {
                self.pending_listen = None;
                if self.sm.start_speak_from_reading(self.next_epoch(), "ui_click_reading_speak") {
                    self.settle_and_publish();
                }
            }
            UiCommand::OrcaActionResult { epoch, action, ok, status, bot_name, detail, app } => {
                let (changed, receipt, warn) = match action.as_str() {
                    ACTION_RUN_PLAN => self.sm.on_plan_result(epoch, ok, &status, &detail, &app),
                    ACTION_WECHAT_COMPOSE => self.sm.on_compose_result(epoch, ok, &status, &bot_name, &detail),
                    _ => self.sm.on_orca_action_result(epoch, &action, ok, &status, &bot_name, &detail),
                };
                if changed {
                    self.settle_and_publish();
                }
                if !receipt.is_empty() {
                    self.caption("", receipt, if warn { -2 } else { -1 });
                }
            }
            _ => {}
        }
    }

    fn open_bot_page(&mut self, bot: Option<crate::plugins::orca::cli::BotEntry>, reason: &str) {
        let Some(bot) = bot else {
            return;
        };
        self.pending_listen = None;
        let epoch = self.next_epoch();
        self.sm.enter_opening_bot(epoch, bot.clone(), reason);
        self.settle_and_publish();
        self.show_bot_page(epoch, bot);
    }

    fn scroll_orca_page(&mut self, direction: &str) {
        let direction = match direction.to_ascii_lowercase().as_str() {
            d @ ("up" | "top" | "bottom") => d.to_string(),
            _ => "down".to_string(),
        };
        match self.sm.state {
            VoiceState::CommandPalette => {
                self.sm.enter_reading_orca_chat(self.next_epoch(), None, "ui_click_scroll_from_palette");
                self.settle_and_publish();
            }
            VoiceState::ReadingOrcaChat => self.sm.last_activity_at = Instant::now(),
            _ => return,
        }
        self.ipc.broadcast_json(&ScrollOrcaChatEvent { event: "scroll_orca_chat", epoch: self.sm.epoch, direction });
    }
}
