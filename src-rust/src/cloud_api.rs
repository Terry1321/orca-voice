use crate::config::AppConfig;
use crate::llama::RouterDecision;
use crate::plugins::orca::cli::BotEntry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ffi::c_void;
use std::ptr;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

// Native Windows WinHTTP FFI (supports HTTP & TLS 1.2/1.3 HTTPS + Keep-Alive with 0 external crates)
const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x00800000;
const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x20000000;
const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x80000000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x20000000;
const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
const WINHTTP_OPTION_REDIRECT_POLICY_NEVER: u32 = 0;
const TOO_LATE: &str = "云端请求超过总时限";

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        psz_agent: *const u16,
        dw_access_type: u32,
        psz_proxy: *const u16,
        psz_proxy_bypass: *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpSetTimeouts(
        h_internet: *mut c_void,
        resolve_timeout: i32,
        connect_timeout: i32,
        send_timeout: i32,
        receive_timeout: i32,
    ) -> i32;
    fn WinHttpSetOption(h_internet: *mut c_void, option: u32, buffer: *const c_void, length: u32) -> i32;
    fn WinHttpConnect(
        h_session: *mut c_void,
        pswz_server_name: *const u16,
        n_server_port: u16,
        dw_reserved: u32,
    ) -> *mut c_void;
    fn WinHttpOpenRequest(
        h_connect: *mut c_void,
        pwsz_verb: *const u16,
        pwsz_object_name: *const u16,
        pwsz_version: *const u16,
        pwsz_referrer: *const u16,
        ppwsz_accept_types: *const *const u16,
        dw_flags: u32,
    ) -> *mut c_void;
    fn WinHttpAddRequestHeaders(
        h_request: *mut c_void,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        dw_modifiers: u32,
    ) -> i32;
    fn WinHttpSendRequest(
        h_request: *mut c_void,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        lp_optional: *const c_void,
        dw_optional_length: u32,
        dw_total_length: u32,
        dw_context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(h_request: *mut c_void, lp_reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        h_request: *mut c_void,
        dw_info_level: u32,
        pwsz_name: *const u16,
        lp_buffer: *mut c_void,
        lpdw_buffer_length: *mut u32,
        lpdw_index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(h_request: *mut c_void, lpdw_bytes_avail: *mut u32) -> i32;
    fn WinHttpReadData(
        h_request: *mut c_void,
        lp_buffer: *mut c_void,
        dw_bytes_to_read: u32,
        lpdw_bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(h_internet: *mut c_void) -> i32;
}

struct WinHttpHandle(*mut c_void);
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// A request that ends when its time is up, however slowly the server goes on answering. WinHTTP itself
/// only limits each single wait; closing the handle ends the call that is waiting on it.
struct TimedRequest {
    /// `None` once it is closed.
    handle: Arc<Mutex<Option<usize>>>,
    /// Dropped with the request, which ends the watching thread.
    _done: mpsc::Sender<()>,
}

fn close_request(handle: &Mutex<Option<usize>>) {
    let open = handle.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(h) = open {
        unsafe {
            WinHttpCloseHandle(h as *mut c_void);
        }
    }
}

impl TimedRequest {
    fn new(request: *mut c_void, left: Duration) -> Self {
        let handle = Arc::new(Mutex::new(Some(request as usize)));
        let (done, finished) = mpsc::channel::<()>();
        let watched = Arc::clone(&handle);
        std::thread::spawn(move || {
            if finished.recv_timeout(left) == Err(mpsc::RecvTimeoutError::Timeout) {
                close_request(&watched);
            }
        });
        Self { handle, _done: done }
    }

    fn is_closed(&self) -> bool {
        self.handle.lock().map_or(true, |h| h.is_none())
    }

    fn problem(&self, otherwise: &str) -> String {
        if self.is_closed() { TOO_LATE } else { otherwise }.to_string()
    }
}

impl Drop for TimedRequest {
    fn drop(&mut self) {
        close_request(&self.handle);
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
    let trimmed = raw.trim();
    let (https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("API URL 必须以 http:// 或 https:// 开头".to_string());
    };
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    if host_port.is_empty() {
        return Err("API URL 缺少主机名".to_string());
    }
    let (host, port) = if let Some(colon) = host_port.rfind(':') {
        let h = &host_port[..colon];
        let p: u16 = host_port[colon + 1..]
            .parse()
            .map_err(|_| "API URL 端口号无效".to_string())?;
        (h.to_string(), p)
    } else {
        (host_port.to_string(), if https { 443 } else { 80 })
    };
    Ok(ParsedUrl {
        https,
        host,
        port,
        path,
    })
}

pub fn join_endpoint(base_url: &str, suffix: &str) -> String {
    let b = base_url.trim().trim_end_matches('/');
    let s = suffix.trim_start_matches('/');
    format!("{}/{}", b, s)
}

pub struct HttpBody<'a> {
    pub content_type: &'a str,
    pub bytes: &'a [u8],
}

pub fn winhttp_request(
    method: &str,
    url: &str,
    api_key: Option<&str>,
    json_body: Option<&[u8]>,
    timeout_ms: i32,
) -> Result<(u16, String), String> {
    let body = json_body.map(|bytes| HttpBody { content_type: "application/json", bytes });
    winhttp_send(method, url, api_key, body, timeout_ms)
}

/// Execute HTTP/HTTPS request via WinHTTP (never logs Authorization header!). `timeout_ms` is the limit for
/// the whole request. Redirects are not followed: they would carry the key to another host.
pub fn winhttp_send(
    method: &str,
    url: &str,
    api_key: Option<&str>,
    body: Option<HttpBody>,
    timeout_ms: i32,
) -> Result<(u16, String), String> {
    let started = Instant::now();
    let parsed = parse_url(url)?;
    let agent_w = to_wide("OrcaVoice/5.2");
    let h_sess_raw = unsafe {
        let mut h = WinHttpOpen(
            agent_w.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        );
        if h.is_null() {
            h = WinHttpOpen(
                agent_w.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            );
        }
        h
    };
    if h_sess_raw.is_null() {
        return Err("WinHttpOpen 失败".to_string());
    }
    let _h_sess = WinHttpHandle(h_sess_raw);
    unsafe {
        WinHttpSetTimeouts(h_sess_raw, timeout_ms.min(4000), timeout_ms.min(4000), timeout_ms, timeout_ms);
    }

    let host_w = to_wide(&parsed.host);
    let h_conn_raw = unsafe { WinHttpConnect(h_sess_raw, host_w.as_ptr(), parsed.port, 0) };
    if h_conn_raw.is_null() {
        return Err(format!("无法连接到 {}:{}", parsed.host, parsed.port));
    }
    let _h_conn = WinHttpHandle(h_conn_raw);

    let verb_w = to_wide(method);
    let path_w = to_wide(&parsed.path);
    let flags = if parsed.https { WINHTTP_FLAG_SECURE } else { 0 };
    let h_req_raw = unsafe {
        WinHttpOpenRequest(
            h_conn_raw,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            flags,
        )
    };
    if h_req_raw.is_null() {
        return Err("WinHttpOpenRequest 失败".to_string());
    }
    let limit = Duration::from_millis(timeout_ms.max(1) as u64);
    let request = TimedRequest::new(h_req_raw, limit.saturating_sub(started.elapsed()));
    let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    let kept_here = unsafe {
        WinHttpSetOption(h_req_raw, WINHTTP_OPTION_REDIRECT_POLICY, &never as *const u32 as *const c_void, 4)
    };
    if kept_here == 0 {
        return Err(request.problem("无法关闭自动跳转，已停止"));
    }

    let content_type = body.as_ref().map_or("application/json", |b| b.content_type);
    let mut hdrs = format!("Content-Type: {content_type}\r\nAccept: application/json\r\n");
    if let Some(k) = api_key {
        let kt = k.trim();
        if !kt.is_empty() {
            hdrs.push_str("Authorization: Bearer ");
            hdrs.push_str(kt);
            hdrs.push_str("\r\n");
        }
    }
    let hdrs_w = to_wide(&hdrs);
    unsafe {
        WinHttpAddRequestHeaders(
            h_req_raw,
            hdrs_w.as_ptr(),
            u32::MAX,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );
    }

    let (body_ptr, body_len) = match body {
        Some(b) if !b.bytes.is_empty() => (b.bytes.as_ptr() as *const c_void, b.bytes.len() as u32),
        _ => (ptr::null(), 0u32),
    };

    let sent = unsafe {
        WinHttpSendRequest(
            h_req_raw,
            ptr::null(),
            0,
            body_ptr,
            body_len,
            body_len,
            0,
        )
    };
    if sent == 0 {
        return Err(request.problem("云端请求发送失败（请检查网络或 API URL）"));
    }

    let recvd = unsafe { WinHttpReceiveResponse(h_req_raw, ptr::null_mut()) };
    if recvd == 0 {
        return Err(request.problem("云端接口响应超时或中断"));
    }

    let mut status_code: u32 = 0;
    let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            h_req_raw,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut status_code as *mut u32 as *mut c_void,
            &mut status_size,
            ptr::null_mut(),
        );
    }

    let mut out_bytes: Vec<u8> = Vec::new();
    while !request.is_closed() {
        let mut avail: u32 = 0;
        let ok_q = unsafe { WinHttpQueryDataAvailable(h_req_raw, &mut avail) };
        if ok_q == 0 || avail == 0 {
            break;
        }
        let to_read = avail.min(65536) as usize;
        let mut chunk = vec![0u8; to_read];
        let mut read: u32 = 0;
        let ok_r = unsafe {
            WinHttpReadData(
                h_req_raw,
                chunk.as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut read,
            )
        };
        if ok_r == 0 || read == 0 {
            break;
        }
        out_bytes.extend_from_slice(&chunk[..read as usize]);
        if out_bytes.len() > 2 * 1024 * 1024 {
            break;
        }
    }

    // Half an answer is none.
    if request.is_closed() {
        return Err(TOO_LATE.to_string());
    }
    let text = String::from_utf8_lossy(&out_bytes).into_owned();
    Ok((status_code as u16, text))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub model: String,
    pub message: String,
}

