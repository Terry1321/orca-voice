use super::control::{APP_CMD_PREFIX, COMPOSE_CMD_PREFIX, CONTACT_CMD_PREFIX, HOME_CMD, SEARCH_BY_VOICE_CMD};
use super::desktop::Dictation;
use crate::plugins::orca::names::{resolve_bot_for_keyword, resolve_open_bot_for_keyword};
use crate::logger;
use crate::session::{SessionEffect, ListeningFastAction, VoiceState, VoiceStateMachine};
use serde_json::json;
use std::time::Instant;

impl VoiceStateMachine {
    /// v6.2.0 P0-1: In `Listening` / `ListeningNeedsYouCustom`, ALL mid-speech finish / switch /
    /// needs-you fast actions are PERMANENTLY REMOVED so dictation is NEVER interrupted mid-sentence!
    /// Only explicit 4-char emergency escape phrases (`取消操作 / 关闭窗口 / 退出小冰 / 退出小卡`) can exit.
    pub fn on_listening_command(&mut self, kw: &str, new_epoch: u64) -> ListeningFastAction {
        if !matches!(
            self.state,
            VoiceState::Listening | VoiceState::ListeningNeedsYouCustom
        ) {
            return ListeningFastAction::None;
        }

        match kw {
            "取消操作" if self.reopen_draft("已停止收音", "kws_listening:取消操作") => ListeningFastAction::CancelStandby,
            "取消操作" | "关闭窗口" | "退出小冰" | "退出小卡" => {
                logger::log_event(
                    "kws_listening_fast",
                    json!({ "keyword": kw, "action": "cancel_standby", "epoch": new_epoch }),
                );
                self.cancel_to_standby(new_epoch, &format!("kws_listening:{}", kw));
                ListeningFastAction::CancelStandby
            }
            _ => ListeningFastAction::None,
        }
    }

