use crate::logger;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x08000000;
pub const ORCA_LIST_TIMEOUT_SECS: u64 = 5;
pub const ORCA_SEND_TIMEOUT_SECS: u64 = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotEntry {
    pub index: usize,
    pub id: String,
    pub name: String,
    pub specialty: String,
    pub server_on: Option<String>,
    pub location_label: String,
    pub high_risk: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DispatchResult {
    pub ok: bool,
    pub dry_run: bool,
    pub command_preview: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeedsYouOption {
    pub index: usize,
    pub label: String,
    pub detail: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeedsYouDecision {
    pub question: String,
    #[serde(default)]
    pub multi: bool,
    pub options: Vec<NeedsYouOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeedsYouItem {
    pub environment: String,
    pub host_label: String,
    pub bot_name: String,
    pub high_risk: bool,
    pub number: u64,
    #[serde(default)]
    pub event_id: String,
    pub title: String,
    pub context: String,
    pub prompt: String,
    #[serde(default)]
    pub multi: bool,
    pub options: Vec<NeedsYouOption>,
    #[serde(default)]
    pub decisions: Vec<NeedsYouDecision>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NeedsYouFetchResult {
    pub items: Vec<NeedsYouItem>,
    pub failed_hosts: Vec<String>,
    /// Computer and bot of every list that was read completely.
    #[serde(default)]
    pub answered: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct OrcaCli {
    orca_exe: PathBuf,
    pub dry_run: bool,
    pub high_risk_bots: Vec<String>,
    pub sender_name: String,
}

impl OrcaCli {
    pub fn new(dry_run: bool, high_risk_bots: Vec<String>) -> Self {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let candidate = PathBuf::from(&local)
            .join("Programs")
            .join("orca")
            .join("resources")
            .join("bin")
            .join("orca.exe");
        let orca_exe = if candidate.exists() {
            candidate
        } else {
            PathBuf::from("orca.exe")
        };
        let sender_name = std::env::var("ORCAVOICE_SENDER")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("USERNAME")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| "User".to_string());
        Self {
            orca_exe,
            dry_run,
            high_risk_bots,
            sender_name,
        }
    }

    pub fn with_sender_name(mut self, sender_name: String) -> Self {
        let trimmed = sender_name.trim();
        if !trimmed.is_empty() {
            self.sender_name = trimmed.to_string();
        }
        self
    }

    pub fn is_high_risk(&self, bot_name: &str) -> bool {
        self.high_risk_bots.iter().any(|b| b == bot_name)
    }

    /// Spawn any executable with a strict hard timeout and kill on expiry (P0-4, CE-6).
    /// Reads stdout/stderr concurrently on helper threads so large output never pipe-deadlocks.
    pub fn run_command_with_timeout(
        exe: &PathBuf,
        args: &[String],
        timeout: Duration,
        strip_orca_env: bool,
    ) -> Result<String, String> {
        let t0 = Instant::now();
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);

        if strip_orca_env {
            for (k, _) in std::env::vars() {
                if k.to_uppercase().starts_with("ORCA_") {
                    cmd.env_remove(&k);
                }
            }
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动进程 {:?}: {}", exe, e))?;

        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        let out_handle = std::thread::spawn(move || -> Vec<u8> {
            let mut buf = Vec::new();
            if let Some(mut p) = stdout_pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        let err_handle = std::thread::spawn(move || -> Vec<u8> {
            let mut buf = Vec::new();
            if let Some(mut p) = stderr_pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });

        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if t0.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(format!("命令超时（>{}s）", timeout.as_secs()));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!("等待子进程失败: {}", e));
                }
            }
        };

        let elapsed_ms = t0.elapsed().as_millis() as u64;
        let sub_cmd = args.iter().take(3).cloned().collect::<Vec<_>>().join(" ");
        match status {
            Err(err_msg) => {
                logger::log_event(
                    "orca_cli_elapsed_ms",
                    json!({ "cmd": sub_cmd, "elapsed_ms": elapsed_ms, "ok": false, "timeout": true, "error": err_msg }),
                );
                Err(err_msg)
            }
            Ok(st) => {
                let stdout = String::from_utf8_lossy(&out_handle.join().unwrap_or_default()).to_string();
                let stderr = String::from_utf8_lossy(&err_handle.join().unwrap_or_default()).to_string();
                logger::log_event(
                    "orca_cli_elapsed_ms",
                    json!({ "cmd": sub_cmd, "elapsed_ms": elapsed_ms, "ok": st.success(), "timeout": false }),
                );
                if !st.success() {
                    return Err(if !stderr.trim().is_empty() {
                        stderr.trim().to_string()
                    } else {
                        stdout.trim().to_string()
                    });
                }
                Ok(stdout)
            }
        }
    }

    pub(crate) fn run_orca_timeout(&self, args: &[String], timeout_secs: u64) -> Result<String, String> {
        Self::run_command_with_timeout(
            &self.orca_exe,
            args,
            Duration::from_secs(timeout_secs),
            true,
        )
    }

    pub(crate) fn run_orca_timeout_dur(&self, args: &[String], timeout: Duration) -> Result<String, String> {
        Self::run_command_with_timeout(&self.orca_exe, args, timeout, true)
    }

    pub fn list_bots(&self) -> Result<Vec<BotEntry>, String> {
        let out = self.run_orca_timeout(
            &["bot".to_string(), "list".to_string(), "--json".to_string()],
            ORCA_LIST_TIMEOUT_SECS,
        )?;
        let val: serde_json::Value =
            serde_json::from_str(&out).map_err(|e| format!("解析机器人列表失败: {}", e))?;
        let mut bots = Vec::new();
        if let Some(arr) = val
            .get("result")
            .and_then(|r| r.get("bots"))
            .and_then(|b| b.as_array())
        {
            for (idx, item) in arr.iter().enumerate() {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let specialty = item
                    .get("specialty")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(28)
                    .collect::<String>();
                let server_on = item
                    .get("server")
                    .and_then(|s| s.get("on"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                let location_label = match &server_on {
                    Some(s) => s.clone(),
                    None => "本机".to_string(),
                };
                let high_risk = self.is_high_risk(&name);
                bots.push(BotEntry {
                    index: idx + 1,
                    id,
                    name,
                    specialty,
                    server_on,
                    location_label,
                    high_risk,
                });
            }
        }
        Ok(bots)
    }

    pub fn make_subject(body: &str, bot_name: &str) -> String {
        let cleaned = body.trim().replace('\n', " ");
        let short: String = cleaned.chars().take(24).collect();
        if short.is_empty() {
            format!("来自小冰小冰的指令 -> {}", bot_name)
        } else {
            short
        }
    }

    pub fn host_display_label(env: &str) -> String {
        match env {
            "local" | "" => "本机".to_string(),
            other => other.to_string(),
        }
    }

    /// Safe tail deduplication (P0-5):
    /// Only removes a trailing duplicate prompt + option bullets at the VERY END of `full_text`,
    /// requiring exact match (or heading/bold exact match) and confirming everything after it is
    /// blank lines or option bullets — NEVER truncates mid-body paragraphs!
    pub fn strip_duplicated_question_tail(
        full_text: &str,
        prompt: &str,
        options: &[NeedsYouOption],
    ) -> String {
        let mut lines: Vec<&str> = full_text.lines().collect();

        // Step 1: Pop trailing blank lines and trailing option bullets matching option labels
        while let Some(&last) = lines.last() {
            let t = last.trim();
            if t.is_empty() {
                lines.pop();
                continue;
            }
            let is_dup_opt = options.iter().any(|o| {
                !o.label.is_empty()
                    && (t.starts_with('-') || t.starts_with('*') || t.starts_with('•'))
                    && t.contains(&o.label)
            });
            if is_dup_opt {
                lines.pop();
            } else {
                break;
            }
        }

        // Step 2: Only if the NOW-LAST line matches `prompt` cleanly, pop that single trailing line!
        let norm_prompt = prompt.trim();
        if norm_prompt.chars().count() >= 4 {
            while let Some(&last) = lines.last() {
                let t = last.trim();
                if t.is_empty() {
                    lines.pop();
                    continue;
                }
                let stripped_md = t
                    .trim_start_matches('#')
                    .trim()
                    .trim_matches('*')
                    .trim();
                if stripped_md == norm_prompt {
                    lines.pop();
                    break;
                } else {
                    break;
                }
            }
        }

        lines.join("\n").trim().to_string()
    }

    fn parse_option_array(
        arr: &[serde_json::Value],
        rec_idx: Option<usize>,
    ) -> Vec<NeedsYouOption> {
        let mut options = Vec::new();
        for (i, r) in arr.iter().enumerate() {
            if let Some(s) = r.as_str() {
                let lbl = s.trim().to_string();
                if !lbl.is_empty() {
                    options.push(NeedsYouOption {
                        index: i + 1,
                        label: lbl,
                        detail: String::new(),
                        recommended: rec_idx == Some(i),
                    });
                }
            } else if r.is_object() {
                let label = r
                    .get("label")
                    .or_else(|| r.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let detail = r
                    .get("detail")
                    .or_else(|| r.get("description"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let rec = r
                    .get("recommended")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(rec_idx == Some(i));
                if !label.is_empty() {
                    options.push(NeedsYouOption {
                        index: i + 1,
                        label,
                        detail,
                        recommended: rec,
                    });
                }
            }
        }
        options
    }

    /// Extract structured `(event_id, context, prompt, multi, options, decisions)` from Orca JSON.
    /// Reads ALL `decisions[0..N]` and preserves `multi` flags (P0-5 / P1).
    fn extract_question_block(
        q: &serde_json::Value,
        default_event_id: &str,
    ) -> (
        String,
        String,
        String,
        bool,
        Vec<NeedsYouOption>,
        Vec<NeedsYouDecision>,
    ) {
        let event_id = q
            .get("eventId")
            .and_then(|v| v.as_str())
            .unwrap_or(default_event_id)
            .to_string();
        let mut context = String::new();
        let mut decisions_out: Vec<NeedsYouDecision> = Vec::new();

        // Format A: item.question = { eventId, text, decisions: [ { question, multi, replies: [...] } ] }
        if let Some(decisions) = q.get("decisions").and_then(|v| v.as_array()) {
            for dec in decisions {
                let d_q = dec
                    .get("question")
                    .or_else(|| dec.get("prompt"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let d_multi = dec.get("multi").and_then(|v| v.as_bool()).unwrap_or(false);
                let rec_idx = dec
                    .get("recommended")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize);
                let d_opts = dec
                    .get("replies")
                    .or_else(|| dec.get("options"))
                    .and_then(|v| v.as_array())
                    .map(|a| Self::parse_option_array(a, rec_idx))
                    .unwrap_or_default();
                if !d_q.is_empty() || !d_opts.is_empty() {
                    decisions_out.push(NeedsYouDecision {
                        question: d_q,
                        multi: d_multi,
                        options: d_opts,
                    });
                }
            }
            let primary_prompt = decisions_out
                .first()
                .map(|d| d.question.clone())
                .unwrap_or_default();
            let primary_multi = decisions_out.first().map(|d| d.multi).unwrap_or(false);
            let primary_opts = decisions_out
                .first()
                .map(|d| d.options.clone())
                .unwrap_or_default();

            if let Some(raw_text) = q.get("text").and_then(|v| v.as_str()) {
                context =
                    Self::strip_duplicated_question_tail(raw_text, &primary_prompt, &primary_opts);
            }
            if context.is_empty() {
                if let Some(c) = q
                    .get("context")
                    .or_else(|| q.get("comment"))
                    .and_then(|v| v.as_str())
                {
                    context = c.trim().to_string();
                }
            }
            return (
                event_id,
                context,
                primary_prompt,
                primary_multi,
                primary_opts,
                decisions_out,
            );
        }

        // Format B: event.data.ask / event.data.question with `questions` array or single object
        if let Some(c) = q
            .get("context")
            .or_else(|| q.get("comment"))
            .and_then(|v| v.as_str())
        {
            context = c.trim().to_string();
        }
        if let Some(q_arr) = q.get("questions").and_then(|v| v.as_array()) {
            for inner in q_arr {
                let d_q = inner
                    .get("prompt")
                    .or_else(|| inner.get("question"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let d_multi = inner
                    .get("multi")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let rec_idx = inner
                    .get("recommended")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize);
                let d_opts = inner
                    .get("options")
                    .or_else(|| inner.get("replies"))
                    .and_then(|v| v.as_array())
                    .map(|a| Self::parse_option_array(a, rec_idx))
                    .unwrap_or_default();
                if !d_q.is_empty() || !d_opts.is_empty() {
                    decisions_out.push(NeedsYouDecision {
                        question: d_q,
                        multi: d_multi,
                        options: d_opts,
                    });
                }
            }
        } else {
            let d_q = q
                .get("prompt")
                .or_else(|| q.get("question"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let d_multi = q.get("multi").and_then(|v| v.as_bool()).unwrap_or(false);
            let rec_idx = q
                .get("recommended")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let d_opts = q
                .get("options")
                .or_else(|| q.get("replies"))
                .and_then(|v| v.as_array())
                .map(|a| Self::parse_option_array(a, rec_idx))
                .unwrap_or_default();
            if !d_q.is_empty() || !d_opts.is_empty() {
                decisions_out.push(NeedsYouDecision {
                    question: d_q,
                    multi: d_multi,
                    options: d_opts,
                });
            }
        }

        let primary_prompt = decisions_out
            .first()
            .map(|d| d.question.clone())
            .unwrap_or_default();
        let primary_multi = decisions_out.first().map(|d| d.multi).unwrap_or(false);
        let primary_opts = decisions_out
            .first()
            .map(|d| d.options.clone())
            .unwrap_or_default();
        if context.is_empty() {
            if let Some(raw_text) = q.get("text").and_then(|v| v.as_str()) {
                context =
                    Self::strip_duplicated_question_tail(raw_text, &primary_prompt, &primary_opts);
            }
        }
        (
            event_id,
            context,
            primary_prompt,
            primary_multi,
            primary_opts,
            decisions_out,
        )
    }

    pub fn parse_needs_you_from_list_item(
        env: &str,
        fallback_bot: &str,
        item_obj: &serde_json::Value,
        high_risk_bots: &[String],
    ) -> Option<NeedsYouItem> {
        let q = item_obj.get("question").filter(|v| v.is_object())?;
        let number = item_obj.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
        if number == 0 {
            return None;
        }
        let title = item_obj
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let bot_name = item_obj
            .get("owner")
            .and_then(|o| o.get("name"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback_bot)
            .to_string();

        let (event_id, mut context, mut prompt, multi, options, decisions) =
            Self::extract_question_block(q, "");
        if context.is_empty() {
            context = item_obj
                .get("doneMeans")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
        }
        if prompt.is_empty() {
            prompt = format!("请确认「{}」的下一步处理方式", title);
        }
        let high_risk = high_risk_bots.iter().any(|b| b == &bot_name);
        Some(NeedsYouItem {
            environment: env.to_string(),
            host_label: Self::host_display_label(env),
            bot_name,
            high_risk,
            number,
            event_id,
            title,
            context,
            prompt,
            multi,
            options,
            decisions,
        })
    }

    pub fn parse_needs_you_item_detail(
        env: &str,
        fallback_bot: &str,
        fallback_number: u64,
        fallback_title: &str,
        show_json: &str,
        high_risk_bots: &[String],
    ) -> Result<NeedsYouItem, String> {
        let val: serde_json::Value =
            serde_json::from_str(show_json).map_err(|e| format!("解析 item show 失败: {}", e))?;
        let res = val.get("result").unwrap_or(&val);
        let item_obj = res.get("item").unwrap_or(res);

        if let Some(direct) =
            Self::parse_needs_you_from_list_item(env, fallback_bot, item_obj, high_risk_bots)
        {
            return Ok(direct);
        }

        let number = item_obj
            .get("number")
            .and_then(|v| v.as_u64())
            .unwrap_or(fallback_number);
        let title = item_obj
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback_title)
            .to_string();
        let bot_name = item_obj
            .get("owner")
            .and_then(|o| o.get("name"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(fallback_bot)
            .to_string();

        let mut q_obj: Option<(&serde_json::Value, String)> = None;
        let mut latest_comment_text = String::new();

        if let Some(events) = res.get("events").and_then(|e| e.as_array()) {
            for ev in events.iter().rev() {
                let ev_id = ev
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if q_obj.is_none() {
                    if let Some(da) = ev
                        .get("data")
                        .and_then(|d| d.get("ask").or_else(|| d.get("question")))
                        .filter(|v| v.is_object())
                    {
                        q_obj = Some((da, ev_id));
                    }
                }
                if latest_comment_text.is_empty() {
                    if let Some(txt) = ev
                        .get("data")
                        .and_then(|d| d.get("text"))
                        .and_then(|t| t.as_str())
                    {
                        if !txt.trim().is_empty() {
                            latest_comment_text = txt.trim().to_string();
                        }
                    }
                }
            }
        }

        let (event_id, mut context, mut prompt, multi, options, decisions) = match q_obj {
            Some((q, eid)) => Self::extract_question_block(q, &eid),
            None => (
                String::new(),
                String::new(),
                String::new(),
                false,
                Vec::new(),
                Vec::new(),
            ),
        };

        if context.is_empty() {
            context = latest_comment_text;
        }
        if context.is_empty() {
            context = item_obj
                .get("doneMeans")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
        }
        if prompt.is_empty() {
            prompt = format!("请确认「{}」的下一步处理方式", title);
        }

        let high_risk = high_risk_bots.iter().any(|b| b == &bot_name);
        Ok(NeedsYouItem {
            environment: env.to_string(),
            host_label: Self::host_display_label(env),
            bot_name,
            high_risk,
            number,
            event_id,
            title,
            context,
            prompt,
            multi,
            options,
            decisions,
        })
    }

    fn fetch_latest_item_show_paginated(
        &self,
        env: &str,
        bot_name: &str,
        num: u64,
        title: &str,
    ) -> Option<NeedsYouItem> {
        let mut cursor: Option<String> = None;
        let mut latest_show_json: Option<String> = None;
        for _page in 0..5 {
            let mut show_args = vec![
                "bot".to_string(),
                "item".to_string(),
                "show".to_string(),
                num.to_string(),
                "--environment".to_string(),
                env.to_string(),
            ];
            if let Some(ref c) = cursor {
                show_args.push("--after".to_string());
                show_args.push(c.clone());
            }
            show_args.push("--json".to_string());
            let out = match self.run_orca_timeout(&show_args, ORCA_LIST_TIMEOUT_SECS) {
                Ok(o) => o,
                Err(_) => break,
            };
            let next_cur = serde_json::from_str::<serde_json::Value>(&out)
                .ok()
                .and_then(|v| {
                    v.get("result")
                        .and_then(|r| r.get("nextCursor"))
                        .and_then(|c| c.as_str())
                        .map(|s| s.to_string())
                });
            latest_show_json = Some(out);
            match next_cur {
                Some(nc) if !nc.is_empty() && Some(&nc) != cursor.as_ref() => cursor = Some(nc),
                _ => break,
            }
        }
        let last = latest_show_json?;
        Self::parse_needs_you_item_detail(env, bot_name, num, title, &last, &self.high_risk_bots)
            .ok()
    }

    /// Concurrently fetch ALL `needs_you` items across all known bots with 5s hard timeout per host.
    /// Single offline remote host NEVER stalls local items; failed host labels are returned honestly!
    pub fn fetch_all_needs_you(&self, bots: &[BotEntry]) -> Result<NeedsYouFetchResult, String> {
        let mut targets: Vec<(String, String)> = Vec::new();
        for b in bots {
            let env = b.server_on.clone().unwrap_or_else(|| "local".to_string());
            if !targets.iter().any(|(e, n)| e == &env && n == &b.name) {
                targets.push((env, b.name.clone()));
            }
        }
        if targets.is_empty() {
            if let Ok(live_bots) = self.list_bots() {
                for b in live_bots {
                    let env = b.server_on.unwrap_or_else(|| "local".to_string());
                    if !targets.iter().any(|(e, n)| e == &env && n == &b.name) {
                        targets.push((env, b.name));
                    }
                }
            }
        }

        let mut handles = Vec::new();
        for (env, bot_name) in targets {
            let cli = self.clone();
            handles.push(std::thread::spawn(
                move || -> (Vec<NeedsYouItem>, Option<String>, Option<(String, String)>) {
                    let (mut found, mut complete) = (Vec::new(), true);
                    let list_args = vec![
                        "bot".to_string(),
                        "item".to_string(),
                        "list".to_string(),
                        "--environment".to_string(),
                        env.clone(),
                        "--bot".to_string(),
                        bot_name.clone(),
                        "--status".to_string(),
                        "needs_you".to_string(),
                        "--json".to_string(),
                    ];
                    let list_out = match cli.run_orca_timeout(&list_args, ORCA_LIST_TIMEOUT_SECS) {
                        Ok(o) => o,
                        Err(_) => return (found, Some(Self::host_display_label(&env)), None),
                    };
                    let val: serde_json::Value = match serde_json::from_str(&list_out) {
                        Ok(v) => v,
                        Err(_) => return (found, Some(Self::host_display_label(&env)), None),
                    };
                    if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                        return (found, Some(Self::host_display_label(&env)), None);
                    }
                    let list = val.get("result").and_then(|r| r.get("items")).and_then(|a| a.as_array());
                    complete &= list.is_some();
                    if let Some(items) = val
                        .get("result")
                        .and_then(|r| r.get("items"))
                        .and_then(|a| a.as_array())
                    {
                        for it in items {
                            if let Some(parsed) = Self::parse_needs_you_from_list_item(
                                &env,
                                &bot_name,
                                it,
                                &cli.high_risk_bots,
                            ) {
                                found.push(parsed);
                                continue;
                            }
                            let num = it.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
                            if num == 0 {
                                continue;
                            }
                            let title = it
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            if let Some(parsed) =
                                cli.fetch_latest_item_show_paginated(&env, &bot_name, num, &title)
                            {
                                found.push(parsed);
                            } else {
                                complete = false;
                            }
                        }
                    }
                    (found, None, complete.then_some((env, bot_name)))
                },
            ));
        }

        let mut all = Vec::new();
        let (mut failed_hosts, mut answered) = (Vec::new(), Vec::new());
        for h in handles {
            if let Ok((mut part, failed, complete)) = h.join() {
                all.append(&mut part);
                answered.extend(complete);
                if let Some(host) = failed {
                    if !failed_hosts.contains(&host) {
                        failed_hosts.push(host);
                    }
                }
            }
        }
        Ok(NeedsYouFetchResult {
            items: all,
            failed_hosts,
            answered,
        })
    }

    pub fn verify_cli_ok_json(stdout: &str) -> Result<(), String> {
        let val: serde_json::Value = serde_json::from_str(stdout.trim())
            .map_err(|e| format!("CLI 返回非合法 JSON: {}", e))?;
        if val.get("ok").and_then(|v| v.as_bool()) == Some(true) {
            Ok(())
        } else {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("CLI 返回 ok=false");
            Err(err.to_string())
        }
    }

    pub fn build_needs_you_reply_args(
        &self,
        item: &NeedsYouItem,
        body_file: &str,
    ) -> Vec<String> {
        let short_title: String = item.title.trim().chars().take(28).collect();
        vec![
            "orchestration".to_string(),
            "send".to_string(),
            "--environment".to_string(),
            item.environment.clone(),
            "--from".to_string(),
            self.sender_name.clone(),
            "--to".to_string(),
            format!("bot:{}", item.bot_name),
            "--item".to_string(),
            item.number.to_string(),
            "--type".to_string(),
            "handoff".to_string(),
            "--subject".to_string(),
            format!("批复待处理任务：{}", short_title),
            "--body-file".to_string(),
            body_file.to_string(),
            "--json".to_string(),
        ]
    }

    pub fn format_needs_you_reply_body(item: &NeedsYouItem, reply_text: &str) -> String {
        format!(
            "【主人已批复事项 #{n}，请先更新状态】\n\
             1. 运行 orca bot item show {n} ，核对主人答复的就是下面这个问题。\n\
             2. 立即运行 orca bot item set {n} --status in-progress ，解除「需要你」占位。\n\
             3. 再按主人的回复继续推进，并把进展写到该事项的评论里。\n\
             如果该事项已关闭，或问题已经变了，不要改状态，先向主人说明。\n\n\
             【小冰小冰语音批复】\n待处理事项：#{n} {}\n提问：{}\n主人回复：{}",
            item.title.trim(),
            item.prompt.trim(),
            reply_text.trim(),
            n = item.number,
        )
    }

    pub fn send_needs_you_reply(
        &self,
        item: &NeedsYouItem,
        reply_text: &str,
    ) -> DispatchResult {
        let tmp_dir = crate::config::AppConfig::app_data_dir().join("tmp");
        let _ = fs::create_dir_all(&tmp_dir);
        let ts = chrono::Local::now().format("%Y%m%d%H%M%S%3f").to_string();
        let body_path = tmp_dir.join(format!("needs_you_reply_{}_{}.txt", item.number, ts));
        let body_path_str = body_path.to_string_lossy().to_string();
        let body = Self::format_needs_you_reply_body(item, reply_text);
        let args = self.build_needs_you_reply_args(item, &body_path_str);
        let preview = format!("orca {}", args.join(" "));

        if self.dry_run {
            return DispatchResult {
                ok: true,
                dry_run: true,
                command_preview: preview,
                message: format!("已模拟转交 {}", item.bot_name),
            };
        }

        if let Err(e) = fs::write(&body_path, body.as_bytes()) {
            return DispatchResult {
                ok: false,
                dry_run: false,
                command_preview: preview,
                message: format!("写入批复正文失败: {}", e),
            };
        }

        let res = self.run_orca_timeout(&args, ORCA_SEND_TIMEOUT_SECS);
        let _ = fs::remove_file(&body_path);
        match res.and_then(|out| Self::verify_cli_ok_json(&out)) {
            Ok(()) => DispatchResult {
                ok: true,
                dry_run: false,
                command_preview: preview,
                message: format!("已转交 {}，等待对方签收", item.bot_name),
            },
            Err(e) => DispatchResult {
                ok: false,
                dry_run: false,
                command_preview: preview,
                message: format!("批复发送失败: {}", e),
            },
        }
    }

    pub fn build_send_args(
        &self,
        bot: &BotEntry,
        chat_id: Option<&str>,
        body: &str,
        body_file: &str,
    ) -> Vec<String> {
        let env_val = bot.server_on.as_deref().unwrap_or("local").to_string();
        let subject = Self::make_subject(body, &bot.name);
        let mut args = vec![
            "orchestration".to_string(),
            "send".to_string(),
            "--environment".to_string(),
            env_val,
            "--from".to_string(),
            self.sender_name.clone(),
            "--to".to_string(),
            format!("bot:{}", bot.name),
            "--type".to_string(),
            "handoff".to_string(),
        ];
        if let Some(cid) = chat_id {
            if !cid.is_empty() {
                args.push("--chat".to_string());
                args.push(cid.to_string());
            }
        }
        args.push("--subject".to_string());
        args.push(subject);
        args.push("--body-file".to_string());
        args.push(body_file.to_string());
        args.push("--json".to_string());
        args
    }

    pub fn send_to_bot(
        &self,
        bot: &BotEntry,
        chat_id: Option<&str>,
        body: &str,
    ) -> DispatchResult {
        let tmp_dir = crate::config::AppConfig::app_data_dir().join("tmp");
        let _ = fs::create_dir_all(&tmp_dir);
        let ts = chrono::Local::now().format("%Y%m%d%H%M%S%3f").to_string();
        let body_path = tmp_dir.join(format!("msg_{}.txt", ts));
        let body_path_str = body_path.to_string_lossy().to_string();

        let args = self.build_send_args(bot, chat_id, body, &body_path_str);
        let preview = format!("orca {}", args.join(" "));

        if self.dry_run {
            return DispatchResult {
                ok: true,
                dry_run: true,
                command_preview: preview,
                message: format!("已模拟发送给 {}", bot.name),
            };
        }

        if let Err(e) = fs::write(&body_path, body.as_bytes()) {
            return DispatchResult {
                ok: false,
                dry_run: false,
                command_preview: preview,
                message: format!("写入临时正文失败: {}", e),
            };
        }

        let res = self.run_orca_timeout(&args, ORCA_SEND_TIMEOUT_SECS);
        let _ = fs::remove_file(&body_path);
        match res.and_then(|out| Self::verify_cli_ok_json(&out)) {
            Ok(()) => DispatchResult {
                ok: true,
                dry_run: false,
                command_preview: preview,
                message: format!("已发送给 {}", bot.name),
            },
            Err(e) => DispatchResult {
                ok: false,
                dry_run: false,
                command_preview: preview,
                message: format!("发送失败: {}", e),
            },
        }
    }
}
