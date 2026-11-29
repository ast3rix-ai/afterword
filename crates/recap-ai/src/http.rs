//! Provider wire formats: request building (pure, unit-tested) and streaming response parsing.
//!
//! All generation goes through [`complete`], which always streams: NDJSON for Ollama, SSE for
//! OpenAI-compatible, Anthropic and Gemini. Timeouts: 10 s to connect, 300 s idle between bytes
//! (covers a cold local model load), no total limit.
use crate::provider::{Provider, ProviderKind, ANTHROPIC_URL, GEMINI_URL};
use crate::{keys, provider, Error, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;

/// Anthropic API version header (2026-10-21: no temperature/top_p/top_k on Messages requests).
pub const ANTHROPIC_VERSION: &str = "2026-10-21";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role { User, Assistant }

#[derive(Debug, Clone, PartialEq)]
pub struct Msg { pub role: Role, pub content: String }
impl Msg {
    pub fn user(s: impl Into<String>) -> Self { Self { role: Role::User, content: s.into() } }
    pub fn assistant(s: impl Into<String>) -> Self { Self { role: Role::Assistant, content: s.into() } }
}

/// One generation request, provider-neutral.
#[derive(Debug, Clone)]
pub struct LlmRequest {
    pub system: String,
    pub messages: Vec<Msg>,
    /// JSON Schema for structured output (all properties required, no additional properties).
    pub json_schema: Option<Value>,
    pub max_tokens: u32,
    /// Sent to Ollama/Gemini only (Anthropic 2026-10-21 rejects it; OpenAI reasoning models too).
    pub temperature: Option<f32>,
    /// Ollama context window; ignored elsewhere.
    pub num_ctx: Option<u32>,
    /// Let a local thinking model (qwen3.5, …) reason before answering. Slower, more accurate.
    /// Ollama only; cloud providers use their own defaults.
    pub think: bool,
}

impl LlmRequest {
    pub fn new(system: impl Into<String>, messages: Vec<Msg>) -> Self {
        Self { system: system.into(), messages, json_schema: None, max_tokens: 8192, temperature: Some(0.2), num_ctx: None, think: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamFormat { Ndjson, Sse }

#[derive(Debug, Clone)]
pub struct HttpCall {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub format: StreamFormat,
}

fn anthropic_has_effort(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    m.starts_with("claude-fable") || m.starts_with("claude-mythos")
        || ["claude-opus-5", "claude-sonnet-5", "claude-haiku-5", "claude-opus-4-6", "claude-opus-4-7", "claude-opus-4-8", "claude-sonnet-4-6"].iter().any(|p| m.starts_with(p))
}

fn anthropic_has_fallbacks(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    m.starts_with("claude-fable-5") || m.starts_with("claude-opus-5") || m == "claude-sonnet-5-5"
}

fn ollama_keep_alive() -> String {
    std::env::var("RECAP_OLLAMA_KEEP_ALIVE").unwrap_or_else(|_| "5m".into())
}

/// Build the streaming HTTP call for a provider. `key` is only placed in headers.
pub fn build_call(p: &Provider, req: &LlmRequest, key: Option<&str>) -> Result<HttpCall> {
    let role = |r: Role| if r == Role::User { "user" } else { "assistant" };
    match &p.kind {
        ProviderKind::Ollama => {
            let mut messages = vec![json!({"role": "system", "content": req.system})];
            messages.extend(req.messages.iter().map(|m| json!({"role": role(m.role), "content": m.content})));
            let mut options = json!({});
            if let Some(t) = req.temperature { options["temperature"] = json!(t); }
            if let Some(n) = req.num_ctx { options["num_ctx"] = json!(n); }
            options["num_predict"] = json!(req.max_tokens);
            let mut body = json!({"model": p.model, "messages": messages, "stream": true, "think": req.think,
                "options": options, "keep_alive": ollama_keep_alive()});
            if let Some(s) = &req.json_schema { body["format"] = s.clone(); }
            Ok(HttpCall { url: format!("{}/api/chat", provider::ollama_url()), headers: vec![], body, format: StreamFormat::Ndjson })
        }
        ProviderKind::OpenAiCompatible { base_url } => {
            let mut messages = vec![json!({"role": "system", "content": req.system})];
            messages.extend(req.messages.iter().map(|m| json!({"role": role(m.role), "content": m.content})));
            let mut body = json!({"model": p.model, "messages": messages, "stream": true});
            if let Some(s) = &req.json_schema {
                body["response_format"] = json!({"type": "json_schema", "json_schema": {"name": "recap_output", "strict": true, "schema": s}});
            }
            if p.is_local() {
                if let Some(t) = req.temperature { body["temperature"] = json!(t); }
            }
            let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
            if let Some(k) = key { headers.push(("authorization".into(), format!("Bearer {k}"))); }
            if base_url.contains("openrouter.ai") {
                headers.push(("x-title".into(), "Afterword".into()));
            }
            Ok(HttpCall { url: format!("{}/chat/completions", base_url.trim_end_matches('/')), headers, body, format: StreamFormat::Sse })
        }
        ProviderKind::Anthropic => {
            let key = key.ok_or_else(|| Error::NoKey(p.id.clone()))?;
            let messages: Vec<Value> = req.messages.iter().map(|m| json!({"role": role(m.role), "content": m.content})).collect();
            let mut body = json!({"model": p.model, "max_tokens": req.max_tokens.max(1024), "system": req.system,
                "messages": messages, "stream": true});
            let mut oc = serde_json::Map::new();
            if anthropic_has_effort(&p.model) { oc.insert("effort".into(), json!("medium")); }
            if let Some(s) = &req.json_schema { oc.insert("format".into(), json!({"type": "json_schema", "schema": s})); }
            if !oc.is_empty() { body["output_config"] = Value::Object(oc); }
            let mut headers = vec![
                ("content-type".to_string(), "application/json".to_string()),
                ("x-api-key".into(), key.to_string()),
                ("anthropic-version".into(), ANTHROPIC_VERSION.into()),
            ];
            if anthropic_has_fallbacks(&p.model) {
                body["fallbacks"] = json!("default");
                headers.push(("anthropic-beta".into(), "server-side-fallback-2026-07-01".into()));
            }
            Ok(HttpCall { url: format!("{ANTHROPIC_URL}/v1/messages"), headers, body, format: StreamFormat::Sse })
        }
        ProviderKind::Gemini => {
            let key = key.ok_or_else(|| Error::NoKey(p.id.clone()))?;
            let contents: Vec<Value> = req.messages.iter().map(|m| json!({
                "role": if m.role == Role::User { "user" } else { "model" }, "parts": [{"text": m.content}]})).collect();
            let mut gc = json!({"maxOutputTokens": req.max_tokens});
            if let Some(t) = req.temperature { gc["temperature"] = json!(t); }
            if req.json_schema.is_some() { gc["responseMimeType"] = json!("application/json"); }
            let body = json!({"systemInstruction": {"parts": [{"text": req.system}]}, "contents": contents, "generationConfig": gc});
            Ok(HttpCall {
                url: format!("{GEMINI_URL}/v1beta/models/{}:streamGenerateContent?alt=sse", p.model),
                headers: vec![("content-type".into(), "application/json".into()), ("x-goog-api-key".into(), key.to_string())],
                body, format: StreamFormat::Sse,
            })
        }
    }
}

/// Result of one stream line.
#[derive(Debug, PartialEq)]
pub enum Piece { Text(String), Done, Skip }

/// Parse one line of a provider's stream (NDJSON line or SSE line incl. its `data:` prefix).
pub fn parse_line(kind: &ProviderKind, line: &str) -> Result<Piece> {
    let line = line.trim_end_matches('\r');
    if line.trim().is_empty() { return Ok(Piece::Skip); }
    let data = match kind {
        ProviderKind::Ollama => line,
        _ => match line.strip_prefix("data:") { Some(d) => d.trim_start(), None => return Ok(Piece::Skip) },
    };
    if data == "[DONE]" { return Ok(Piece::Done); }
    let v: Value = match serde_json::from_str(data) { Ok(v) => v, Err(_) => return Ok(Piece::Skip) };
    if let Some(e) = v.get("error") {
        let msg = e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string());
        return Err(Error::Api { provider: provider_name(kind).into(), status: 200, body: truncate(&msg, 500) });
    }
    match kind {
        ProviderKind::Ollama => {
            let t = v["message"]["content"].as_str().unwrap_or("");
            if v["done"].as_bool() == Some(true) {
                return Ok(if t.is_empty() { Piece::Done } else { Piece::Text(t.to_string()) });
            }
            Ok(if t.is_empty() { Piece::Skip } else { Piece::Text(t.to_string()) })
        }
        ProviderKind::OpenAiCompatible { .. } => {
            let c = &v["choices"][0];
            if let Some(t) = c["delta"]["content"].as_str() { if !t.is_empty() { return Ok(Piece::Text(t.into())); } }
            if c["finish_reason"].as_str() == Some("content_filter") { return Err(Error::Refused("content filter".into())); }
            Ok(Piece::Skip)
        }
        ProviderKind::Anthropic => match v["type"].as_str() {
            Some("content_block_delta") if v["delta"]["type"] == "text_delta" => Ok(Piece::Text(v["delta"]["text"].as_str().unwrap_or("").into())),
            Some("message_delta") if v["delta"]["stop_reason"] == "refusal" => {
                Err(Error::Refused(v["delta"]["stop_details"]["category"].as_str().unwrap_or("refusal").into()))
            }
            Some("message_stop") => Ok(Piece::Done),
            _ => Ok(Piece::Skip),
        },
        ProviderKind::Gemini => {
            if let Some(r) = v["promptFeedback"]["blockReason"].as_str() { return Err(Error::Refused(r.into())); }
            let c = &v["candidates"][0];
            if matches!(c["finishReason"].as_str(), Some("SAFETY" | "PROHIBITED_CONTENT" | "BLOCKLIST")) {
                return Err(Error::Refused(c["finishReason"].as_str().unwrap_or("").into()));
            }
            let t: String = c["content"]["parts"].as_array().into_iter().flatten()
                .filter(|p| p["thought"].as_bool() != Some(true))
                .filter_map(|p| p["text"].as_str()).collect();
            Ok(if t.is_empty() { Piece::Skip } else { Piece::Text(t) })
        }
    }
}

fn provider_name(kind: &ProviderKind) -> &'static str {
    match kind { ProviderKind::Ollama => "Ollama", ProviderKind::OpenAiCompatible { .. } => "OpenAI-compatible endpoint",
        ProviderKind::Anthropic => "Anthropic", ProviderKind::Gemini => "Gemini" }
}

pub(crate) fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(300))
        .user_agent(concat!("Afterword/", env!("CARGO_PKG_VERSION")))
        .build().expect("http client"))
}

