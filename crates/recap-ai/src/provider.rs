//! Providers, local model discovery and detection.
use crate::{http, keys, Error, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Default local notes model. Qwen 3.5 9B: best Slovak/Czech quality of the candidates that fit
/// ≤ ~9 GB (q4_K_M 6.6 GB) and 16 GB VRAM, 256K context, structured-output support.
pub const DEFAULT_LOCAL_MODEL: &str = "qwen3.5:9b";

/// Local models in order of preference for notes. The first one that is installed wins
/// (exact name, or the same family/size with another quantisation, e.g. `qwen3.5:9b-q8_0`).
pub const PREFERRED_LOCAL_MODELS: &[&str] = &[
    "qwen3.5:9b", "gemma4:12b", "gemma3:12b", "qwen3.5:27b", "qwen3:14b", "qwen3:8b",
    "mistral-nemo", "aya-expanse:8b", "qwen2.5:14b", "gemma2:9b", "llama3.1:8b", "qwen2.5:7b",
];

pub const DEFAULT_ANTHROPIC_MODEL: &str = "claude-sonnet-5-5";
/// Suggestions for the model picker; [`list_remote_models`] returns the live list.
pub const ANTHROPIC_MODELS: &[&str] = &["claude-sonnet-5-5", "claude-opus-5-5", "claude-haiku-5-5", "claude-fable-5-2"];
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash";
pub const OLLAMA_URL: &str = "http://127.0.0.1:11434";
pub const LM_STUDIO_URL: &str = "http://127.0.0.1:1234/v1";
pub const OPENAI_URL: &str = "https://api.openai.com/v1";
pub const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1";
pub const GROQ_URL: &str = "https://api.groq.com/openai/v1";
pub const ANTHROPIC_URL: &str = "https://api.anthropic.com";
pub const GEMINI_URL: &str = "https://generativelanguage.googleapis.com";

/// A configured model. `id` names the provider account and is also the keychain entry name
/// ("ollama", "lmstudio", "openai", "openrouter", "groq", "anthropic", "gemini", or any custom id).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub id: String,
    pub kind: ProviderKind,
    pub model: String,
}

/// JSON: `{"type":"ollama"}`, `{"type":"openAiCompatible","baseUrl":"https://openrouter.ai/api/v1"}`,
/// `{"type":"anthropic"}`, `{"type":"gemini"}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ProviderKind {
    Ollama,
    OpenAiCompatible {
        #[serde(rename = "baseUrl")]
        base_url: String,
    },
    Anthropic,
    Gemini,
}

impl Provider {
    pub fn ollama(model: impl Into<String>) -> Self { Self { id: "ollama".into(), kind: ProviderKind::Ollama, model: model.into() } }
    pub fn anthropic(model: impl Into<String>) -> Self { Self { id: "anthropic".into(), kind: ProviderKind::Anthropic, model: model.into() } }
    pub fn gemini(model: impl Into<String>) -> Self { Self { id: "gemini".into(), kind: ProviderKind::Gemini, model: model.into() } }
    pub fn openai_compatible(id: impl Into<String>, base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self { id: id.into(), kind: ProviderKind::OpenAiCompatible { base_url: base_url.into() }, model: model.into() }
    }
    pub fn openai(model: impl Into<String>) -> Self { Self::openai_compatible("openai", OPENAI_URL, model) }
    pub fn openrouter(model: impl Into<String>) -> Self { Self::openai_compatible("openrouter", OPENROUTER_URL, model) }
    pub fn groq(model: impl Into<String>) -> Self { Self::openai_compatible("groq", GROQ_URL, model) }
    pub fn lm_studio(model: impl Into<String>) -> Self { Self::openai_compatible("lmstudio", LM_STUDIO_URL, model) }

    /// Runs on this computer (no data leaves the machine).
    pub fn is_local(&self) -> bool {
        match &self.kind {
            ProviderKind::Ollama => true,
            ProviderKind::OpenAiCompatible { base_url } => is_loopback(base_url),
            _ => false,
        }
    }

    /// Whether a request needs a keychain key (local endpoints work without one).
    pub fn needs_key(&self) -> bool { !self.is_local() }

    /// Rough context budget (characters of transcript) the notes/chat code may put in one request.
    pub fn context_chars(&self) -> usize {
        if self.is_local() { 24_000 } else { 400_000 }
    }
}

