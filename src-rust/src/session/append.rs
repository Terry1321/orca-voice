//! 「继续说」 on a card that shows a text before it is sent: more dictation, added behind that text. Until
//! the new words are there the text is only put aside; whatever goes wrong, the card comes back with it.
use super::desktop::Dictation;
use super::{VoiceState, VoiceStateMachine};

const SPEAK_ON: &str = "请接着说，新内容会加在原文后面（原文已保留）";

/// The card as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PutAside {
    card: VoiceState,
    text: String,
    recipient: String,
    option_index: Option<usize>,
}

/// The new words directly behind the old ones; only Latin words need a space between them.
pub fn join(old: &str, new: &str) -> String {
    let (old, new) = (old.trim_end(), new.trim());
    let latin = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let gap = if latin(old.chars().last()) && latin(new.chars().next()) { " " } else { "" };
    format!("{old}{gap}{new}")
}

impl VoiceStateMachine {
    /// The text that waits for more, for the dictation card.
    pub fn text_before(&self) -> &str {
        self.put_aside.as_ref().map_or("", |p| p.text.as_str())
    }

    pub fn continue_draft(&mut self, new_epoch: u64) -> bool {
        let text = match self.state {
            VoiceState::PreviewConfirm | VoiceState::PreviewWeChatDraft => self.pending_prompt.clone(),
            VoiceState::ConfirmingNeedsYouReply => self.needs_you_reply_text.clone(),
            _ => return false,
        };
        let put_aside = PutAside {
            card: self.state,
            text,
            recipient: self.wechat_recipient.clone(),
            option_index: self.needs_you_reply_option_index,
        };
        match self.state {
            VoiceState::PreviewWeChatDraft => {
                let recipient = self.wechat_recipient.clone();
                self.start_dictation(Dictation::WeChat { recipient }, new_epoch, "draft_continue");
            }
            VoiceState::PreviewConfirm => match self.selected_bot.clone() {
                Some(bot) => self.wake_with_preselected_bot(new_epoch, bot, "draft_continue"),
                None => {
                    self.begin_listening(new_epoch);
                    self.set_state(VoiceState::Listening, "draft_continue");
                }
            },
            _ => {
                if !self.start_needs_you_custom_reply(new_epoch) {
                    return false;
                }
            }
        }
        self.status_hint = SPEAK_ON.to_string();
        self.put_aside = Some(put_aside);
        true
    }

    /// The dictation is over. True when it was for a text put aside: its card is open again, with `more`
    /// behind the text. No words, 「取消」 and 「重说」 add nothing.
    pub(super) fn finish_append(&mut self, more: &str) -> bool {
        let taken_back = crate::llama::is_exact_short_cancel(more) || crate::llama::is_clear_retry_intent(more);
        if more.trim().is_empty() || taken_back {
            let why = if taken_back { "这次说的没有加上" } else { "没有录到新内容" };
            return self.reopen_draft(why, "draft_nothing_added");
        }
        let Some(p) = self.put_aside.take() else {
            return false;
        };
        let text = join(&p.text, more);
        self.live_text = more.to_string();
        self.show_draft(PutAside { text, option_index: None, ..p }, None, "draft_continued");
        true
    }

    /// Nothing was added. True when there was a text to go back to.
    pub(super) fn reopen_draft(&mut self, why: &str, reason: &str) -> bool {
        let Some(p) = self.put_aside.take() else {
            return false;
        };
        self.live_text.clear();
        self.show_draft(p, Some(format!("{why}，原文没有变")), reason);
        true
    }

    fn show_draft(&mut self, p: PutAside, hint: Option<String>, reason: &str) {
        self.wetype_active = false;
        self.wetype_release_requested = false;
        self.wetype_release_requested_at = None;
        self.fallback_asr_transcribing = false;
        match p.card {
            VoiceState::PreviewWeChatDraft => self.enter_draft(p.recipient, p.text, super::desktop::DRAFT_HINT.to_string()),
            VoiceState::ConfirmingNeedsYouReply => {
                self.needs_you_reply_text = p.text;
                self.needs_you_reply_option_index = p.option_index;
                self.enter_confirming_needs_you_reply(reason);
            }
            _ => {
                self.pending_prompt = p.text;
                match self.selected_bot.clone() {
                    Some(bot) => self.enter_preview_confirm(bot),
                    None => {
                        self.status_hint = "请编辑待发内容后选择机器人".to_string();
                        self.set_state(VoiceState::PreviewConfirm, reason);
                    }
                }
            }
        }
        if let Some(hint) = hint {
            self.status_hint = hint;
        }
    }
}