/// Key for a provider: required for cloud providers, optional for local endpoints.
pub(crate) fn key_for(p: &Provider) -> Result<Option<String>> {
    if p.needs_key() {
        keys::get_key(&p.id)?.map(Some).ok_or_else(|| Error::NoKey(p.id.clone()))
    } else {
        Ok(keys::get_key(&p.id).ok().flatten())
    }
}

pub(crate) async fn get_json(url: &str, headers: &[(String, String)], timeout: Duration) -> Result<Value> {
    let mut rq = client().get(url).timeout(timeout);
    for (k, v) in headers { rq = rq.header(k, v); }
    let r = rq.send().await.map_err(|e| Error::Http(e.without_url().to_string()))?;
    let status = r.status();
    let text = r.text().await.map_err(|e| Error::Http(e.without_url().to_string()))?;
    if !status.is_success() {
        return Err(Error::Api { provider: host_of(url), status: status.as_u16(), body: truncate(&text, 500) });
    }
    serde_json::from_str(&text).map_err(|e| Error::Parse(e.to_string()))
}

fn host_of(url: &str) -> String { url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or("").to_string() }

/// Stream a completion, calling `on_token` for each text piece; returns the full text.
/// Retries once without the JSON schema if the endpoint rejects structured output (HTTP 400),
/// and once without `think` for Ollama models that do not support it.
pub async fn complete(p: &Provider, req: &LlmRequest, on_token: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    let key = key_for(p)?;
    let mut call = build_call(p, req, key.as_deref())?;
    let mut retried = false;
    loop {
        match send_stream(p, &call, on_token).await {
            Err(Error::Api { status: 400, body, .. }) if !retried && matches!(p.kind, ProviderKind::Ollama) && body.contains("think") => {
                call.body.as_object_mut().map(|o| o.remove("think"));
                retried = true;
            }
            Err(Error::Api { status: 400, .. }) if !retried && req.json_schema.is_some() => {
                let mut r2 = req.clone();
                r2.json_schema = None;
                call = build_call(p, &r2, key.as_deref())?;
                retried = true;
            }
            other => return other,
        }
    }
}

