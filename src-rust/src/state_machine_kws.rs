use crate::logger;
use crate::state_machine::{KwsDispatchAction, ListeningFastAction, VoiceState, VoiceStateMachine};
use serde_json::json;
use std::time::Instant;

impl VoiceStateMachine {
    pub fn on_kws_listening_command(&mut self, kw: &str, new_epoch: u64) -> ListeningFastAction {
        if !matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) {
            return ListeningFastAction::None;
        }
        let is_custom = self.state == VoiceState::ListeningNeedsYouCustom;
        let compact_len = crate::llama::strip_punct_and_space(&self.live_text)
            .chars()
            .count();

        match kw {
            // v6.0.1 Bug 1: 2-char "取消/关闭/退出/算了" are STRICTLY FORBIDDEN during Listening
            // to prevent 0.9s flash-exits on WeType chime or speech like "帮我取消会议"!
            // Only unambiguous 4-char escape phrases can exit Listening by voice.
            "关闭窗口" | "取消发送" | "取消操作" => {
                logger::log_event(
                    "kws_listening_fast",
                    json!({ "keyword": kw, "action": "cancel_standby", "epoch": new_epoch }),
                );
                self.cancel_to_standby(new_epoch, &format!("kws_listening:{}", kw));
                ListeningFastAction::CancelStandby
            }
            "查看待处理" if !is_custom => {
                logger::log_event(
                    "kws_listening_fast",
                    json!({ "keyword": kw, "action": "check_needs_you", "epoch": new_epoch }),
                );
                self.enter_loading_needs_you(new_epoch, "kws_listening:查看待处理");
                ListeningFastAction::CheckNeedsYou
            }
            "切换机器人" if !is_custom => {
                let clean_pending = crate::llama::strip_trailing_switch_control(&self.live_text);
                self.epoch = new_epoch;
                self.wetype_active = false;
                self.wetype_release_requested = false;
                self.wetype_release_requested_at = None;
                self.fallback_asr_transcribing = false;
                self.live_text = clean_pending.clone();
                self.pending_prompt = clean_pending;
                self.selected_bot = None;
                self.enter_choosing_bot("kws_listening:切换机器人");
                ListeningFastAction::EnterChoosingBot
            }
            "第一个" | "第二个" | "第三个" | "第四个" | "第五个" | "第六个"
            | "选一" | "选二" | "选三" | "选四" | "选五" | "选六"
                if !is_custom =>
            {
                if compact_len > 4 {
                    return ListeningFastAction::None;
                }
                let idx = match kw {
                    "第一个" | "选一" => 1,
                    "第二个" | "选二" => 2,
                    "第三个" | "选三" => 3,
                    "第四个" | "选四" => 4,
                    "第五个" | "选五" => 5,
                    "第六个" | "选六" => 6,
                    _ => return ListeningFastAction::None,
                };
                if let Some(bot) = self.bots.iter().find(|b| b.index == idx).cloned() {
                    self.wake_with_preselected_bot(
                        new_epoch,
                        bot,
                        &format!("kws_listening_select:{}", kw),
                    );
                    return ListeningFastAction::LockedBotStartListening;
                }
                ListeningFastAction::None
            }
            "发出去" | "确认发送" | "说完了" => {
                let has_spoken_content = if self.dictation_channel == "fallback_local_asr" {
                    self.speech_started_in_listening
                } else {
                    compact_len >= 2
                };
                if has_spoken_content && !self.wetype_release_requested {
                    self.request_wetype_release(Instant::now());
                    return ListeningFastAction::FastFinishWetype;
                }
                ListeningFastAction::None
            }
            _ => ListeningFastAction::None,
        }
    }

    pub fn on_kws_command(
        &mut self,
        kw: &str,
        new_epoch_for_cancel: u64,
    ) -> (bool, KwsDispatchAction) {
        logger::log_event(
            "kws_cmd_hit",
            json!({ "state": self.state.as_str(), "keyword": kw, "epoch": self.epoch }),
        );
        self.last_activity_at = Instant::now();
        match kw {
            "关闭" | "取消" | "退出" | "算了" | "关闭窗口" | "取消发送" | "取消操作" => {
                self.cancel_to_standby(new_epoch_for_cancel, &format!("kws_cmd:{}", kw));
                return (true, KwsDispatchAction::None);
            }
            "查看待处理" | "第零个" => {
                if matches!(
                    self.state,
                    VoiceState::CommandPalette | VoiceState::ChoosingBot | VoiceState::PreviewConfirm
                ) {
                    self.enter_loading_needs_you(new_epoch_for_cancel, "kws_cmd:查看待处理");
                    return (true, KwsDispatchAction::FetchNeedsYou(new_epoch_for_cancel));
                }
            }
            "打开窗口" => {
                let target_bot = match self.state {
                    VoiceState::PreviewConfirm => self.selected_bot.clone(),
                    VoiceState::Toast => self.last_sent_bot.clone(),
                    _ => None,
                };
                if let Some(bot) = target_bot {
                    self.enter_opening_bot(
                        new_epoch_for_cancel,
                        bot.clone(),
                        "kws_cmd:打开窗口",
                    );
                    return (
                        true,
                        KwsDispatchAction::OpenBotWindow(new_epoch_for_cancel, bot),
                    );
                }
            }
            kw_open if kw_open.starts_with("打开:") => {
                if matches!(
                    self.state,
                    VoiceState::CommandPalette
                        | VoiceState::ReadingOrcaChat
                        | VoiceState::ChoosingBotToOpen
                ) {
                    if let Some(bot) = crate::daemon_bg::resolve_open_bot_for_keyword(kw_open, &self.bots) {
                        self.enter_opening_bot(
                            new_epoch_for_cancel,
                            bot.clone(),
                            &format!("kws_cmd:{}", kw_open),
                        );
                        return (
                            true,
                            KwsDispatchAction::OpenBotWindow(new_epoch_for_cancel, bot),
                        );
                    }
                }
            }
            "往下滚" | "往下翻" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, KwsDispatchAction::ScrollNeedsYou("down"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_down",
                    );
                    return (true, KwsDispatchAction::ScrollOrcaChat(self.epoch, "down"));
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (false, KwsDispatchAction::ScrollOrcaChat(self.epoch, "down"));
                }
            }
            "往上滚" | "往上翻" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, KwsDispatchAction::ScrollNeedsYou("up"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_up",
                    );
                    return (true, KwsDispatchAction::ScrollOrcaChat(self.epoch, "up"));
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (false, KwsDispatchAction::ScrollOrcaChat(self.epoch, "up"));
                }
            }
            "滚到底部" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, KwsDispatchAction::ScrollNeedsYou("bottom"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_bottom",
                    );
                    return (
                        true,
                        KwsDispatchAction::ScrollOrcaChat(self.epoch, "bottom"),
                    );
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (
                        false,
                        KwsDispatchAction::ScrollOrcaChat(self.epoch, "bottom"),
                    );
                }
            }
            "滚到顶部" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, KwsDispatchAction::ScrollNeedsYou("top"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_top",
                    );
                    return (true, KwsDispatchAction::ScrollOrcaChat(self.epoch, "top"));
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (false, KwsDispatchAction::ScrollOrcaChat(self.epoch, "top"));
                }
            }
            "回复" => {
                if self.state == VoiceState::ReadingOrcaChat {
                    return (
                        self.start_speak_from_reading(new_epoch_for_cancel, "kws_reading_reply"),
                        KwsDispatchAction::None,
                    );
                }
            }
            "下一个" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (self.needs_you_next(), KwsDispatchAction::None);
                }
            }
            "上一个" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (self.needs_you_prev(), KwsDispatchAction::None);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    return (self.needs_you_back_to_options(), KwsDispatchAction::None);
                }
            }
            "重选" => {
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    return (self.needs_you_back_to_options(), KwsDispatchAction::None);
                }
                if self.state == VoiceState::PreviewConfirm {
                    self.enter_choosing_bot("kws_cmd:重选");
                    return (true, KwsDispatchAction::None);
                }
            }
            "重说" => {
                if matches!(self.state, VoiceState::PreviewConfirm | VoiceState::ChoosingBot) {
                    self.retry_speak(new_epoch_for_cancel, "kws_cmd:重说");
                    return (true, KwsDispatchAction::None);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    if self.needs_you_reply_option_index.is_none() {
                        return (
                            self.start_needs_you_custom_reply(new_epoch_for_cancel),
                            KwsDispatchAction::None,
                        );
                    }
                    return (self.needs_you_back_to_options(), KwsDispatchAction::None);
                }
            }
            "换机器人" | "切换机器人" => {
                if matches!(
                    self.state,
                    VoiceState::CommandPalette | VoiceState::ReadingOrcaChat
                ) {
                    self.enter_choosing_bot_to_open(
                        new_epoch_for_cancel,
                        &format!("kws_cmd_switch_picker:{}", kw),
                    );
                    return (true, KwsDispatchAction::None);
                }
                if self.state == VoiceState::PreviewConfirm {
                    self.enter_choosing_bot("kws_cmd:换机器人");
                    return (true, KwsDispatchAction::None);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    return (self.needs_you_back_to_options(), KwsDispatchAction::None);
                }
            }
            "确认发送" => {
                if self.state == VoiceState::PreviewConfirm {
                    let body = self.pending_prompt.clone();
                    let dispatch = self
                        .prepare_confirmed_send(&body, self.epoch)
                        .map(|(e, b, m)| KwsDispatchAction::SendBot(e, b, m))
                        .unwrap_or(KwsDispatchAction::None);
                    return (true, dispatch);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    let body = self.needs_you_reply_text.clone();
                    let dispatch = self
                        .prepare_needs_you_send(&body, self.epoch)
                        .map(|(e, it, m)| KwsDispatchAction::SendNeedsYou(e, it, m))
                        .unwrap_or(KwsDispatchAction::None);
                    return (true, dispatch);
                }
            }
            "发送" | "发出去" => {
                if self.state == VoiceState::PreviewConfirm {
                    let is_hr = self
                        .selected_bot
                        .as_ref()
                        .map(|b| self.cfg.is_high_risk(&b.name))
                        .unwrap_or(false);
                    if is_hr {
                        self.status_hint = "生产环境请说「确认发送」或点击按钮".to_string();
                        return (true, KwsDispatchAction::None);
                    }
                    let body = self.pending_prompt.clone();
                    let dispatch = self
                        .prepare_confirmed_send(&body, self.epoch)
                        .map(|(e, b, m)| KwsDispatchAction::SendBot(e, b, m))
                        .unwrap_or(KwsDispatchAction::None);
                    return (true, dispatch);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    let is_hr = self
                        .needs_you_items
                        .get(self.needs_you_index)
                        .map(|it| self.cfg.is_high_risk(&it.bot_name))
                        .unwrap_or(false);
                    if is_hr {
                        self.status_hint = "生产环境请说「确认发送」或点击按钮".to_string();
                        return (true, KwsDispatchAction::None);
                    }
                    let body = self.needs_you_reply_text.clone();
                    let dispatch = self
                        .prepare_needs_you_send(&body, self.epoch)
                        .map(|(e, it, m)| KwsDispatchAction::SendNeedsYou(e, it, m))
                        .unwrap_or(KwsDispatchAction::None);
                    return (true, dispatch);
                }
            }
            "第一" | "第一个" | "选一" | "第二" | "第二个" | "选二" | "第三" | "第三个" | "选三"
            | "第四" | "第四个" | "选四" | "第五" | "第五个" | "选五" | "第六" | "第六个"
            | "选六" | "其他" => {
                let idx = match kw {
                    "第一" | "第一个" | "选一" => 1,
                    "第二" | "第二个" | "选二" => 2,
                    "第三" | "第三个" | "选三" => 3,
                    "第四" | "第四个" | "选四" => 4,
                    "第五" | "第五个" | "选五" => 5,
                    "第六" | "第六个" | "选六" => 6,
                    _ => 0,
                };
                if self.state == VoiceState::ChoosingBotToOpen {
                    if let Some(bot) = self.bots.iter().find(|b| b.index == idx).cloned() {
                        self.enter_opening_bot(
                            new_epoch_for_cancel,
                            bot.clone(),
                            &format!("switch_picker_select:{}", kw),
                        );
                        return (
                            true,
                            KwsDispatchAction::OpenBotWindow(new_epoch_for_cancel, bot),
                        );
                    }
                    return (false, KwsDispatchAction::None);
                }
                if matches!(self.state, VoiceState::ChoosingBot | VoiceState::CommandPalette) {
                    if self.state == VoiceState::CommandPalette && idx == 0 {
                        self.enter_loading_needs_you(new_epoch_for_cancel, "kws_palette_0");
                        return (true, KwsDispatchAction::FetchNeedsYou(new_epoch_for_cancel));
                    }
                    return (
                        self.select_bot_by_index(idx, new_epoch_for_cancel),
                        KwsDispatchAction::None,
                    );
                }
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (
                        self.select_needs_you_option(idx, new_epoch_for_cancel),
                        KwsDispatchAction::None,
                    );
                }
            }
            other if crate::command_parser::is_bot_name_command(other) => {
                if matches!(
                    self.state,
                    VoiceState::ChoosingBot
                        | VoiceState::CommandPalette
                        | VoiceState::ChoosingBotToOpen
                ) {
                    if let Some(bot) = crate::daemon_bg::resolve_bot_for_keyword(other, &self.bots) {
                        if self.state == VoiceState::ChoosingBotToOpen {
                            self.enter_opening_bot(
                                new_epoch_for_cancel,
                                bot.clone(),
                                &format!("switch_picker_bot:{}", other),
                            );
                            return (
                                true,
                                KwsDispatchAction::OpenBotWindow(new_epoch_for_cancel, bot),
                            );
                        }
                        if self.pending_prompt.trim().is_empty() {
                            self.wake_with_preselected_bot(
                                new_epoch_for_cancel,
                                bot,
                                &format!("kws_choosing_bot:{}", other),
                            );
                        } else {
                            self.enter_preview_confirm(bot);
                        }
                        return (true, KwsDispatchAction::None);
                    }
                }
            }
            _ => {}
        }
        (false, KwsDispatchAction::None)
    }
}