    pub fn on_command(
        &mut self,
        kw: &str,
        new_epoch_for_cancel: u64,
    ) -> (bool, SessionEffect) {
        logger::log_event(
            "kws_cmd_hit",
            json!({
                "state": self.state.as_str(),
                // A drafted message is the user's text, not a command name.
                "keyword": if kw.starts_with(COMPOSE_CMD_PREFIX) { COMPOSE_CMD_PREFIX } else { kw },
                "epoch": self.epoch,
            }),
        );
        self.last_activity_at = Instant::now();
        if kw.starts_with(APP_CMD_PREFIX) || kw.starts_with(CONTACT_CMD_PREFIX) {
            return self.on_switch_command(kw, new_epoch_for_cancel);
        }
        if let Some(text) = kw.strip_prefix(COMPOSE_CMD_PREFIX) {
            return self.start_compose(text, new_epoch_for_cancel);
        }
        if kw == SEARCH_BY_VOICE_CMD {
            if !crate::plugins::DESK.contains(&self.state.as_str()) {
                return (false, SessionEffect::None);
            }
            self.start_dictation(Dictation::Search, new_epoch_for_cancel, "voice_search");
            return (true, SessionEffect::None);
        }
        if kw == "继续说" {
            return (self.continue_draft(new_epoch_for_cancel), SessionEffect::None);
        }
        if kw == HOME_CMD {
            if !crate::plugins::DESK_AND_BROWSING.contains(&self.state.as_str()) {
                return (false, SessionEffect::None);
            }
            self.wake_command_palette(new_epoch_for_cancel, false, "go_home");
            return (true, SessionEffect::None);
        }
        if self.state == VoiceState::PreviewWeChatDraft {
            match kw {
                "确认发送" => return self.confirm_draft(true, None, new_epoch_for_cancel),
                "填入" => return self.confirm_draft(false, None, new_epoch_for_cancel),
                "重说" => return (self.redo_draft(new_epoch_for_cancel), SessionEffect::None),
                _ => {}
            }
        }
        if let Some(control) = self.on_control_command(kw, new_epoch_for_cancel) {
            return control;
        }
        match kw {
            "关闭" | "取消" | "退出" | "算了" | "关闭窗口" | "取消发送" | "取消操作"
            | "退出小冰" | "退出小卡" => {
                self.cancel_to_standby(new_epoch_for_cancel, &format!("kws_cmd:{}", kw));
                return (true, SessionEffect::None);
            }
            "查看待处理" | "第零个" => {
                let browsing = crate::plugins::DESK_AND_BROWSING.contains(&self.state.as_str());
                if browsing || self.state == VoiceState::ChoosingBot {
                    self.enter_loading_needs_you(new_epoch_for_cancel, "kws_cmd:查看待处理");
                    return (true, SessionEffect::FetchNeedsYou(new_epoch_for_cancel));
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
                        SessionEffect::OpenBotWindow(new_epoch_for_cancel, bot),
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
                    if let Some(bot) = resolve_open_bot_for_keyword(kw_open, &self.bots) {
                        self.enter_opening_bot(
                            new_epoch_for_cancel,
                            bot.clone(),
                            &format!("kws_cmd:{}", kw_open),
                        );
                        return (
                            true,
                            SessionEffect::OpenBotWindow(new_epoch_for_cancel, bot),
                        );
                    }
                }
            }
            "往下滚" | "往下翻" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, SessionEffect::ScrollNeedsYou("down"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_down",
                    );
                    return (true, SessionEffect::ScrollOrcaChat(self.epoch, "down"));
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (false, SessionEffect::ScrollOrcaChat(self.epoch, "down"));
                }
            }
            "往上滚" | "往上翻" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, SessionEffect::ScrollNeedsYou("up"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_up",
                    );
                    return (true, SessionEffect::ScrollOrcaChat(self.epoch, "up"));
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (false, SessionEffect::ScrollOrcaChat(self.epoch, "up"));
                }
            }
            "滚到底部" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, SessionEffect::ScrollNeedsYou("bottom"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_bottom",
                    );
                    return (
                        true,
                        SessionEffect::ScrollOrcaChat(self.epoch, "bottom"),
                    );
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (
                        false,
                        SessionEffect::ScrollOrcaChat(self.epoch, "bottom"),
                    );
                }
            }
            "滚到顶部" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (false, SessionEffect::ScrollNeedsYou("top"));
                }
                if self.state == VoiceState::CommandPalette {
                    self.enter_reading_orca_chat(
                        new_epoch_for_cancel,
                        None,
                        "kws_palette_scroll_top",
                    );
                    return (true, SessionEffect::ScrollOrcaChat(self.epoch, "top"));
                }
                if self.state == VoiceState::ReadingOrcaChat {
                    self.last_activity_at = Instant::now();
                    return (false, SessionEffect::ScrollOrcaChat(self.epoch, "top"));
                }
            }
            "回复" => {
                if self.state == VoiceState::ReadingOrcaChat {
                    return (
                        self.start_speak_from_reading(new_epoch_for_cancel, "kws_reading_reply"),
                        SessionEffect::None,
                    );
                }
            }
            "下一个" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (self.needs_you_next(), SessionEffect::None);
                }
            }
            "上一个" => {
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (self.needs_you_prev(), SessionEffect::None);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    return (self.needs_you_back_to_options(), SessionEffect::None);
                }
            }
            "重选" => {
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    return (self.needs_you_back_to_options(), SessionEffect::None);
                }
                if self.state == VoiceState::PreviewConfirm {
                    self.enter_choosing_bot("kws_cmd:重选");
                    return (true, SessionEffect::None);
                }
            }
            "重说" => {
                if matches!(self.state, VoiceState::PreviewConfirm | VoiceState::ChoosingBot) {
                    self.retry_speak(new_epoch_for_cancel, "kws_cmd:重说");
                    return (true, SessionEffect::None);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    if self.needs_you_reply_option_index.is_none() {
                        return (
                            self.start_needs_you_custom_reply(new_epoch_for_cancel),
                            SessionEffect::None,
                        );
                    }
                    return (self.needs_you_back_to_options(), SessionEffect::None);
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
                    return (true, SessionEffect::None);
                }
                if self.state == VoiceState::PreviewConfirm {
                    self.enter_choosing_bot("kws_cmd:换机器人");
                    return (true, SessionEffect::None);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    return (self.needs_you_back_to_options(), SessionEffect::None);
                }
            }
            "确认发送" => {
                if self.state == VoiceState::PreviewConfirm {
                    let body = self.pending_prompt.clone();
                    let dispatch = self
                        .prepare_confirmed_send(&body, self.epoch)
                        .map(|(e, b, m)| SessionEffect::SendBot(e, b, m))
                        .unwrap_or(SessionEffect::None);
                    return (true, dispatch);
                }
                if self.state == VoiceState::ConfirmingNeedsYouReply {
                    let body = self.needs_you_reply_text.clone();
                    let dispatch = self
                        .prepare_needs_you_send(&body, self.epoch)
                        .map(|(e, it, m)| SessionEffect::SendNeedsYou(e, it, m))
                        .unwrap_or(SessionEffect::None);
                    return (true, dispatch);
                }
            }
            "发送" | "发出去" => {
                // v6.2.0 P0-2: ALL bots (normal & high-risk) strictly require full 4-char 「确认发送」!
                if matches!(
                    self.state,
                    VoiceState::PreviewConfirm | VoiceState::ConfirmingNeedsYouReply
                ) {
                    self.status_hint = "请说完整「确认发送」或点击「确认发送」按钮".to_string();
                    return (true, SessionEffect::None);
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
                            SessionEffect::OpenBotWindow(new_epoch_for_cancel, bot),
                        );
                    }
                    return (false, SessionEffect::None);
                }
                if matches!(self.state, VoiceState::ChoosingBot | VoiceState::CommandPalette) {
                    if self.state == VoiceState::CommandPalette && idx == 0 {
                        self.enter_loading_needs_you(new_epoch_for_cancel, "kws_palette_0");
                        return (true, SessionEffect::FetchNeedsYou(new_epoch_for_cancel));
                    }
                    return (
                        self.select_bot_by_index(idx, new_epoch_for_cancel),
                        SessionEffect::None,
                    );
                }
                if self.state == VoiceState::ReviewingNeedsYou {
                    return (
                        self.select_needs_you_option(idx, new_epoch_for_cancel),
                        SessionEffect::None,
                    );
                }
            }
            other if crate::plugins::orca::cards::is_bot_name_command(other) => {
                if matches!(
                    self.state,
                    VoiceState::ChoosingBot
                        | VoiceState::CommandPalette
                        | VoiceState::ChoosingBotToOpen
                ) {
                    if let Some(bot) = resolve_bot_for_keyword(other, &self.bots) {
                        if self.state == VoiceState::ChoosingBotToOpen {
                            self.enter_opening_bot(
                                new_epoch_for_cancel,
                                bot.clone(),
                                &format!("switch_picker_bot:{}", other),
                            );
                            return (
                                true,
                                SessionEffect::OpenBotWindow(new_epoch_for_cancel, bot),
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
                        return (true, SessionEffect::None);
                    }
                }
            }
            _ => {}
        }
        (false, SessionEffect::None)
    }
}