async fn send_stream(p: &Provider, call: &HttpCall, on_token: &mut (dyn FnMut(&str) + Send)) -> Result<String> {
    let mut rq = client().post(&call.url).json(&call.body);
    for (k, v) in &call.headers { rq = rq.header(k, v); }
    let resp = rq.send().await.map_err(|e| Error::Http(e.without_url().to_string()))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let msg = serde_json::from_str::<Value>(&body).ok()
            .and_then(|v| v["error"]["message"].as_str().or(v["error"].as_str()).map(str::to_string))
            .unwrap_or(body);
        return Err(Error::Api { provider: provider_name(&p.kind).into(), status: status.as_u16(), body: truncate(&msg, 500) });
    }
    let mut out = String::new();
    let mut buf: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    'outer: while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| Error::Http(e.without_url().to_string()))?;
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line[..line.len() - 1]).into_owned();
            match parse_line(&p.kind, &line)? {
                Piece::Text(t) => { on_token(&t); out.push_str(&t); }
                Piece::Done => break 'outer,
                Piece::Skip => {}
            }
        }
    }
    if !buf.is_empty() {
        if let Piece::Text(t) = parse_line(&p.kind, &String::from_utf8_lossy(&buf))? { on_token(&t); out.push_str(&t); }
    }
    Ok(out)
}