pub fn fetch_models(base_url: &str, api_key: Option<&str>) -> Result<Vec<String>, String> {
    let url = join_endpoint(base_url, "models");
    let (status, body) = winhttp_request("GET", &url, api_key, None, 10000)?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "拉取模型失败 (HTTP {}): {}",
            status,
            sanitize_error_snippet(&body)
        ));
    }
    let val: Value =
        serde_json::from_str(&body).map_err(|e| format!("解析 /models 响应失败: {}", e))?;
    let mut ids: Vec<String> = Vec::new();
    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                let s = id.trim();
                if !s.is_empty() && !ids.iter().any(|x| x == s) {
                    ids.push(s.to_string());
                }
            }
        }
    } else if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
            {
                let s = id.trim();
                if !s.is_empty() && !ids.iter().any(|x| x == s) {
                    ids.push(s.to_string());
                }
            }
        }
    }
    ids.sort();
    Ok(ids)
}

pub fn sanitize_error_snippet(s: &str) -> String {
    let trimmed = s.trim().replace(['\n', '\r'], " ");
    trimmed.chars().take(140).collect()
}

fn build_tools_responses(bots: &[BotEntry]) -> Value {
    let bot_names: Vec<String> = bots.iter().map(|b| b.name.clone()).collect();
    json!([
        {
            "type": "function",
            "name": "send_to_bot",
            "description": "当用户原话明确点名可用机器人之一且有待发内容时调用",
            "parameters": {
                "type": "object",
                "properties": {
                    "bot": { "type": "string", "enum": bot_names },
                    "msg": { "type": "string", "description": "仅从原话提取的干净正文，严禁编造新词" }
                },
                "required": ["bot", "msg"]
            }
        },
        {
            "type": "function",
            "name": "need_choose_bot",
            "description": "当用户有完整待发内容但未点名具体机器人时调用（禁止猜测机器人）",
            "parameters": {
                "type": "object",
                "properties": {
                    "msg": { "type": "string", "description": "原话正文，严禁编造或替用户回答" }
                },
                "required": ["msg"]
            }
        },
        {
            "type": "function",
            "name": "cancel_exit",
            "description": "当用户表达取消、退出、算了、别发时调用",
            "parameters": { "type": "object", "properties": {} }
        },
        {
            "type": "function",
            "name": "clear_retry",
            "description": "当用户表达重说、清空重新录时调用",
            "parameters": { "type": "object", "properties": {} }
        }
    ])
}

