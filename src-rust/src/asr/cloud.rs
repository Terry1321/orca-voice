//! Optional OpenAI compatible transcription over WinHTTP. Used only while the user has chosen
//! "cloud first" in the settings; otherwise no audio ever leaves the computer.
use super::language::LanguageMode;
use super::{AsrMode, AsrOutput, AsrRequest, CLOUD_DEADLINE};
use crate::cloud_api::{winhttp_send, HttpBody};
use crate::config::AppConfig;
use crate::dpapi;
use serde_json::Value;
use std::time::Instant;

pub const PROVIDER: &str = "cloud_asr";
const MAX_PROMPT_CHARS: usize = 400;

#[derive(Clone)]
pub struct CloudAsr {
    url: String,
    model: String,
    api_key: Option<String>,
    /// Empty: the service finds out by itself, helped by the prompt.
    language: String,
    both: bool,
}

/// One request that owns its data, so it can run on its own thread.
pub struct CloudJob {
    asr: CloudAsr,
    pub body: Vec<u8>,
    boundary: String,
}

/// `https://host/v1` becomes `https://host/v1/audio/transcriptions`; a full endpoint stays as it is.
pub fn transcription_url(base: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    let path = base.split('?').next().unwrap_or(base);
    if path.ends_with("/transcriptions") {
        base.to_string()
    } else {
        format!("{base}/audio/transcriptions")
    }
}

pub fn wav_bytes(pcm: &[f32]) -> Vec<u8> {
    let data_len = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&32000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

/// What a Cantonese speaker says to this program; without it a service writes Mandarin or English words.
const CANTONESE_HINT: &str = "普通话或粤语口令，例如 向下碌、返主页、睇下有咩需要我、继续讲、唔好发送、确认发送";

fn prompt(request: &AsrRequest, both: bool) -> String {
    let words = request.hotwords.join("、");
    let hint = if both { CANTONESE_HINT } else { "" };
    let text = [request.context_hint, hint, words.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>();
    text.join("：").chars().take(MAX_PROMPT_CHARS).collect()
}

pub fn multipart(boundary: &str, fields: &[(&str, &str)], wav: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(wav.len() + 1024);
    for (name, value) in fields.iter().filter(|(_, v)| !v.is_empty()) {
        out.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    out.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes(),
    );
    out.extend_from_slice(wav);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

pub fn parse_answer(status: u16, body: &str) -> Result<String, String> {
    if status != 200 {
        return Err(format!("http_{status}"));
    }
    let v: Value = serde_json::from_str(body).map_err(|_| "bad_json".to_string())?;
    v.get("text").and_then(Value::as_str).map(|t| t.trim().to_string()).ok_or_else(|| "missing_text".to_string())
}

impl CloudAsr {
    pub fn new(base_url: &str, model: &str, api_key: Option<String>) -> Option<Self> {
        let ready = !base_url.trim().is_empty() && !model.trim().is_empty();
        ready.then(|| Self {
            url: transcription_url(base_url),
            model: model.trim().to_string(),
            api_key,
            language: "zh".to_string(),
            both: false,
        })
    }

    pub fn from_config(cfg: &AppConfig) -> Option<Self> {
        if AsrMode::parse(&cfg.asr_mode) != AsrMode::CloudFirst {
            return None;
        }
        let key = dpapi::load_secret_from_file(&AppConfig::asr_key_path()).ok().flatten();
        Self::new(&cfg.asr_cloud_base_url, &cfg.asr_cloud_model, key).map(|asr| asr.speaking(&cfg.asr_language_mode, &cfg.asr_cloud_language))
    }

    /// With two languages none may be fixed, unless the user has set one for the service.
    pub fn speaking(mut self, mode: &str, language: &str) -> Self {
        self.both = LanguageMode::parse(mode) == LanguageMode::Both;
        self.language = match language.trim() {
            "" if self.both => String::new(),
            "" => "zh".to_string(),
            code => code.to_string(),
        };
        self
    }

    pub fn prepare(&self, request: &AsrRequest) -> CloudJob {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let boundary = format!("----OrcaVoice{nanos:032x}");
        let fields = [
            ("model", self.model.as_str()),
            ("language", self.language.as_str()),
            ("response_format", "json"),
            ("temperature", "0"),
            ("prompt", &prompt(request, self.both)),
        ];
        let body = multipart(&boundary, &fields, &wav_bytes(request.pcm_16k));
        CloudJob { asr: self.clone(), body, boundary }
    }
}

impl CloudJob {
    pub fn run(self) -> Result<AsrOutput, String> {
        let started = Instant::now();
        let content_type = format!("multipart/form-data; boundary={}", self.boundary);
        let body = HttpBody { content_type: &content_type, bytes: &self.body };
        let limit = CLOUD_DEADLINE.as_millis() as i32;
        let (status, answer) = winhttp_send("POST", &self.asr.url, self.asr.api_key.as_deref(), Some(body), limit)?;
        let text = parse_answer(status, &answer)?;
        Ok(AsrOutput { text, provider: PROVIDER, elapsed_ms: started.elapsed().as_millis() as u64, ..Default::default() })
    }
}

/// 1.2 s with a soft tone in the middle: enough to be a valid recording, and nobody's voice.
pub fn test_sound() -> Vec<f32> {
    let tone = |i: usize| (i as f32 * 440.0 * std::f32::consts::TAU / 16000.0).sin() * 0.1;
    (0..19200).map(|i| if (4800..14400).contains(&i) { tone(i) } else { 0.0 }).collect()
}

/// Sends the test sound exactly as a sentence is sent, with the same time limit. Any well-formed answer
/// counts, an empty text included. Returns whether it worked, the time it took and what to tell the user.
pub fn test_connection(base_url: &str, model: &str, typed_key: Option<String>) -> (bool, u64, String) {
    let typed = typed_key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    let key = typed.or_else(|| dpapi::load_secret_from_file(&AppConfig::asr_key_path()).ok().flatten());
    let Some(asr) = CloudAsr::new(base_url, model, key) else {
        return (false, 0, "请填写识别接口 URL 和识别模型".to_string());
    };
    let sound = test_sound();
    let request = AsrRequest { pcm_16k: &sound, hotwords: &[], context_hint: "", language: Default::default() };
    let started = Instant::now();
    let answer = asr.prepare(&request).run();
    let spent = started.elapsed();
    let message = match answer {
        Ok(_) => return (true, spent.as_millis() as u64, String::new()),
        Err(_) if spent >= CLOUD_DEADLINE => "2.5 秒内没有结果，平时会改用本机识别".to_string(),
        Err(e) => match e.as_str() {
            "http_401" | "http_403" => "API Key 不对或没有权限".to_string(),
            "http_404" => "地址或模型不对（404）".to_string(),
            "bad_json" | "missing_text" => "接口能连上，但返回的不是 OpenAI 转写格式".to_string(),
            other => format!("连接失败（{other}）"),
        },
    };
    (false, spent.as_millis() as u64, message)
}
