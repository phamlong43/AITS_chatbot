use std::{sync::Arc, time::Duration};

use aic_core::{
    config::LlmSettings,
    domain::{ChatMessage, Usage},
};
use futures::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use crate::error::LlmError;

/// Per-call overrides. `None` = use the client defaults from settings.
#[derive(Debug, Clone, Default)]
pub struct ChatOptions {
    pub model: Option<String>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub max_tokens: Option<u32>,
    /// Ask the server for a JSON object (vLLM guided decoding). Best-effort.
    pub json_mode: bool,
}

impl ChatOptions {
    /// Deterministic, short output — used for routing, rewriting, tool decisions.
    pub fn precise(max_tokens: u32) -> Self {
        Self { temperature: Some(0.0), top_p: Some(1.0), max_tokens: Some(max_tokens), ..Default::default() }
    }
}

#[derive(Debug, Clone)]
pub struct ChatOutput {
    pub content: String,
    pub usage: Usage,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Delta(String),
    Usage(Usage),
    Finish(String),
}

#[derive(Clone)]
pub struct LlmClient {
    http: reqwest::Client,
    settings: Arc<LlmSettings>,
    sem: Arc<Semaphore>,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

impl From<WireUsage> for Usage {
    fn from(u: WireUsage) -> Self {
        Usage { prompt_tokens: u.prompt_tokens, completion_tokens: u.completion_tokens }
    }
}

impl LlmClient {
    pub fn new(settings: LlmSettings) -> Result<Self, LlmError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(settings.timeout_secs))
            .build()?;
        Ok(Self { http, sem: Arc::new(Semaphore::new(settings.max_concurrency)), settings: Arc::new(settings) })
    }

    pub fn model(&self) -> &str {
        &self.settings.model
    }

    pub fn fast_model(&self) -> &str {
        &self.settings.fast_model
    }

    fn body(&self, messages: &[ChatMessage], opts: &ChatOptions, stream: bool) -> Value {
        let msgs: Vec<Value> =
            messages.iter().map(|m| json!({"role": m.role.as_str(), "content": m.content})).collect();
        let mut body = json!({
            "model": opts.model.clone().unwrap_or_else(|| self.settings.model.clone()),
            "messages": msgs,
            "temperature": opts.temperature.unwrap_or(self.settings.temperature),
            "top_p": opts.top_p.unwrap_or(self.settings.top_p),
            "max_tokens": opts.max_tokens.unwrap_or(self.settings.max_tokens),
            "stream": stream,
        });
        if stream {
            body["stream_options"] = json!({"include_usage": true});
        }
        if opts.json_mode {
            body["response_format"] = json!({"type": "json_object"});
        }
        body
    }

    async fn send(&self, body: &Value) -> Result<reqwest::Response, LlmError> {
        let url = format!("{}/chat/completions", self.settings.base_url);
        let mut attempt = 0u32;
        loop {
            let mut req = self.http.post(&url).json(body);
            if let Some(k) = &self.settings.api_key {
                req = req.bearer_auth(k);
            }
            let result: Result<reqwest::Response, LlmError> = match req.send().await {
                Ok(resp) if resp.status().is_success() => return Ok(resp),
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let body = resp.text().await.unwrap_or_default();
                    Err(LlmError::Http { status, body: aic_core::text::truncate_chars(&body, 500) })
                }
                Err(e) => Err(LlmError::from(e)),
            };
            let err = result.unwrap_err();
            if attempt >= self.settings.max_retries || !err.is_retryable() {
                return Err(err);
            }
            let backoff = Duration::from_millis(500 * 2u64.pow(attempt));
            warn!(attempt, ?backoff, error = %err, "llm call failed, retrying");
            tokio::time::sleep(backoff).await;
            attempt += 1;
        }
    }

    /// Non-streaming completion.
    pub async fn chat(&self, messages: &[ChatMessage], opts: ChatOptions) -> Result<ChatOutput, LlmError> {
        let _permit = self.sem.acquire().await.map_err(|_| LlmError::Cancelled)?;
        let body = self.body(messages, &opts, false);
        let resp = self.send(&body).await?;
        let v: Value = resp.json().await.map_err(|e| LlmError::Decode(e.to_string()))?;
        let content = v["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_string();
        let finish_reason = v["choices"][0]["finish_reason"].as_str().map(String::from);
        let usage = serde_json::from_value::<WireUsage>(v["usage"].clone()).map(Usage::from).unwrap_or_default();
        debug!(tokens = usage.total(), "llm chat done");
        Ok(ChatOutput { content, usage, finish_reason })
    }

    /// Streaming completion (SSE). The stream ends early with `Cancelled`
    /// when `cancel` fires; the concurrency permit is held until the stream drops.
    pub async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        opts: ChatOptions,
        cancel: CancellationToken,
    ) -> Result<impl Stream<Item = Result<StreamEvent, LlmError>> + Send + 'static, LlmError> {
        let permit = self.sem.clone().acquire_owned().await.map_err(|_| LlmError::Cancelled)?;
        let body = self.body(messages, &opts, true);
        let resp = tokio::select! {
            r = self.send(&body) => r?,
            _ = cancel.cancelled() => return Err(LlmError::Cancelled),
        };
        let mut bytes = resp.bytes_stream();

        Ok(async_stream::stream! {
            let _permit = permit;
            let mut buf = String::new();
            loop {
                let next = tokio::select! {
                    n = bytes.next() => n,
                    _ = cancel.cancelled() => { yield Err(LlmError::Cancelled); break; }
                };
                let Some(chunk) = next else { break };
                let chunk = match chunk {
                    Ok(c) => c,
                    Err(e) => { yield Err(LlmError::Transport(e.to_string())); break; }
                };
                buf.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(pos) = buf.find('\n') {
                    let line: String = buf.drain(..=pos).collect();
                    let line = line.trim();
                    let Some(data) = line.strip_prefix("data:") else { continue };
                    let data = data.trim();
                    if data == "[DONE]" { return; }
                    let v: Value = match serde_json::from_str(data) {
                        Ok(v) => v,
                        Err(e) => { warn!(error = %e, "skip malformed SSE line"); continue; }
                    };
                    if let Some(delta) = v["choices"][0]["delta"]["content"].as_str() {
                        if !delta.is_empty() { yield Ok(StreamEvent::Delta(delta.to_string())); }
                    }
                    if let Some(fr) = v["choices"][0]["finish_reason"].as_str() {
                        yield Ok(StreamEvent::Finish(fr.to_string()));
                    }
                    if v["usage"].is_object() {
                        if let Ok(u) = serde_json::from_value::<WireUsage>(v["usage"].clone()) {
                            yield Ok(StreamEvent::Usage(u.into()));
                        }
                    }
                }
            }
        })
    }
}