fn build_tools_chat_completions(bots: &[BotEntry]) -> Value {
    let resp_tools = build_tools_responses(bots);
    let arr = resp_tools.as_array().cloned().unwrap_or_default();
    let wrapped: Vec<Value> = arr
        .into_iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": t["parameters"]
                }
            })
        })
        .collect();
    Value::Array(wrapped)
}

fn build_cloud_instructions(bots: &[BotEntry]) -> String {
    let names: Vec<&str> = bots.iter().map(|b| b.name.as_str()).collect();
    format!(
        "你是 Orca 语音调度结构化抽取器（不是聊天助手）。可用机器人：{}。\
        严禁编造原话中未出现的词，严禁替用户回答问题；有“不对/不是”口误改口时取改口后的机器人与内容；\
        必须调用且只调用一个工具。",
        names.join("、")
    )
}

fn parse_tool_call(name: &str, args_str: &str) -> Result<RouterDecision, String> {
    let args: Value = serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
    match name {
        "send_to_bot" => Ok(RouterDecision {
            action: "send_to_bot".to_string(),
            bot_name: args.get("bot").and_then(|v| v.as_str()).map(|s| s.to_string()),
            option_index: None,
            clean_message: args
                .get("msg")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            utterance_complete: true,
            explicit_send_trigger: false,
        }),
        "need_choose_bot" => Ok(RouterDecision {
            action: "need_choose_bot".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: args
                .get("msg")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            utterance_complete: true,
            explicit_send_trigger: false,
        }),
        "cancel_exit" => Ok(RouterDecision {
            action: "cancel_exit".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        }),
        "clear_retry" => Ok(RouterDecision {
            action: "clear_retry".to_string(),
            bot_name: None,
            option_index: None,
            clean_message: None,
            utterance_complete: true,
            explicit_send_trigger: false,
        }),
        other => Err(format!("未知云端工具名: {}", other)),
    }
}

