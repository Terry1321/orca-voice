use crate::command_parser::{
    asr_supports_ordinal_index, extract_mentioned_digits, has_confirm_send_blocker,
    has_negation_or_edit_intent, has_open_window_prefix, is_command_allowed_in_state,
    ordinal_keyword_index, parse_spoken_card_command_with_bots,
};
use crate::logger;
use crate::orca_cli::BotEntry;
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardArbitrationOutcome {
    Command(String, &'static str),
    AmbiguousOrdinal,
    None,
}

pub(crate) fn is_irreversible_send_cmd(kw: &str) -> bool {
    matches!(kw, "发送" | "发出去" | "确认发送")
}

pub(crate) fn is_confirm_state(state_str: &str) -> bool {
    matches!(state_str, "preview_confirm" | "confirming_needs_you_reply")
}

pub(crate) fn is_ordinal_selection_cmd(kw: &str) -> bool {
    ordinal_keyword_index(kw).is_some()
}

/// Deterministic ASR-first arbitration for finalized card utterances (v6.0.2 + v6.1.1 + v6.1.2).
#[cfg(test)]
pub fn arbitrate_card_final_command(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_send_kws: Option<&str>,
    state_str: &str,
) -> CardArbitrationOutcome {
    arbitrate_card_final_command_full(
        asr_text,
        pending_ordinal_kws,
        &[],
        pending_send_kws,
        state_str,
    )
}

#[cfg(test)]
pub fn arbitrate_card_final_command_full(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_bot_kws: &[String],
    pending_send_kws: Option<&str>,
    state_str: &str,
) -> CardArbitrationOutcome {
    arbitrate_card_final_command_v611(
        asr_text,
        pending_ordinal_kws,
        pending_bot_kws,
        pending_send_kws,
        None,
        None,
        state_str,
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
    arbitrate_card_final_command_v612(
        asr_text,
        pending_ordinal_kws,
        pending_bot_kws,
        pending_send_kws,
        pending_scroll_kws,
        pending_reply_kws,
        None,
        state_str,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn arbitrate_card_final_command_v612(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_bot_kws: &[String],
    pending_send_kws: Option<&str>,
    pending_scroll_kws: Option<&str>,
    pending_reply_kws: Option<&str>,
    pending_switch_kws: Option<&str>,
    state_str: &str,
) -> CardArbitrationOutcome {
    arbitrate_card_final_command_v613(
        asr_text,
        pending_ordinal_kws,
        pending_bot_kws,
        pending_send_kws,
        pending_scroll_kws,
        pending_reply_kws,
        pending_switch_kws,
        None,
        state_str,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn arbitrate_card_final_command_v613(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_bot_kws: &[String],
    pending_send_kws: Option<&str>,
    pending_scroll_kws: Option<&str>,
    pending_reply_kws: Option<&str>,
    pending_switch_kws: Option<&str>,
    pending_close_kws: Option<&str>,
    state_str: &str,
) -> CardArbitrationOutcome {
    arbitrate_card_final_command_v613_with_bots(
        asr_text,
        pending_ordinal_kws,
        pending_bot_kws,
        pending_send_kws,
        pending_scroll_kws,
        pending_reply_kws,
        pending_switch_kws,
        pending_close_kws,
        state_str,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
pub fn arbitrate_card_final_command_v613_with_bots(
    asr_text: &str,
    pending_ordinal_kws: &[String],
    pending_bot_kws: &[String],
    pending_send_kws: Option<&str>,
    pending_scroll_kws: Option<&str>,
    pending_reply_kws: Option<&str>,
    pending_switch_kws: Option<&str>,
    pending_close_kws: Option<&str>,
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
                    let open_kw = format!("打开:{}", target);
                    if is_command_allowed_in_state(&open_kw, state_str) {
                        return CardArbitrationOutcome::Command(open_kw, "asr_prefix_plus_kws_bot");
                    }
                }
            } else if !has_open_window_prefix(asr_text)
                && is_command_allowed_in_state(bkw, state_str)
            {
                return CardArbitrationOutcome::Command(bkw.to_string(), "kws_bot_tail_verified");
            }
        }
    }

    // v6.2.0 STRICT unified 4-char 「确认发送」 gate for ALL bots (P1-2 hardened):
    // - ONLY `确认发送` is accepted (bare 2-char `发送`/`发出去` NEVER sends!).
    // - Empty ASR (`norm_len == 0`) is STRICTLY FORBIDDEN from triggering send!
    // - Strictly rejects ALL negations, questions (`?`/`？`/`吗`/`么`/`呢`/`是否`/`别`/`不`/`没`/`暂`)!
    if let Some(send_kw) = pending_send_kws {
        let norm = crate::llama::strip_punct_and_space(asr_text);
        let norm_len = norm.chars().count();
        let body = norm
            .strip_suffix('吧')
            .or_else(|| norm.strip_suffix('啊'))
            .or_else(|| norm.strip_suffix('呀'))
            .unwrap_or(&norm);
        let confirm_pos = body.find("确认").or_else(|| body.find("确定"));
        let prefix_short = confirm_pos
            .map(|byte_idx| body[..byte_idx].chars().count() <= 2)
            .unwrap_or(false);
        let tail_has_send = confirm_pos
            .map(|byte_idx| {
                let tail = &body[byte_idx..];
                tail.chars().count() <= 5
                    && (tail.contains('发')
                        || tail.contains('送')
                        || tail.contains("回复")
                        || tail.contains("提交"))
            })
            .unwrap_or(false);
        let clean_send = send_kw == "确认发送"
            && (4..=8).contains(&norm_len)
            && !has_confirm_send_blocker(asr_text)
            && prefix_short
            && tail_has_send;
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
        let norm_len = crate::llama::strip_punct_and_space(asr_text)
            .chars()
            .count();
        if !has_negation_or_edit_intent(asr_text)
            && (norm_len == 0 || norm_len <= 6)
            && is_command_allowed_in_state(skw, state_str)
        {
            return CardArbitrationOutcome::Command(skw.to_string(), "kws_scroll_tail_verified");
        }
    }

    if let Some(rkw) = pending_reply_kws {
        let norm_len = crate::llama::strip_punct_and_space(asr_text)
            .chars()
            .count();
        if state_str == "reading_orca_chat"
            && !has_negation_or_edit_intent(asr_text)
            && !has_open_window_prefix(asr_text)
            && (norm_len == 0 || norm_len <= 4)
            && is_command_allowed_in_state(rkw, state_str)
        {
            return CardArbitrationOutcome::Command(rkw.to_string(), "kws_reply_tail_verified");
        }
    }

    // P1-2: Deferred switch-bot KWS arbitration — blocks negation, open-window prefixes,
    // casual long sentences, and strictly blocks "换一个" in CommandPalette while allowing it in ReadingOrcaChat!
    if let Some(sw_kw) = pending_switch_kws {
        let norm = crate::llama::strip_punct_and_space(asr_text);
        let norm_len = norm.chars().count();
        let allowed_in_state = matches!(state_str, "command_palette" | "reading_orca_chat")
            && is_command_allowed_in_state(sw_kw, state_str);
        let reading_huanyige = state_str == "reading_orca_chat" && norm == "换一个";
        let blocked_palette_huanyige = state_str == "command_palette" && norm == "换一个";
        let clean_switch = reading_huanyige
            || (!has_negation_or_edit_intent(asr_text)
                && !has_open_window_prefix(asr_text)
                && (norm_len == 0
                    || (norm_len <= 6
                        && (norm.contains('切')
                            || norm.contains('换')
                            || norm.contains("机器人")))));
        if allowed_in_state && clean_switch && !blocked_palette_huanyige {
            return CardArbitrationOutcome::Command(
                "切换机器人".to_string(),
                "kws_switch_tail_verified",
            );
        }
    }

    // v6.1.3: Deferred 2-char close KWS in reading states ("算了"/"退出"/"取消"):
    // - "算了" STRICTLY requires explicit ASR corroboration (prevents false exit on empty/unrelated ASR!)
    // - "退出"/"取消" require short ASR (<= 6 chars) without open-window prefix and with corroboration when non-empty.
    if let Some(ckw) = pending_close_kws {
        let norm = crate::llama::strip_punct_and_space(asr_text);
        let norm_len = norm.chars().count();
        if is_command_allowed_in_state(ckw, state_str)
            && norm_len <= 6
            && !has_open_window_prefix(asr_text)
        {
            let asr_corroborates = norm.contains('算')
                || norm.contains('关')
                || norm.contains('退')
                || norm.contains('取')
                || norm.contains('消');
            let accepted = if ckw == "算了" {
                asr_corroborates
            } else {
                norm_len == 0 || asr_corroborates
            };
            if accepted {
                return CardArbitrationOutcome::Command(ckw.to_string(), "kws_close_tail_verified");
            }
        }
    }

    CardArbitrationOutcome::None
}
