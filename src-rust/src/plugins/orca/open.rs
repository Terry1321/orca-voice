use crate::logger;
use crate::plugins::orca::cli::{BotEntry, OrcaCli};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Shared total hard timeout budget for `open_bot_window` (V61_OPEN_BOT_CONTRACT.md §三 I-6).
pub const ORCA_OPEN_TIMEOUT_SECS: u64 = 6;
const ENV_CACHE_TTL_SECS: u64 = 60;

type EnvMapCache = Mutex<Option<(Instant, HashMap<String, String>)>>;
static ENV_MAP_CACHE: OnceLock<EnvMapCache> = OnceLock::new();

/// Three-state open result: `"focused_existing"` | `"opened"` | `"failed"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenBotResult {
    pub ok: bool,
    pub status: String,
    pub bot_name: String,
    pub window_key: Option<String>,
    pub host_selector: String,
    pub elapsed_ms: u64,
    pub message: String,
}

/// Strictly parse `orca open --new-window --bot <name> --host <host> --json` output.
/// Requires BOTH top-level `ok == true` AND `result.ok == true`!
pub fn parse_open_bot_json(stdout: &str) -> Result<Option<String>, String> {
    let val: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("orca open 返回非合法 JSON: {}", e))?;
    if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let msg = val
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(|v| v.as_str())
            .unwrap_or("orca open 返回 ok=false");
        return Err(msg.to_string());
    }
    let res = val
        .get("result")
        .ok_or_else(|| "orca open 缺少 result 字段".to_string())?;
    if res.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return Err("orca open result.ok != true".to_string());
    }
    let key = res
        .get("windowKey")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string());
    Ok(key)
}

/// Strictly parse `orca window focus <windowKey> --json` output.
pub fn parse_window_focus_json(stdout: &str) -> Result<(), String> {
    let val: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("orca window focus 返回非合法 JSON: {}", e))?;
    if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let msg = val
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(|v| v.as_str())
            .unwrap_or("orca window focus 返回 ok=false");
        return Err(msg.to_string());
    }
    let focused = val
        .get("result")
        .and_then(|r| r.get("focused"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !focused {
        return Err("orca window focus 未聚焦目标窗口".to_string());
    }
    Ok(())
}

/// Parse `orca environment list --json` into `env_name -> "runtime:<env_id>"`.
pub fn parse_environment_map_json(stdout: &str) -> Result<HashMap<String, String>, String> {
    let val: serde_json::Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("解析环境列表 JSON 失败: {}", e))?;
    if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return Err("orca environment list 返回 ok=false".to_string());
    }
    let mut map = HashMap::new();
    if let Some(arr) = val
        .get("result")
        .and_then(|r| r.get("environments"))
        .and_then(|e| e.as_array())
    {
        for env in arr {
            let id = env.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
            let name = env.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            if !id.is_empty() && !name.is_empty() {
                map.insert(name.to_string(), format!("runtime:{}", id));
            }
        }
    }
    Ok(map)
}

/// Parse `orca window list --json` and return an existing live bot window's `windowKey` if present.
/// Skips any entry missing `windowKey` via `continue` instead of aborting the loop (P2-1).
pub fn find_live_bot_window_in_json(
    stdout: &str,
    bot: &BotEntry,
    host_selector: &str,
) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
    if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let wins = val
        .get("result")
        .and_then(|r| r.get("windows"))
        .and_then(|w| w.as_array())?;

    for w in wins {
        let live = w.get("live").and_then(|v| v.as_bool()).unwrap_or(false);
        let kind = w.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        if !live || kind != "bot" {
            continue;
        }
        let Some(key) = w
            .get("windowKey")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        if let Some(claims) = w.get("claims").and_then(|c| c.as_array()) {
            for cl in claims {
                let cid = cl.get("botId").and_then(|v| v.as_str()).unwrap_or("");
                let chost = cl.get("hostId").and_then(|v| v.as_str()).unwrap_or("");
                if !bot.id.is_empty() && cid == bot.id {
                    return Some(key.to_string());
                }
                if chost == host_selector {
                    let title = w.get("title").and_then(|v| v.as_str()).unwrap_or("");
                    if title == bot.name || title.starts_with(&format!("{} (", bot.name)) {
                        return Some(key.to_string());
                    }
                }
            }
        }
    }
    None
}