pub fn route_listening_cloud(
    cfg: &AppConfig,
    api_key: &str,
    utterance: &str,
    bots: &[BotEntry],
) -> Result<(RouterDecision, String), String> {
    if cfg.cloud_base_url.trim().is_empty() {
        return Err("未配置云端 API URL".to_string());
    }
    if cfg.cloud_model.trim().is_empty() {
        return Err("未配置云端模型".to_string());
    }

    let wire = cfg.cloud_wire_api.trim().to_lowercase();
    let effort = match cfg.cloud_reasoning_effort.trim().to_lowercase().as_str() {
        "none" | "low" | "medium" | "high" => cfg.cloud_reasoning_effort.trim().to_lowercase(),
        _ => "none".to_string(),
    };

    if wire == "chat_completions" {
        let url = join_endpoint(&cfg.cloud_base_url, "chat/completions");
        let mut payload = json!({
            "model": cfg.cloud_model,
            "messages": [
                { "role": "system", "content": build_cloud_instructions(bots) },
                { "role": "user", "content": utterance.trim() }
            ],
            "tools": build_tools_chat_completions(bots),
            "tool_choice": "required",
            "max_tokens": 160
        });
        if effort != "none" {
            payload["reasoning_effort"] = json!(effort);
        }
        let body_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
        let (status, resp_body) =
            winhttp_request("POST", &url, Some(api_key), Some(&body_bytes), 12000)?;
        if !(200..300).contains(&status) {
            return Err(format!(
                "Chat Completions HTTP {}: {}",
                status,
                sanitize_error_snippet(&resp_body)
            ));
        }
        let val: Value = serde_json::from_str(&resp_body)
            .map_err(|e| format!("解析 Chat Completions JSON 失败: {}", e))?;
        let tc = val
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("tool_calls"))
            .and_then(|t| t.get(0))
            .and_then(|t| t.get("function"))
            .ok_or_else(|| "Chat Completions 未返回 tool_calls".to_string())?;
        let fname = tc.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let fargs = tc.get("arguments").and_then(|v| v.as_str()).unwrap_or("{}");
        let dec = parse_tool_call(fname, fargs)?;
        Ok((dec, format!("{}({})", fname, fargs)))
    } else {
        // Default: Responses API (OpenAI Responses / Codex compatible)
        let url = join_endpoint(&cfg.cloud_base_url, "responses");
        let payload = json!({
            "model": cfg.cloud_model,
            "instructions": build_cloud_instructions(bots),
            "input": utterance.trim(),
            "tools": build_tools_responses(bots),
            "tool_choice": "required",
            "reasoning": { "effort": effort },
            "max_output_tokens": 160
        });
        let body_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
        let (status, resp_body) =
            winhttp_request("POST", &url, Some(api_key), Some(&body_bytes), 12000)?;
        if !(200..300).contains(&status) {
            let low = resp_body.to_lowercase();
            if status == 400 && effort == "none" && (low.contains("reasoning") || low.contains("effort"))
            {
                return Err(format!(
                    "网关不支持 reasoning.effort=none，请将思维深度改为 low (HTTP 400): {}",
                    sanitize_error_snippet(&resp_body)
                ));
            }
            return Err(format!(
                "Responses API HTTP {}: {}",
                status,
                sanitize_error_snippet(&resp_body)
            ));
        }
        let val: Value = serde_json::from_str(&resp_body)
            .map_err(|e| format!("解析 Responses API JSON 失败: {}", e))?;
        let outputs = val
            .get("output")
            .and_then(|o| o.as_array())
            .ok_or_else(|| "Responses API 缺少 output 数组".to_string())?;
        for item in outputs {
            if item.get("type").and_then(|v| v.as_str()) == Some("function_call") {
                let fname = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let fargs = item.get("arguments").and_then(|v| v.as_str()).unwrap_or("{}");
                let dec = parse_tool_call(fname, fargs)?;
                return Ok((dec, format!("{}({})", fname, fargs)));
            }
        }
        Err("Responses API 未返回 function_call".to_string())
    }
}

