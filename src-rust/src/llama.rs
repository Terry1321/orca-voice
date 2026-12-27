use crate::config::AppConfig;
use crate::logger;
use crate::orca_cli::BotEntry;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RouterDecision {
    pub action: String,
    pub bot_name: Option<String>,
    pub option_index: Option<i32>,
    pub clean_message: Option<String>,
    pub utterance_complete: bool,
    pub explicit_send_trigger: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteTrace {
    pub decision: RouterDecision,
    pub latency_ms: u64,
    pub via: String,
    pub raw_output: String,
    pub guardrail_notes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ListeningWire {
    action: String,
    bot: Option<String>,
    msg: Option<String>,
    done: bool,
    #[allow(dead_code)]
    send: bool,
}

struct LlamaProcState {
    child: Option<Child>,
    last_used: Instant,
    starting: bool,
    warmed: bool,
}

pub struct LlamaServerManager {
    cfg: AppConfig,
    state: Arc<Mutex<LlamaProcState>>,
}

impl LlamaServerManager {
    pub fn new(cfg: AppConfig) -> Self {
        Self {
            cfg,
            state: Arc::new(Mutex::new(LlamaProcState {
                child: None,
                last_used: Instant::now(),
                starting: false,
                warmed: false,
            })),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.cfg.llama_port)
    }

    pub fn is_running(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        if let Some(ref mut ch) = st.child {
            match ch.try_wait() {
                Ok(None) => return true,
                _ => {
                    st.child = None;
                    st.warmed = false;
                }
            }
        }
        false
    }

    pub fn touch(&self) {
        let mut st = self.state.lock().unwrap();
        st.last_used = Instant::now();
    }

    pub fn ensure_running(&self) -> Result<(), String> {
        {
            let mut st = self.state.lock().unwrap();
            st.last_used = Instant::now();
            if let Some(ref mut ch) = st.child {
                if matches!(ch.try_wait(), Ok(None)) {
                    if !st.starting {
                        return Ok(());
                    }
                } else {
                    st.child = None;
                    st.warmed = false;
                }
            }
            if st.child.is_none() && !st.starting {
                st.starting = true;
                let mut cmd = Command::new(&self.cfg.llama_server_exe);
                cmd.args([
                    "-m",
                    &self.cfg.qwen_gguf_model,
                    "-ngl",
                    "0",
                    "-c",
                    &self.cfg.llm_ctx_size.to_string(),
                    "-t",
                    &self.cfg.llm_threads.to_string(),
                    "-tb",
                    "8",
                    "-np",
                    "1",
                    "-fa",
                    "on",
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &self.cfg.llama_port.to_string(),
                    "--no-webui",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);

                let child = cmd
                    .spawn()
                    .map_err(|e| format!("Failed to start llama-server: {}", e))?;
                let pid = child.id();
                st.child = Some(child);
                st.warmed = false;
                logger::log_event(
                    "llama_lifecycle",
                    json!({ "action": "spawned", "pid": pid, "port": self.cfg.llama_port }),
                );
            }
        }

        let health_url = format!("{}/health", self.base_url());
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(400))
            .timeout_read(Duration::from_millis(800))
            .build();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok(resp) = agent.get(&health_url).call() {
                if resp.status() == 200 {
                    let mut st = self.state.lock().unwrap();
                    st.starting = false;
                    st.last_used = Instant::now();
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let mut st = self.state.lock().unwrap();
        st.starting = false;
        Err("llama-server health timeout".to_string())
    }

    #[allow(dead_code)]
    pub fn prewarm_async(self: &Arc<Self>, bots: Vec<BotEntry>) {
        let mgr = Arc::clone(self);
        std::thread::spawn(move || {
            if mgr.ensure_running().is_err() {
                return;
            }
            let already_warmed = { mgr.state.lock().unwrap().warmed };
            if already_warmed {
                return;
            }
            let sys_prompt = build_listening_system_prompt(&bots);
            let prompt = format!(
                "<|im_start|>system\n{}\n<|im_end|>\n<|im_start|>user\n测试\n<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n",
                sys_prompt
            );
            let payload = json!({
                "prompt": prompt,
                "n_predict": 1,
                "temperature": 0.0,
                "top_k": 1,
                "seed": 42,
                "cache_prompt": true
            });
            let url = format!("{}/completion", mgr.base_url());
            let agent = ureq::AgentBuilder::new()
                .timeout_read(Duration::from_secs(10))
                .build();
            if agent.post(&url).send_json(payload).is_ok() {
                let mut st = mgr.state.lock().unwrap();
                st.warmed = true;
                st.last_used = Instant::now();
                logger::log_event("llama_lifecycle", json!({ "action": "prewarmed" }));
            }
        });
    }

    pub fn maybe_unload_if_idle(&self, in_standby: bool) -> bool {
        if !in_standby {
            return false;
        }
        let mut st = self.state.lock().unwrap();
        if st.child.is_some()
            && !st.starting
            && st.last_used.elapsed() >= Duration::from_secs(self.cfg.llm_idle_unload_sec)
        {
            if let Some(mut ch) = st.child.take() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
            st.warmed = false;
            logger::log_event(
                "llama_lifecycle",
                json!({ "action": "idle_unloaded", "idle_sec": self.cfg.llm_idle_unload_sec }),
            );
            return true;
        }
        false
    }

    pub fn stop(&self) {
        let mut st = self.state.lock().unwrap();
        if let Some(mut ch) = st.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        st.starting = false;
        st.warmed = false;
    }
}

impl Drop for LlamaServerManager {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn strip_punct_and_space(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(
                    c,
                    ',' | '.'
                        | '!'
                        | '?'
                        | ';'
                        | ':'
                        | '，'
                        | '。'
                        | '！'
                        | '？'
                        | '、'
                        | '；'
                        | '：'
                        | '“'
                        | '”'
                        | '"'
                        | '\''
                        | '…'
                        | '~'
                        | '-'
                        | '_'
                        | '（'
                        | '）'
                        | '('
                        | ')'
                )
        })
        .collect::<String>()
        .to_lowercase()
}

fn trim_edge_punct(s: &str) -> &str {
    s.trim().trim_matches(|c: char| {
        matches!(
            c,
            ',' | '.' | '!' | '?' | ';' | ':' | '，' | '。' | '！' | '？' | '、' | '；' | '：' | ' '
        )
    })
}

/// Broad deterministic cancel/exit detector (works in EVERY state, handles phrases like
/// "先取消", "不要发送", "等一下别发", "发个嗨给主助理，取消").
pub fn is_cancel_intent(text: &str) -> bool {
    let norm = strip_punct_and_space(text);
    if norm.is_empty() {
        return false;
    }
    const EXACT_CANCEL: &[&str] = &[
        "退出", "关闭", "取消", "算了", "不用了", "关掉", "停止", "别发了", "不要发了",
        "不发了", "不发", "不要发", "不要发送", "取消发送", "结束", "算了不用了", "不用发了",
        "关了吧", "退了吧", "先取消", "先退出", "先算了", "停一下", "等一下别发", "不对取消",
        "不用发", "取消吧", "退出吧", "exit", "cancel", "close", "quit",
    ];
    if EXACT_CANCEL.contains(&norm.as_str()) {
        return true;
    }
    // Trailing cancel command (e.g. "发个嗨给主助理，取消" / "...不对算了")
    const TAIL_CANCEL: &[&str] = &[
        "取消", "退出", "算了", "别发了", "不要发了", "不要发送", "不发了", "不用了",
        "取消发送", "关掉", "关闭",
    ];
    for tail in TAIL_CANCEL {
        if norm.ends_with(tail) {
            return true;
        }
    }
    // Short utterance containing strong cancel phrases
    norm.chars().count() <= 10
        && (norm.contains("取消")
            || norm.contains("退出")
            || norm.contains("别发")
            || norm.contains("不要发")
            || norm.contains("不发了")
            || norm.contains("算了"))
}

/// Strict short-utterance cancel detector for locked-bot dictation (v6.1):
/// Only matches standalone cancel phrases (`取消`/`算了`/`取消发送`/`退出`/`关闭` etc.),
/// NEVER cancels a real multi-word message that happens to end with "取消" or "关闭"!
pub fn is_exact_short_cancel(text: &str) -> bool {
    let norm = strip_punct_and_space(text);
    if norm.is_empty() || norm.chars().count() > 6 {
        return false;
    }
    const EXACT_CANCEL: &[&str] = &[
        "退出", "关闭", "取消", "算了", "不用了", "关掉", "停止", "别发了", "不要发了",
        "不发了", "不发", "不要发", "不要发送", "取消发送", "结束", "算了不用了", "不用发了",
        "关了吧", "退了吧", "先取消", "先退出", "先算了", "等一下别发", "不对取消",
        "不用发", "取消吧", "退出吧", "关闭窗口", "取消操作", "exit", "cancel", "close", "quit",
    ];
    EXACT_CANCEL.contains(&norm.as_str())
}

pub fn is_clear_retry_intent(text: &str) -> bool {
    let norm = strip_punct_and_space(text);
    matches!(
        norm.as_str(),
        "清空" | "重说" | "重新说" | "删掉重说" | "清除" | "全部清空" | "重新来" | "清空重说"
    )
}

/// 0ms deterministic fast-path detector for "有没有什么需要我的 / 待处理任务"
/// (skips LLM completely and NEVER sends as a chat message!).
pub fn is_check_needs_you_intent(text: &str) -> bool {
    let norm = strip_punct_and_space(text);
    if norm.is_empty() || norm.chars().count() > 20 {
        return false;
    }
    // Exclude explicit message-dispatch phrasing like "给主助理发个消息问需要我做什么"
    if (norm.starts_with("给") || norm.starts_with("帮我往") || norm.starts_with("让") || norm.starts_with("跟"))
        && (norm.contains("发个") || norm.contains("发一条") || norm.contains("发一下") || norm.contains("说"))
    {
        return false;
    }
    const PATTERNS: &[&str] = &[
        "需要我",
        "待处理",
        "要我处理",
        "要我确认",
        "需要处理",
        "待办任务",
        "有没有任务",
        "有啥需要我",
        "有什么需要我",
        "需要我审批",
        "需要我回复",
    ];
    PATTERNS.iter().any(|p| norm.contains(p))
}

/// Delegates to `crate::command_parser::parse_spoken_card_command` (v6.0 modularized).
#[allow(dead_code)]
pub fn parse_spoken_card_command(text: &str, state: &str) -> Option<String> {
    crate::command_parser::parse_spoken_card_command(text, state)
}

/// 100% deterministic parser for `choosing_bot` state (ZERO LLM!).
/// Returns `no_match` for ANY hesitation, filler, or unrelated speech.
pub fn parse_choosing_deterministic(text: &str, bots: &[BotEntry]) -> RouterDecision {
    if is_cancel_intent(text) {
        return RouterDecision {
            action: "cancel_exit".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        };
    }
    if is_clear_retry_intent(text) {
        return RouterDecision {
            action: "clear_retry".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        };
    }

    let norm = strip_punct_and_space(text);
    if norm.is_empty() {
        return RouterDecision {
            action: "no_match".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: false,
            explicit_send_trigger: false,
        };
    }

    // 0 / 其他 / 自定义 / 手动
    if matches!(
        norm.as_str(),
        "0" | "零" | "其他" | "其它" | "选其他" | "自定义" | "手动" | "手动编辑" | "编辑"
    ) {
        return RouterDecision {
            action: "enter_custom".to_string(),
            bot_name: None,
            option_index: Some(0),
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        };
    }

    // Strip optional leading "选" / "选择" / "发给" / "给" / "第" and trailing "个" / "号"
    let stripped = norm
        .trim_start_matches("选择")
        .trim_start_matches("选")
        .trim_start_matches("发给")
        .trim_start_matches("给")
        .trim_start_matches("第")
        .trim_end_matches("个")
        .trim_end_matches("号");

    let parsed_idx: Option<usize> = match stripped {
        "1" | "一" | "壹" => Some(1),
        "2" | "二" | "两" | "贰" => Some(2),
        "3" | "三" | "叁" => Some(3),
        "4" | "四" | "肆" => Some(4),
        "5" | "五" | "伍" => Some(5),
        "6" | "六" | "陆" => Some(6),
        "7" | "七" | "柒" => Some(7),
        "8" | "八" | "捌" => Some(8),
        "9" | "九" | "玖" => Some(9),
        _ => None,
    };

    if let Some(idx) = parsed_idx {
        if let Some(bot) = bots.iter().find(|b| b.index == idx) {
            return RouterDecision {
                action: "select_option".to_string(),
                bot_name: Some(bot.name.clone()),
                option_index: Some(bot.index as i32),
                clean_message: None,
                utterance_complete: true,
                explicit_send_trigger: false,
            };
        }
    }

    // Direct or alias bot name match
    if let Some(bot) = find_mentioned_bot(text, bots) {
        return RouterDecision {
            action: "select_option".to_string(),
            bot_name: Some(bot.name.clone()),
            option_index: Some(bot.index as i32),
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        };
    }

    // Default safe fallback: NEVER guess a bot!
    RouterDecision {
        action: "no_match".to_string(),
        bot_name: None,
        option_index: None,
        clean_message: None,
        utterance_complete: false,
        explicit_send_trigger: false,
    }
}

/// 100% deterministic parser for `preview_confirm` state (ZERO LLM!).
pub fn parse_preview_deterministic(text: &str) -> RouterDecision {
    if is_cancel_intent(text) {
        return RouterDecision {
            action: "cancel_exit".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        };
    }
    if is_clear_retry_intent(text) {
        return RouterDecision {
            action: "clear_retry".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        };
    }
    let norm = strip_punct_and_space(text);
    if matches!(
        norm.as_str(),
        "确认" | "确认发送" | "确定" | "确定发送" | "发吧" | "发送" | "发出去" | "立刻发" | "是的" | "好的"
    ) {
        return RouterDecision {
            action: "confirm_yes".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: true,
        };
    }
    if matches!(
        norm.as_str(),
        "换机器人" | "换一个" | "换个机器人" | "重选" | "重新选" | "切换机器人"
    ) {
        return RouterDecision {
            action: "change_bot".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        };
    }
    RouterDecision {
        action: "no_match".to_string(),
        bot_name: None,
        option_index: None,
        clean_message: None,
        utterance_complete: false,
        explicit_send_trigger: false,
    }
}

fn bot_aliases(bot_name: &str) -> &'static [&'static str] {
    match bot_name {
        "主助理" | "AssistantBot" => &[
            "主助理",
            "assistantbot",
            "assistant",
            "本机机器人",
            "本机",
            "笔记本",
        ],
        "开发助手" | "DevBot" => &["开发助手", "devbot", "研发助手"],
        "运维助手" | "OpsBot" => &["运维助手", "opsbot"],
        "研究助手" | "ResearchBot" => &["研究助手", "researchbot"],
        "助理" => &["助理"],
        _ => &[],
    }
}

pub fn utterance_mentions_bot(utterance: &str, bot_name: &str) -> bool {
    let sanitized = if bot_name == "助理" {
        utterance.replace("主助理", "")
    } else {
        utterance.to_string()
    };
    let u = sanitized.to_lowercase();
    let b = bot_name.to_lowercase();
    if u.contains(&b) {
        return true;
    }
    let u_compact = strip_punct_and_space(&sanitized);
    let b_compact = strip_punct_and_space(bot_name);
    if !b_compact.is_empty() && u_compact.contains(&b_compact) {
        return true;
    }
    bot_aliases(bot_name)
        .iter()
        .any(|a| u.contains(a) || u_compact.contains(&strip_punct_and_space(a)))
}

/// Find the LAST mentioned bot in utterance (handles self-corrections like "给研究助手不对给开发助手",
/// and distinguishes longer vs shorter names like "主助理" vs "助理" by comparing match END position first, then length).
pub fn find_mentioned_bot<'a>(utterance: &str, bots: &'a [BotEntry]) -> Option<&'a BotEntry> {
    let u = utterance.to_lowercase();
    let mut best: Option<(usize, usize, &'a BotEntry)> = None; // (end_pos, alias_len, bot)
    for bot in bots {
        let b_low = bot.name.to_lowercase();
        if !b_low.is_empty() {
            if let Some(pos) = u.rfind(&b_low) {
                let cand = (pos + b_low.len(), b_low.len(), bot);
                if best.map(|b| (cand.0, cand.1) > (b.0, b.1)).unwrap_or(true) {
                    best = Some(cand);
                }
            }
        }
        for alias in bot_aliases(&bot.name) {
            if let Some(pos) = u.rfind(alias) {
                let cand = (pos + alias.len(), alias.len(), bot);
                if best.map(|b| (cand.0, cand.1) > (b.0, b.1)).unwrap_or(true) {
                    best = Some(cand);
                }
            }
        }
        if bot.server_on.is_none() {
            for alias in &["本机机器人", "本机", "笔记本"] {
                if let Some(pos) = u.rfind(alias) {
                    let cand = (pos + alias.len(), alias.len(), bot);
                    if best.map(|b| (cand.0, cand.1) > (b.0, b.1)).unwrap_or(true) {
                        best = Some(cand);
                    }
                }
            }
        }
    }
    best.map(|x| x.2)
}

/// Strip bare trailing send/finish trigger words deterministically.
pub fn strip_trailing_send_word(text: &str) -> (String, bool) {
    let trimmed = trim_edge_punct(text);
    const SEND_TAILS: &[&str] = &[
        "确认发送", "发出去", "立刻发", "马上发", "说完了", "发送", "好了", "发吧",
    ];
    for tail in SEND_TAILS {
        if let Some(prefix) = trimmed.strip_suffix(tail) {
            let clean = trim_edge_punct(prefix).to_string();
            return (clean, true);
        }
    }
    (trimmed.to_string(), false)
}

/// Strip trailing switching-bot control phrases that WeType might have partially committed.
pub fn strip_trailing_switch_control(text: &str) -> String {
    let mut s = trim_edge_punct(text).to_string();
    const CTRL_TAILS: &[&str] = &[
        "切换机器人",
        "换机器人",
        "选机器人",
        "换个机器人",
        "重新选",
        "换一个",
        "切换",
    ];
    for _ in 0..2 {
        let mut stripped = false;
        for tail in CTRL_TAILS {
            if let Some(prefix) = s.strip_suffix(tail) {
                s = trim_edge_punct(prefix).to_string();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    s
}

/// Deterministic fallback message extractor when LLM is skipped or violates grounding.
pub fn deterministic_clean_message(utterance: &str, bot_name: Option<&str>) -> String {
    let (mut s, _) = strip_trailing_send_word(utterance);

    // Handle explicit self-correction markers ("不对/不是") by keeping the corrected tail
    for corr in ["哦不对", "不对", "啊不是", "不是"] {
        if let Some(idx) = s.rfind(corr) {
            let tail = trim_edge_punct(&s[idx + corr.len()..]);
            if !tail.is_empty() {
                s = tail.to_string();
                break;
            }
        }
    }

    // Remove matched bot name / aliases
    if let Some(bname) = bot_name {
        let mut patterns: Vec<String> = vec![bname.to_string()];
        for a in bot_aliases(bname) {
            patterns.push((*a).to_string());
        }
        patterns.sort_by_key(|a| std::cmp::Reverse(a.len()));
        let s_low = s.to_lowercase();
        for pat in patterns {
            let pat_low = pat.to_lowercase();
            if let Some(pos) = s_low.find(&pat_low) {
                // Only splice if ASCII/char boundaries align cleanly
                if s.is_char_boundary(pos) && s.is_char_boundary(pos + pat_low.len()) {
                    let before = trim_edge_punct(&s[..pos]);
                    let after = trim_edge_punct(&s[pos + pat_low.len()..]);
                    // Clean routing connectors around bot name
                    let before_clean = before
                        .trim_end_matches("里面")
                        .trim_end_matches("里")
                        .trim_end_matches("发给")
                        .trim_end_matches("给")
                        .trim_end_matches("往")
                        .trim_end_matches("跟")
                        .trim_end_matches("让")
                        .trim_end_matches("请")
                        .trim_end_matches("帮我")
                        .trim();
                    let after_clean = after
                        .trim_start_matches("里面")
                        .trim_start_matches("里")
                        .trim_start_matches("说一下")
                        .trim_start_matches("说一句")
                        .trim_start_matches("说")
                        .trim_start_matches("发一下")
                        .trim_start_matches("发一句")
                        .trim_start_matches("发一条")
                        .trim_start_matches("发一个")
                        .trim_start_matches("发个")
                        .trim_start_matches("发")
                        .trim();
                    let combined = match (before_clean.is_empty(), after_clean.is_empty()) {
                        (true, false) => after_clean.to_string(),
                        (false, true) => before_clean
                            .trim_start_matches("帮我")
                            .trim_start_matches("请")
                            .trim_start_matches("发一句")
                            .trim_start_matches("发一条")
                            .trim_start_matches("发一个")
                            .trim_start_matches("发个")
                            .trim()
                            .to_string(),
                        (false, false) => {
                            // e.g. "帮我发个嗨给主助理" -> before="帮我发个嗨", after=""
                            let b2 = before_clean
                                .trim_start_matches("帮我")
                                .trim_start_matches("请")
                                .trim_start_matches("发一句")
                                .trim_start_matches("发一条")
                                .trim_start_matches("发一个")
                                .trim_start_matches("发个")
                                .trim();
                            if b2.is_empty() {
                                after_clean.to_string()
                            } else {
                                format!("{} {}", b2, after_clean).trim().to_string()
                            }
                        }
                        (true, true) => String::new(),
                    };
                    s = combined;
                    break;
                }
            }
        }
    }

    trim_edge_punct(&s).to_string()
}

/// Check if utterance is empty, bare control word, filler, or ONLY a bot name with no content.
fn is_bare_or_empty_utterance(text: &str, bots: &[BotEntry]) -> bool {
    let norm = strip_punct_and_space(text);
    if norm.is_empty() {
        return true;
    }
    const BARE_WORDS: &[&str] = &[
        "发", "发了", "发送", "发出去", "发吧", "好了", "立刻发", "马上发", "发个", "发一个",
        "发给", "帮我", "帮我发", "给", "往", "跟", "让", "嗯", "啊", "呃", "哦", "喂", "那个",
        "这个", "一下", "看", "你好", "hi", "hello",
    ];
    if BARE_WORDS.contains(&norm.as_str()) {
        return true;
    }
    // Check if utterance is ONLY routing words + bot name with zero actual message
    if let Some(bot) = find_mentioned_bot(text, bots) {
        let rem = deterministic_clean_message(text, Some(&bot.name));
        let rem_norm = strip_punct_and_space(&rem);
        if rem_norm.is_empty()
            || matches!(
                rem_norm.as_str(),
                "发" | "发个" | "发一个" | "发一句" | "说" | "给" | "往" | "跟" | "让" | "帮我" | "一下" | "那个"
            )
        {
            return true;
        }
    }
    false
}

/// Grounding check: >= 60% of non-punctuation characters in `candidate_msg` MUST appear in
/// the original WeType utterance `original_text` (case-insensitive).
/// Eliminates ALL LLM fabrication / few-shot parroting (e.g. "看下磁盘", "发送到主助理").
pub fn passes_message_grounding(original_text: &str, candidate_msg: &str) -> bool {
    let orig_norm = strip_punct_and_space(original_text);
    let cand_norm = strip_punct_and_space(candidate_msg);
    if cand_norm.is_empty() || orig_norm.is_empty() {
        return false;
    }
    // Count multiset character overlap so repeated fabricated chars can't cheat
    let mut orig_chars: Vec<char> = orig_norm.chars().collect();
    let cand_chars: Vec<char> = cand_norm.chars().collect();
    let mut matched = 0usize;
    for c in &cand_chars {
        if let Some(pos) = orig_chars.iter().position(|x| x == c) {
            matched += 1;
            orig_chars.swap_remove(pos);
        }
    }
    let ratio = matched as f64 / cand_chars.len() as f64;
    ratio >= 0.60
}

/// ZERO concrete business few-shot examples! Only abstract schema rules.
pub fn build_listening_system_prompt(bots: &[BotEntry]) -> String {
    let names: Vec<&str> = bots.iter().map(|b| b.name.as_str()).collect();
    format!(
        r#"你是语音指令抽取器（不是聊天助手）。只输出一行JSON，严禁回答用户问题，严禁替用户生成回复或总结，msg必须原样摘抄用户原话且绝不能编造新词！
机器人名单: {}
规则:
1. 若原话点名了上述机器人之一且有待发正文 -> action="send_to_bot", bot=该机器人全名, msg=仅去掉路由词和末尾发送口令后的原话正文。
2. 若原话未点名任何机器人但有完整待发正文 -> action="need_choose_bot", bot=null, msg=原样保留用户原话(禁止猜测机器人，禁止回答内容)。
3. 若原话不完整或没有具体正文 -> action="continue_listening", bot=null, msg=null, done=false。
4. 若原话表达取消/退出/算了/别发 -> action="cancel_exit", bot=null, msg=null, done=true。
5. 若有“不对/不是”改口，只取改口后的机器人和内容。
6. send 字段固定填 false。

抽象格式示例(严禁照抄占位符):
给<机器人甲>发个<正文X> => {{"action":"send_to_bot","bot":"<机器人甲>","msg":"<正文X>","done":true,"send":false}}
<完整句子Y> => {{"action":"need_choose_bot","bot":null,"msg":"<完整句子Y>","done":true,"send":false}}
给<机器人甲>不对给<机器人乙>说<正文X> => {{"action":"send_to_bot","bot":"<机器人乙>","msg":"<正文X>","done":true,"send":false}}"#,
        names.join("、")
    )
}

fn build_listening_gbnf(bots: &[BotEntry]) -> String {
    let mut bn = Vec::new();
    for b in bots {
        let esc = b.name.replace('\\', "\\\\").replace('"', "\\\"");
        bn.push(format!("\"\\\"{}\\\"\"", esc));
    }
    let bot_non_null = bn.join(" | ");
    let bot_nullable = format!("\"null\" | {}", bot_non_null);

    format!(
        r#"root ::= send-bot | choose-bot | cont-listen | cancel-or-clear
send-bot ::= "{{\"action\":\"send_to_bot\",\"bot\":" bot-non-null ",\"msg\":" non-empty-str ",\"done\":true,\"send\":false}}"
choose-bot ::= "{{\"action\":\"need_choose_bot\",\"bot\":null,\"msg\":" non-empty-str ",\"done\":true,\"send\":false}}"
cont-listen ::= "{{\"action\":\"continue_listening\",\"bot\":" bot-nullable ",\"msg\":null,\"done\":false,\"send\":false}}"
cancel-or-clear ::= "{{\"action\":" ("\"cancel_exit\"" | "\"clear_retry\"") ",\"bot\":null,\"msg\":null,\"done\":true,\"send\":false}}"
bot-non-null ::= {}
bot-nullable ::= {}
non-empty-str ::= "\"" ([^"\\\n\r] | "\\" ["\\/bfnrt])+ "\""
"#,
        bot_non_null, bot_nullable
    )
}

pub struct IntentRouter {
    cfg: AppConfig,
    llama: Arc<LlamaServerManager>,
}

impl IntentRouter {
    pub fn new(cfg: AppConfig, llama: Arc<LlamaServerManager>) -> Self {
        Self { cfg, llama }
    }

    pub fn route(&self, state: &str, text: &str, bots: &[BotEntry]) -> Result<RouteTrace, String> {
        let t0 = Instant::now();
        let mut notes: Vec<String> = Vec::new();

        // 1) ChoosingBot & PreviewConfirm: 100% DETERMINISTIC RUST (ZERO LLM!)
        if state == "choosing_bot" || state == "choosing_session" {
            let dec = parse_choosing_deterministic(text, bots);
            let trace = RouteTrace {
                decision: dec,
                latency_ms: t0.elapsed().as_millis() as u64,
                via: "deterministic_choosing".to_string(),
                raw_output: String::new(),
                guardrail_notes: notes,
            };
            self.log_trace(state, text, &trace);
            return Ok(trace);
        }
        if state == "preview_confirm" || state == "confirming" {
            let dec = parse_preview_deterministic(text);
            let trace = RouteTrace {
                decision: dec,
                latency_ms: t0.elapsed().as_millis() as u64,
                via: "deterministic_preview".to_string(),
                raw_output: String::new(),
                guardrail_notes: notes,
            };
            self.log_trace(state, text, &trace);
            return Ok(trace);
        }

        // 2) Listening fast paths: broad cancel / clear / bare-fragment rejection (ZERO LLM!)
        if is_cancel_intent(text) {
            let trace = RouteTrace {
                decision: RouterDecision {
                    action: "cancel_exit".to_string(),
                    bot_name: None,
                    option_index: None,
                    clean_message: None,
                    utterance_complete: true,
                    explicit_send_trigger: false,
                },
                latency_ms: t0.elapsed().as_millis() as u64,
                via: "fast_path_cancel".to_string(),
                raw_output: String::new(),
                guardrail_notes: notes,
            };
            self.log_trace(state, text, &trace);
            return Ok(trace);
        }

        if is_clear_retry_intent(text) {
            let trace = RouteTrace {
                decision: RouterDecision {
                    action: "clear_retry".to_string(),
                    bot_name: None,
                    option_index: None,
                    clean_message: None,
                    utterance_complete: true,
                    explicit_send_trigger: false,
                },
                latency_ms: t0.elapsed().as_millis() as u64,
                via: "fast_path_clear".to_string(),
                raw_output: String::new(),
                guardrail_notes: notes,
            };
            self.log_trace(state, text, &trace);
            return Ok(trace);
        }

        // Guardrail 0 (Pre-LLM): Reject empty, bare send words ("发"/"发送"/"发出去"), or bare bot name!
        if is_bare_or_empty_utterance(text, bots) {
            notes.push("pre_llm_bare_or_empty_rejected".to_string());
            let trace = RouteTrace {
                decision: RouterDecision {
                    action: "continue_listening".to_string(),
                    bot_name: find_mentioned_bot(text, bots).map(|b| b.name.clone()),
                    option_index: None,
                    clean_message: None,
                    utterance_complete: false,
                    explicit_send_trigger: false,
                },
                latency_ms: t0.elapsed().as_millis() as u64,
                via: "guard_bare_fragment".to_string(),
                raw_output: String::new(),
                guardrail_notes: notes,
            };
            self.log_trace(state, text, &trace);
            return Ok(trace);
        }

        // 3) Cloud AI backend (OpenAI Responses / Chat Completions compatible) if selected in settings.json
        if self.cfg.router_backend == "cloud_api" {
            let api_key = crate::dpapi::load_secret_from_file(&AppConfig::dpapi_key_path())
                .ok()
                .flatten()
                .unwrap_or_default();
            if api_key.is_empty() {
                return Err("未保存云端 API Key，请在设置界面填写并保存".to_string());
            }
            let (mut decision, raw) =
                crate::cloud_api::route_listening_cloud(&self.cfg, &api_key, text, bots)?;
            self.apply_post_llm_guardrails(text, bots, &mut decision, &mut notes);
            let trace = RouteTrace {
                decision,
                latency_ms: t0.elapsed().as_millis() as u64,
                via: format!("cloud_api:{}", self.cfg.cloud_wire_api),
                raw_output: raw,
                guardrail_notes: notes,
            };
            self.log_trace(state, text, &trace);
            return Ok(trace);
        }

        // 4) Local Qwen3-0.6B with ZERO few-shot examples + strict GBNF (send fixed to false)
        self.llama.ensure_running()?;
        self.llama.touch();

        let url = format!("{}/completion", self.llama.base_url());
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .timeout_read(Duration::from_secs(15))
            .build();

        let sys = build_listening_system_prompt(bots);
        let prompt = format!(
            "<|im_start|>system\n{}\n<|im_end|>\n<|im_start|>user\n{}\n<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n",
            sys,
            text.trim()
        );
        let payload = json!({
            "prompt": prompt,
            "n_predict": 96,
            "temperature": 0.0,
            "top_k": 1,
            "seed": 42,
            "cache_prompt": true,
            "stop": ["<|im_end|>", "\n"],
            "grammar": build_listening_gbnf(bots)
        });
        let resp = agent
            .post(&url)
            .send_json(payload)
            .map_err(|e| format!("llama-server request failed: {}", e))?;
        let val: serde_json::Value = resp
            .into_json()
            .map_err(|e| format!("llama-server json parse failed: {}", e))?;
        let raw = val
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        self.llama.touch();

        let mut decision = match serde_json::from_str::<ListeningWire>(&raw) {
            Ok(wire) => RouterDecision {
                action: wire.action,
                bot_name: wire.bot,
                option_index: None,
                clean_message: wire.msg.filter(|s| !s.trim().is_empty()),
                utterance_complete: wire.done,
                // Code-exclusive: NEVER trust LLM's `send` flag!
                explicit_send_trigger: false,
            },
            Err(_) => {
                // Graceful fallback if 0.6B ever truncates JSON (never crash or fabricate!)
                notes.push("guard_json_truncated_deterministic_fallback".to_string());
                let db = find_mentioned_bot(text, bots).map(|b| b.name.clone());
                let dc = deterministic_clean_message(text, db.as_deref());
                RouterDecision {
                    action: if db.is_some() {
                        "send_to_bot".to_string()
                    } else {
                        "need_choose_bot".to_string()
                    },
                    bot_name: db,
                    option_index: None,
                    clean_message: if dc.is_empty() { None } else { Some(dc) },
                    utterance_complete: true,
                    explicit_send_trigger: false,
                }
            }
        };

        self.apply_post_llm_guardrails(text, bots, &mut decision, &mut notes);

        let trace = RouteTrace {
            decision,
            latency_ms: t0.elapsed().as_millis() as u64,
            via: "local_qwen3_0.6b".to_string(),
            raw_output: raw,
            guardrail_notes: notes,
        };
        self.log_trace(state, text, &trace);
        Ok(trace)
    }

    fn apply_post_llm_guardrails(
        &self,
        text: &str,
        bots: &[BotEntry],
        decision: &mut RouterDecision,
        notes: &mut Vec<String>,
    ) {
        // Guardrail 1: Bot name grounding (prevent hallucinated bot + rescue real alias mention)
        let det_bot = find_mentioned_bot(text, bots).map(|b| b.name.clone());
        if decision.action == "send_to_bot" {
            if let Some(ref bname) = decision.bot_name {
                if !utterance_mentions_bot(text, bname) {
                    notes.push(format!("guard_unmentioned_bot_stripped:{}", bname));
                    decision.action = "need_choose_bot".to_string();
                    decision.bot_name = None;
                }
            }
        }
        // Always rescue if a real bot/alias was mentioned (including after stripping a hallucinated bot!)
        if decision.action == "need_choose_bot" {
            if let Some(ref db) = det_bot {
                notes.push(format!("guard_bot_alias_rescued:{}", db));
                decision.action = "send_to_bot".to_string();
                decision.bot_name = Some(db.clone());
            }
        }
        // If self-correction switched bot, prefer the LAST mentioned bot in utterance
        if decision.action == "send_to_bot"
            && (text.contains("不对") || text.contains("不是"))
            && det_bot.is_some()
            && decision.bot_name != det_bot
        {
            notes.push(format!("guard_self_correction_bot:{:?}", det_bot));
            decision.bot_name = det_bot.clone();
        }

        // Guardrail 2: Message >= 60% source-overlap grounding + strip routing preamble/send tails
        if matches!(decision.action.as_str(), "send_to_bot" | "need_choose_bot") {
            let det_clean = deterministic_clean_message(text, decision.bot_name.as_deref());
            let mut msg_ok = false;
            if let Some(ref m) = decision.clean_message {
                let (m_notail, _) = strip_trailing_send_word(m);
                let still_has_bot = decision
                    .bot_name
                    .as_deref()
                    .map(|bn| utterance_mentions_bot(&m_notail, bn))
                    .unwrap_or(false);
                if passes_message_grounding(text, &m_notail) && !still_has_bot && !m_notail.is_empty()
                {
                    decision.clean_message = Some(m_notail);
                    msg_ok = true;
                } else {
                    notes.push(format!(
                        "guard_msg_grounding_fallback:raw='{}'->det='{}'",
                        m, det_clean
                    ));
                }
            }
            if !msg_ok {
                if det_clean.is_empty() {
                    notes.push("guard_empty_after_strip->continue_listening".to_string());
                    decision.action = "continue_listening".to_string();
                    decision.clean_message = None;
                    decision.utterance_complete = false;
                } else {
                    decision.clean_message = Some(det_clean);
                }
            }
        }

        // Guardrail 3: Deterministic send tail detection (recorded for logging/stripping,
        // NEVER triggers blind-send without PreviewConfirm!)
        let (_, had_send_tail) = strip_trailing_send_word(text);
        if had_send_tail {
            notes.push("send_tail_stripped_preview_still_required".to_string());
        }
        decision.explicit_send_trigger = false;
    }

    fn log_trace(&self, state: &str, text: &str, trace: &RouteTrace) {
        logger::log_event(
            "qwen_raw_output",
            json!({
                "state": state,
                "input": text,
                "via": trace.via,
                "latency_ms": trace.latency_ms,
                "raw_output": trace.raw_output,
            }),
        );
        logger::log_event(
            "guard_decision",
            json!({
                "state": state,
                "decision": trace.decision,
                "notes": trace.guardrail_notes,
            }),
        );
    }
}