pub(crate) fn is_loopback(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', ':']).next().unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "0.0.0.0") || host.ends_with(".localhost")
}

/// Ollama base URL: `RECAP_OLLAMA_URL`, else http://127.0.0.1:11434.
pub fn ollama_url() -> String {
    std::env::var("RECAP_OLLAMA_URL").ok().filter(|s| !s.trim().is_empty())
        .map(|s| s.trim_end_matches('/').to_string()).unwrap_or_else(|| OLLAMA_URL.to_string())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    pub name: String,
    pub size_bytes: u64,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
}

/// Installed Ollama models (`GET /api/tags`). Errors when Ollama is not running.
pub async fn list_local_models() -> Result<Vec<LocalModel>> {
    let v = http::get_json(&format!("{}/api/tags", ollama_url()), &[], Duration::from_secs(3)).await?;
    Ok(parse_tags(&v))
}

pub(crate) fn parse_tags(v: &serde_json::Value) -> Vec<LocalModel> {
    v["models"].as_array().into_iter().flatten().filter_map(|m| {
        Some(LocalModel {
            name: m["name"].as_str()?.to_string(),
            size_bytes: m["size"].as_u64().unwrap_or(0),
            family: m["details"]["family"].as_str().map(str::to_string),
            parameter_size: m["details"]["parameter_size"].as_str().map(str::to_string),
            quantization: m["details"]["quantization_level"].as_str().map(str::to_string),
        })
    }).collect()
}

/// Best installed model for notes from [`PREFERRED_LOCAL_MODELS`]; `None` if none of them is
/// installed (the app then offers to pull [`DEFAULT_LOCAL_MODEL`]).
pub fn pick_local_model(installed: &[LocalModel]) -> Option<String> {
    let names: Vec<&str> = installed.iter().map(|m| m.name.as_str()).collect();
    for want in PREFERRED_LOCAL_MODELS {
        let (wf, wt) = want.split_once(':').unwrap_or((want, "latest"));
        // exact (":latest" is implied when no tag)
        if let Some(n) = names.iter().find(|n| { let (f, t) = n.split_once(':').unwrap_or((n, "latest")); f == wf && t == wt }) {
            return Some(n.to_string());
        }
        // same family and size, other quantisation: "qwen3.5:9b" ~ "qwen3.5:9b-q8_0"
        if wt != "latest" {
            if let Some(n) = names.iter().find(|n| n.split_once(':').is_some_and(|(f, t)| f == wf && t.starts_with(&format!("{wt}-")))) {
                return Some(n.to_string());
            }
        }
    }
    None
}

/// What is available right now, for first-run setup and the model picker.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detection {
    /// Ollama version when the server answers, else `None`.
    pub ollama_version: Option<String>,
    pub ollama_models: Vec<LocalModel>,
    /// LM Studio model ids when its local server answers on :1234.
    pub lm_studio_models: Option<Vec<String>>,
    /// Provider ids with a key in the keychain (of anthropic, openai, openrouter, groq, gemini).
    pub keys: Vec<String>,
    /// The provider Afterword would use for notes by default (local first).
    pub recommended: Option<Provider>,
}

/// Probe Ollama, LM Studio and the keychain. Never fails; missing pieces are just absent.
pub async fn detect() -> Detection {
    let mut d = Detection::default();
    let base = ollama_url();
    if let Ok(v) = http::get_json(&format!("{base}/api/version"), &[], Duration::from_millis(1500)).await {
        d.ollama_version = v["version"].as_str().map(str::to_string);
        d.ollama_models = list_local_models().await.unwrap_or_default();
    }
    if let Ok(v) = http::get_json(&format!("{LM_STUDIO_URL}/models"), &[], Duration::from_millis(1500)).await {
        d.lm_studio_models = Some(v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect());
    }
    for id in ["anthropic", "openai", "openrouter", "groq", "gemini"] {
        if keys::has_key(id) { d.keys.push(id.to_string()); }
    }
    d.recommended = if let Some(m) = pick_local_model(&d.ollama_models) {
        Some(Provider::ollama(m))
    } else if let Some(m) = d.ollama_models.first() {
        Some(Provider::ollama(m.name.clone()))
    } else if let Some(m) = d.lm_studio_models.as_ref().and_then(|v| v.first()) {
        Some(Provider::lm_studio(m.clone()))
    } else if d.keys.iter().any(|k| k == "anthropic") {
        Some(Provider::anthropic(DEFAULT_ANTHROPIC_MODEL))
    } else if d.keys.iter().any(|k| k == "gemini") {
        Some(Provider::gemini(DEFAULT_GEMINI_MODEL))
    } else {
        None
    };
    d
}