pub fn test_connection(
    base_url: &str,
    wire_api: &str,
    model: &str,
    reasoning_effort: &str,
    api_key: &str,
) -> CloudTestResult {
    let t0 = Instant::now();
    if base_url.trim().is_empty() {
        return CloudTestResult {
            ok: false,
            latency_ms: 0,
            model: model.to_string(),
            message: "请先填写 API URL".to_string(),
        };
    }
    if model.trim().is_empty() {
        return CloudTestResult {
            ok: false,
            latency_ms: 0,
            model: String::new(),
            message: "请先选择或填写模型名称".to_string(),
        };
    }

    let wire = wire_api.trim().to_lowercase();
    let effort = match reasoning_effort.trim().to_lowercase().as_str() {
        "none" | "low" | "medium" | "high" => reasoning_effort.trim().to_lowercase(),
        _ => "none".to_string(),
    };

    let (url, payload) = if wire == "chat_completions" {
        let mut p = json!({
            "model": model.trim(),
            "messages": [{"role": "user", "content": "回复OK"}],
            "max_tokens": 16
        });
        if effort != "none" {
            p["reasoning_effort"] = json!(effort);
        }
        (join_endpoint(base_url, "chat/completions"), p)
    } else {
        let p = json!({
            "model": model.trim(),
            "instructions": "简短回复OK",
            "input": "测试连接",
            "reasoning": { "effort": effort },
            "max_output_tokens": 16
        });
        (join_endpoint(base_url, "responses"), p)
    };

    let bytes = match serde_json::to_vec(&payload) {
        Ok(b) => b,
        Err(e) => {
            return CloudTestResult {
                ok: false,
                latency_ms: t0.elapsed().as_millis() as u64,
                model: model.to_string(),
                message: format!("构造请求失败: {}", e),
            };
        }
    };

    match winhttp_request("POST", &url, Some(api_key), Some(&bytes), 12000) {
        Ok((status, _body)) if (200..300).contains(&status) => CloudTestResult {
            ok: true,
            latency_ms: t0.elapsed().as_millis() as u64,
            model: model.to_string(),
            message: format!("连接成功 ({} ms)", t0.elapsed().as_millis()),
        },
        Ok((status, body)) => {
            let low = body.to_lowercase();
            let hint = if status == 400
                && effort == "none"
                && (low.contains("reasoning") || low.contains("effort"))
            {
                "该模型/网关不支持思维深度「关闭(none)」，请改选「低(low)」重试".to_string()
            } else {
                format!("HTTP {}: {}", status, sanitize_error_snippet(&body))
            };
            CloudTestResult {
                ok: false,
                latency_ms: t0.elapsed().as_millis() as u64,
                model: model.to_string(),
                message: hint,
            }
        }
        Err(e) => CloudTestResult {
            ok: false,
            latency_ms: t0.elapsed().as_millis() as u64,
            model: model.to_string(),
            message: e,
        },
    }
}