impl OrcaCli {
    fn fetch_environment_map_with_budget(
        &self,
        deadline: Instant,
    ) -> Result<HashMap<String, String>, String> {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem < Duration::from_millis(150) {
            return Err(format!("总超时预算耗尽（>{}s）", ORCA_OPEN_TIMEOUT_SECS));
        }
        let step_timeout = rem.min(Duration::from_secs(3));
        let out = self.run_orca_timeout_dur(
            &[
                "environment".to_string(),
                "list".to_string(),
                "--json".to_string(),
            ],
            step_timeout,
        )?;
        let map = parse_environment_map_json(&out)?;
        let cache = ENV_MAP_CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((Instant::now(), map.clone()));
        }
        Ok(map)
    }

    pub fn resolve_open_host_selector(
        &self,
        bot: &BotEntry,
        deadline: Instant,
    ) -> Result<String, String> {
        match bot.server_on.as_deref() {
            None | Some("") | Some("local") => Ok("local".to_string()),
            Some(env_name) => {
                // 60s short-TTL cache hit (0ms!); automatically refreshes on miss!
                let cache = ENV_MAP_CACHE.get_or_init(|| Mutex::new(None));
                if let Ok(guard) = cache.lock() {
                    if let Some((cached_at, ref map)) = *guard {
                        if cached_at.elapsed() < Duration::from_secs(ENV_CACHE_TTL_SECS) {
                            if let Some(hit) = map.get(env_name) {
                                return Ok(hit.clone());
                            }
                        }
                    }
                }
                let map = self.fetch_environment_map_with_budget(deadline)?;
                map.get(env_name).cloned().ok_or_else(|| {
                    format!("未找到配对主机「{}」的运行环境（请确认 Orca 已连接）", env_name)
                })
            }
        }
    }

    pub fn find_existing_bot_window(
        &self,
        bot: &BotEntry,
        host_selector: &str,
        deadline: Instant,
    ) -> Option<String> {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem < Duration::from_millis(250) {
            return None;
        }
        let step_timeout = rem.min(Duration::from_secs(2));
        let out = self
            .run_orca_timeout_dur(
                &["window".to_string(), "list".to_string(), "--json".to_string()],
                step_timeout,
            )
            .ok()?;
        find_live_bot_window_in_json(&out, bot, host_selector)
    }

    /// Open (or focus existing) Orca bot Home Chat window via official CLI within a shared 6s total budget.
    pub fn open_bot_window(&self, bot: &BotEntry) -> OpenBotResult {
        let t0 = Instant::now();
        let deadline = t0 + Duration::from_secs(ORCA_OPEN_TIMEOUT_SECS);
        let host_selector = match self.resolve_open_host_selector(bot, deadline) {
            Ok(h) => h,
            Err(e) => {
                let res = OpenBotResult {
                    ok: false,
                    status: "failed".to_string(),
                    bot_name: bot.name.clone(),
                    window_key: None,
                    host_selector: String::new(),
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                    message: format!("打开 {} 失败：{}", bot.name, e),
                };
                self.log_open_bot(&res);
                return res;
            }
        };

        // Fast path: reuse an already-open live bot window (~97ms, zero duplicate/flicker!)
        if let Some(existing_key) = self.find_existing_bot_window(bot, &host_selector, deadline) {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem >= Duration::from_millis(150) {
                let focus_args = vec![
                    "window".to_string(),
                    "focus".to_string(),
                    existing_key.clone(),
                    "--json".to_string(),
                ];
                if let Ok(out) = self.run_orca_timeout_dur(&focus_args, rem) {
                    if parse_window_focus_json(&out).is_ok() {
                        let res = OpenBotResult {
                            ok: true,
                            status: "focused_existing".to_string(),
                            bot_name: bot.name.clone(),
                            window_key: Some(existing_key),
                            host_selector,
                            elapsed_ms: t0.elapsed().as_millis() as u64,
                            message: format!("已切到 {} 主聊天窗", bot.name),
                        };
                        self.log_open_bot(&res);
                        return res;
                    }
                }
            }
        }

        // Standard path: official `orca open --new-window --bot <name> --host <local|runtime:id> --json`
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem < Duration::from_millis(150) {
            let res = OpenBotResult {
                ok: false,
                status: "failed".to_string(),
                bot_name: bot.name.clone(),
                window_key: None,
                host_selector,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                message: format!("打开 {} 失败：命令超时（>{}s）", bot.name, ORCA_OPEN_TIMEOUT_SECS),
            };
            self.log_open_bot(&res);
            return res;
        }

        let open_args = vec![
            "open".to_string(),
            "--new-window".to_string(),
            "--bot".to_string(),
            bot.name.clone(),
            "--host".to_string(),
            host_selector.clone(),
            "--json".to_string(),
        ];

        let res = match self
            .run_orca_timeout_dur(&open_args, rem)
            .and_then(|out| parse_open_bot_json(&out))
        {
            Ok(wkey) => OpenBotResult {
                ok: true,
                status: "opened".to_string(),
                bot_name: bot.name.clone(),
                window_key: wkey,
                host_selector,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                message: format!("已打开 {} 主聊天窗", bot.name),
            },
            Err(e) => OpenBotResult {
                ok: false,
                status: "failed".to_string(),
                bot_name: bot.name.clone(),
                window_key: None,
                host_selector,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                message: format!("打开 {} 失败：{}", bot.name, e),
            },
        };
        self.log_open_bot(&res);
        res
    }

    fn log_open_bot(&self, res: &OpenBotResult) {
        logger::log_event(
            "open_bot_window",
            json!({
                "bot": res.bot_name,
                "host": res.host_selector,
                "status": res.status,
                "ok": res.ok,
                "window_key": res.window_key,
                "elapsed_ms": res.elapsed_ms,
                "message": res.message,
            }),
        );
    }
}