/// Live model ids from the provider (OpenAI-compatible `GET /models`, Anthropic `GET /v1/models`,
/// Gemini `GET /v1beta/models`, Ollama `/api/tags`). Uses the keychain key where needed.
pub async fn list_remote_models(p: &Provider) -> Result<Vec<String>> {
    let key = http::key_for(p)?;
    let t = Duration::from_secs(10);
    match &p.kind {
        ProviderKind::Ollama => Ok(list_local_models().await?.into_iter().map(|m| m.name).collect()),
        ProviderKind::OpenAiCompatible { base_url } => {
            let mut h = vec![];
            if let Some(k) = &key { h.push(("authorization".to_string(), format!("Bearer {k}"))); }
            let v = http::get_json(&format!("{}/models", base_url.trim_end_matches('/')), &h, t).await?;
            Ok(v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect())
        }
        ProviderKind::Anthropic => {
            let k = key.ok_or_else(|| Error::NoKey(p.id.clone()))?;
            let h = vec![("x-api-key".to_string(), k), ("anthropic-version".to_string(), http::ANTHROPIC_VERSION.to_string())];
            let v = http::get_json(&format!("{ANTHROPIC_URL}/v1/models?limit=100"), &h, t).await?;
            Ok(v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect())
        }
        ProviderKind::Gemini => {
            let k = key.ok_or_else(|| Error::NoKey(p.id.clone()))?;
            let h = vec![("x-goog-api-key".to_string(), k)];
            let v = http::get_json(&format!("{GEMINI_URL}/v1beta/models?pageSize=200"), &h, t).await?;
            Ok(v["models"].as_array().into_iter().flatten()
                .filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|a| a.iter().any(|x| x == "generateContent")))
                .filter_map(|m| m["name"].as_str().map(|s| s.trim_start_matches("models/").to_string())).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lm(n: &str) -> LocalModel { LocalModel { name: n.into(), size_bytes: 0, family: None, parameter_size: None, quantization: None } }

    #[test]
    fn picks_preferred_and_quant_variants() {
        assert_eq!(pick_local_model(&[lm("llama3:8b"), lm("qwen3.5:9b-q8_0"), lm("gemma2:9b")]).as_deref(), Some("qwen3.5:9b-q8_0"));
        assert_eq!(pick_local_model(&[lm("gemma2:9b"), lm("qwen3.5:9b")]).as_deref(), Some("qwen3.5:9b"));
        assert_eq!(pick_local_model(&[lm("mistral-nemo:latest")]).as_deref(), Some("mistral-nemo:latest"));
        assert_eq!(pick_local_model(&[lm("deepseek-coder:latest")]), None);
    }

    #[test]
    fn provider_json_shape() {
        let p = Provider::openrouter("x/y");
        let s = serde_json::to_string(&p).unwrap();
        assert_eq!(s, r#"{"id":"openrouter","kind":{"type":"openAiCompatible","baseUrl":"https://openrouter.ai/api/v1"},"model":"x/y"}"#);
        assert_eq!(serde_json::from_str::<Provider>(&s).unwrap(), p);
        assert_eq!(serde_json::to_string(&Provider::ollama("m")).unwrap(), r#"{"id":"ollama","kind":{"type":"ollama"},"model":"m"}"#);
    }

    #[test]
    fn locality() {
        assert!(Provider::ollama("m").is_local());
        assert!(Provider::lm_studio("m").is_local());
        assert!(!Provider::openai("m").is_local());
        assert!(Provider::openai_compatible("x", "http://localhost:8080/v1", "m").is_local());
    }

    #[test]
    fn parses_tags() {
        let v = serde_json::json!({"models":[{"name":"qwen3.5:9b","size":6600000000u64,"details":{"family":"qwen35","parameter_size":"9B","quantization_level":"Q4_K_M"}}]});
        let m = parse_tags(&v);
        assert_eq!(m[0].name, "qwen3.5:9b");
        assert_eq!(m[0].quantization.as_deref(), Some("Q4_K_M"));
    }
}