/// Unload a local Ollama model from memory now (frees VRAM). No-op for other providers.
pub async fn unload(p: &Provider) -> Result<()> {
    if !matches!(p.kind, ProviderKind::Ollama) { return Ok(()); }
    let body = json!({"model": p.model, "keep_alive": 0});
    client().post(format!("{}/api/generate", provider::ollama_url())).json(&body).send().await
        .map_err(|e| Error::Http(e.without_url().to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(schema: bool) -> LlmRequest {
        let mut r = LlmRequest::new("SYS", vec![Msg::user("hi"), Msg::assistant("yo"), Msg::user("q")]);
        if schema { r.json_schema = Some(json!({"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"], "additionalProperties": false})); }
        r
    }

    #[test]
    fn ollama_request() {
        let c = build_call(&Provider::ollama("qwen3.5:9b"), &LlmRequest { num_ctx: Some(16384), ..req(true) }, None).unwrap();
        assert!(c.url.ends_with("/api/chat"));
        assert_eq!(c.format, StreamFormat::Ndjson);
        assert_eq!(c.body["messages"][0]["role"], "system");
        assert_eq!(c.body["messages"][3]["content"], "q");
        assert_eq!(c.body["options"]["num_ctx"], 16384);
        assert_eq!(c.body["format"]["type"], "object");
        assert_eq!(c.body["think"], false);
        assert_eq!(c.body["stream"], true);
    }

    #[test]
    fn openai_request_and_key_only_in_header() {
        let c = build_call(&Provider::openrouter("anthropic/claude-sonnet-5.5"), &req(true), Some("sk-secret")).unwrap();
        assert_eq!(c.url, "https://openrouter.ai/api/v1/chat/completions");
        assert!(c.headers.contains(&("authorization".into(), "Bearer sk-secret".into())));
        assert!(!c.body.to_string().contains("sk-secret"));
        assert_eq!(c.body["response_format"]["type"], "json_schema");
        assert_eq!(c.body["response_format"]["json_schema"]["strict"], true);
        assert!(c.body.get("temperature").is_none(), "no temperature for cloud OpenAI-compatible");
        let local = build_call(&Provider::lm_studio("m"), &req(false), None).unwrap();
        assert_eq!(local.url, "http://127.0.0.1:1234/v1/chat/completions");
        assert!(local.headers.iter().all(|(k, _)| k != "authorization"));
        assert!(local.body.get("response_format").is_none());
    }

    #[test]
    fn anthropic_request() {
        let c = build_call(&Provider::anthropic("claude-sonnet-5-5"), &req(true), Some("sk-ant-x")).unwrap();
        assert_eq!(c.url, "https://api.anthropic.com/v1/messages");
        assert!(c.headers.contains(&("x-api-key".into(), "sk-ant-x".into())));
        assert!(c.headers.contains(&("anthropic-version".into(), ANTHROPIC_VERSION.into())));
        assert_eq!(c.body["system"], "SYS");
        assert_eq!(c.body["messages"].as_array().unwrap().len(), 3);
        assert_eq!(c.body["output_config"]["format"]["type"], "json_schema");
        assert_eq!(c.body["output_config"]["effort"], "medium");
        assert_eq!(c.body["fallbacks"], "default");
        assert!(c.body.get("temperature").is_none());
        assert!(c.body.get("thinking").is_none());
        assert!(!c.body.to_string().contains("sk-ant-x"));
        assert!(matches!(build_call(&Provider::anthropic("claude-sonnet-5-5"), &req(false), None), Err(Error::NoKey(_))));
        let old = build_call(&Provider::anthropic("claude-haiku-4-5"), &req(false), Some("k")).unwrap();
        assert!(old.body.get("output_config").is_none() && old.body.get("fallbacks").is_none());
    }

    #[test]
    fn gemini_request() {
        let c = build_call(&Provider::gemini("gemini-2.5-flash"), &req(true), Some("g-key")).unwrap();
        assert!(c.url.ends_with("/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"));
        assert_eq!(c.body["contents"][1]["role"], "model");
        assert_eq!(c.body["systemInstruction"]["parts"][0]["text"], "SYS");
        assert_eq!(c.body["generationConfig"]["responseMimeType"], "application/json");
        assert!(c.headers.contains(&("x-goog-api-key".into(), "g-key".into())));
        assert!(!c.url.contains("g-key"));
    }

    #[test]
    fn parses_streams() {
        let o = ProviderKind::Ollama;
        assert_eq!(parse_line(&o, r#"{"message":{"role":"assistant","content":"Ahoj"},"done":false}"#).unwrap(), Piece::Text("Ahoj".into()));
        assert_eq!(parse_line(&o, r#"{"message":{"content":""},"done":true}"#).unwrap(), Piece::Done);
        assert!(parse_line(&o, r#"{"error":"model not found"}"#).is_err());

        let oa = ProviderKind::OpenAiCompatible { base_url: "x".into() };
        assert_eq!(parse_line(&oa, r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#).unwrap(), Piece::Text("Hi".into()));
        assert_eq!(parse_line(&oa, "data: [DONE]").unwrap(), Piece::Done);
        assert_eq!(parse_line(&oa, ": OPENROUTER PROCESSING").unwrap(), Piece::Skip);

        let a = ProviderKind::Anthropic;
        assert_eq!(parse_line(&a, r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}"#).unwrap(), Piece::Text("Hello".into()));
        assert_eq!(parse_line(&a, r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"..."}}"#).unwrap(), Piece::Skip);
        assert_eq!(parse_line(&a, "event: message_stop").unwrap(), Piece::Skip);
        assert_eq!(parse_line(&a, r#"data: {"type":"message_stop"}"#).unwrap(), Piece::Done);
        assert!(matches!(parse_line(&a, r#"data: {"type":"message_delta","delta":{"stop_reason":"refusal"}}"#), Err(Error::Refused(_))));
        assert!(parse_line(&a, r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#).is_err());

        let g = ProviderKind::Gemini;
        assert_eq!(parse_line(&g, r#"data: {"candidates":[{"content":{"parts":[{"text":"x","thought":true},{"text":"Ahoj"}],"role":"model"}}]}"#).unwrap(), Piece::Text("Ahoj".into()));
    }

    /// End-to-end over a mock HTTP server: SSE split across TCP writes, multibyte UTF-8 kept intact.
    #[tokio::test]
    async fn streams_from_mock_openai_server() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut req = vec![0u8; 65536];
            let n = s.read(&mut req).await.unwrap();
            let req = String::from_utf8_lossy(&req[..n]).to_string();
            let body = "data: {\"choices\":[{\"delta\":{\"content\":\"Dobr\u{fd} \"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"de\u{148}\"}}]}\n\ndata: [DONE]\n\n";
            let bytes = body.as_bytes();
            let head = format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\r\n", bytes.len());
            s.write_all(head.as_bytes()).await.unwrap();
            // split inside the multibyte "ý" to prove byte-level line buffering
            let cut = body.find('\u{fd}').unwrap() + 1;
            s.write_all(&bytes[..cut]).await.unwrap();
            s.flush().await.unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
            s.write_all(&bytes[cut..]).await.unwrap();
            req
        });
        let p = Provider::openai_compatible("mock", format!("http://127.0.0.1:{port}/v1"), "m");
        let mut toks = vec![];
        let out = complete(&p, &req(false), &mut |t: &str| toks.push(t.to_string())).await.unwrap();
        assert_eq!(out, "Dobrý deň");
        assert_eq!(toks.len(), 2);
        let raw_req = server.await.unwrap();
        assert!(raw_req.starts_with("POST /v1/chat/completions"));
        assert!(raw_req.contains("\"stream\":true"));
    }
}
