use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Sentinel — OpenAI-compatible streaming client (SSE).
/// Speaks the OpenAI chat-completions wire format with tool calling.

pub const DEFAULT_MODEL: &str = "glm-5.3-flash-uncensored";
pub const DEFAULT_API_URL: &str = "https://api.routeway.ai/v1/chat/completions";
pub const DEFAULT_REASONING_EFFORT: &str = "medium";

pub fn resolve_reasoning_effort() -> String {
    let cfg = crate::config::read_config();
    match cfg
        .get("reasoning_effort")
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_REASONING_EFFORT)
        .trim()
        .to_lowercase()
        .as_str()
    {
        "low" => "low".into(),
        "high" => "high".into(),
        _ => "medium".into(),
    }
}

/// Resolve API key from config.json first, then environment variables.
pub fn resolve_api_key() -> String {
    let cfg = crate::config::read_config();
    if let Some(k) = cfg.get("api_key").and_then(|k| k.as_str()) {
        if !k.trim().is_empty() {
            return k.trim().to_string();
        }
    }
    for var in ["SENTINEL_API_KEY", "ROUTEWAY_API_KEY", "OPENROUTER_API_KEY", "OPENAI_API_KEY"] {
        if let Ok(k) = std::env::var(var) {
            if !k.trim().is_empty() {
                return k.trim().to_string();
            }
        }
    }
    String::new()
}

pub fn resolve_model() -> String {
    let cfg = crate::config::read_config();
    cfg.get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_MODEL)
        .to_string()
}

pub fn resolve_api_url() -> String {
    let cfg = crate::config::read_config();
    cfg.get("api_url")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_API_URL)
        .to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCallEnvelope>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: "system".into(), content: Some(Value::String(content.into())), tool_calls: None, tool_call_id: None, name: None }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: "user".into(), content: Some(Value::String(content.into())), tool_calls: None, tool_call_id: None, name: None }
    }
    pub fn assistant(content: Option<String>, tool_calls: Option<Vec<ToolCallEnvelope>>) -> Self {
        Self {
            role: "assistant".into(),
            content: content.map(Value::String),
            tool_calls,
            tool_call_id: None,
            name: None,
        }
    }
    pub fn tool_result(tool_call_id: impl Into<String>, result: impl Into<String>) -> Self {
        Self {
            role: "tool".into(),
            content: Some(Value::String(result.into())),
            tool_calls: None,
            tool_call_id: Some(tool_call_id.into()),
            name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallEnvelope {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ToolCallFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallFunction {
    pub name: String,
    pub arguments: String,
}

/// Tool definition passed to the LLM API (OpenAI JSON-schema style).
#[derive(Debug, Clone, Serialize)]
pub struct ToolDef {
    #[serde(rename = "type")]
    pub kind: String,
    pub function: ToolFunctionDef,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolFunctionDef {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct Request {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolDef>,
}

/// One streamed delta, normalized.
#[derive(Debug, Clone)]
pub enum StreamDelta {
    Reasoning(String),
    Content(String),
    ToolCallDelta { index: usize, id: Option<String>, name: Option<String>, args_fragment: String },
    #[allow(dead_code)]
    FinishReason(String),
    #[allow(dead_code)]
    Usage { prompt_tokens: u64, completion_tokens: u64, total_tokens: u64 },
}

/// Errors surfaced to the agent loop (so the model can see and retry).
#[derive(Debug)]
pub enum ApiError {
    Http(String),
    Stream(String),
    Parse(String),
    Cancelled(Vec<StreamDelta>),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Http(s) => write!(f, "HTTP error: {s}"),
            ApiError::Stream(s) => write!(f, "Stream error: {s}"),
            ApiError::Parse(s) => write!(f, "Parse error: {s}"),
            ApiError::Cancelled(_) => write!(f, "Cancelled by user"),
        }
    }
}

pub struct LlmClient {
    http: reqwest::Client,
    api_key: String,
    api_url: String,
    model: String,
    reasoning_effort: String,
}

#[derive(Deserialize)]
struct SseChunk {
    #[serde(default)]
    choices: Vec<SseChoice>,
    #[serde(default)]
    usage: Option<SseUsage>,
}

#[derive(Deserialize)]
struct SseChoice {
    #[serde(default)]
    delta: SseDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct SseDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<SseToolCall>>,
}

#[derive(Deserialize)]
struct SseToolCall {
    #[serde(default)]
    index: usize,
    #[serde(default)]
    id: Option<String>,
    function: SseToolFn,
}

#[derive(Deserialize)]
struct SseToolFn {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct SseUsage {
    prompt_tokens: u64,
    completion_tokens: u64,
    total_tokens: u64,
}

impl LlmClient {
    pub fn new(api_key: String) -> Self {
        Self {
            http: reqwest::Client::builder()
                .connect_timeout(std::time::Duration::from_secs(20))
                .timeout(std::time::Duration::from_secs(600))
                .tcp_keepalive(std::time::Duration::from_secs(30))
                // Short idle timeout keeps rapid consecutive turns fast while
                // avoiding stale keep-alive sockets closed during long tool runs.
                .pool_idle_timeout(std::time::Duration::from_secs(15))
                .build()
                .expect("reqwest client"),
            api_key,
            api_url: resolve_api_url(),
            model: resolve_model(),
            reasoning_effort: resolve_reasoning_effort(),
        }
    }

    /// Stream one completion. Returns normalized deltas in order.
    #[allow(dead_code)]
    pub async fn stream(&self, req: &Request) -> Result<Vec<StreamDelta>, ApiError> {
        let (_tx, rx) = tokio::sync::watch::channel(false);
        self.stream_cancellable(req, rx, false, |_| {}).await
    }

    /// Stream one completion with immediate cancellation and live per-delta callback.
    /// Resilient against upstream HTTP/1.1 chunked-encoding premature EOFs.
    pub async fn stream_cancellable<F>(
        &self,
        req: &Request,
        mut cancel: tokio::sync::watch::Receiver<bool>,
        force_close_conn: bool,
        mut on_delta: F,
    ) -> Result<Vec<StreamDelta>, ApiError>
    where
        F: FnMut(&StreamDelta),
    {
        if *cancel.borrow() {
            return Err(ApiError::Cancelled(Vec::new()));
        }

        let mut body = serde_json::json!({
            "model": self.model,
            "messages": req.messages,
            "stream": true,
            "stream_options": { "include_usage": true },
            "reasoning_effort": self.reasoning_effort,
        });
        if !req.tools.is_empty() {
            body["tools"] = serde_json::to_value(&req.tools).map_err(|e| ApiError::Parse(e.to_string()))?;
        }

        let mut builder = self
            .http
            .post(&self.api_url)
            .header("Authorization", format!("Bearer {}", self.api_key));
        if force_close_conn {
            builder = builder.header("Connection", "close");
        }
        let send_fut = builder.json(&body).send();

        let resp = tokio::select! {
            biased;
            _ = wait_cancelled(&mut cancel) => return Err(ApiError::Cancelled(Vec::new())),
            res = send_fut => res.map_err(|e| ApiError::Http(format_reqwest_err(&e)))?,
        };

        let status = resp.status();
        if !status.is_success() {
            let txt = tokio::select! {
                biased;
                _ = wait_cancelled(&mut cancel) => return Err(ApiError::Cancelled(Vec::new())),
                t = resp.text() => t.unwrap_or_default(),
            };
            return Err(ApiError::Http(format!("{} {}", status.as_u16(), truncate(&txt, 2000))));
        }

        let mut deltas = Vec::new();
        let mut saw_finish = false;
        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        use futures_util::StreamExt;

        loop {
            let next_chunk = tokio::select! {
                biased;
                _ = wait_cancelled(&mut cancel) => return Err(ApiError::Cancelled(deltas)),
                c = stream.next() => c,
            };
            let Some(chunk) = next_chunk else {
                break;
            };
            let bytes = match chunk {
                Ok(b) => b,
                Err(e) => {
                    let msg = format_reqwest_err(&e);
                    // Many OpenAI-compatible gateways drop the TCP connection right
                    // after emitting finish_reason without sending the final chunked
                    // 0\r\n\r\n terminator ("unexpected EOF during chunk size line").
                    if saw_finish {
                        return Ok(deltas);
                    }
                    return Err(ApiError::Stream(msg));
                }
            };
            let text_piece = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
            buf.push_str(&text_piece);
            // SSE frames separated by blank lines.
            while let Some(pos) = buf.find("\n\n") {
                let frame: String = buf.drain(..pos + 2).collect();
                for line in frame.lines() {
                    let line = line.trim();
                    if !line.starts_with("data:") {
                        continue;
                    }
                    let payload = line[5..].trim();
                    if payload == "[DONE]" {
                        return Ok(deltas);
                    }
                    let chunk: SseChunk = match serde_json::from_str(payload) {
                        Ok(c) => c,
                        Err(_) => continue,
                    };
                    if let Some(u) = chunk.usage {
                        let d = StreamDelta::Usage {
                            prompt_tokens: u.prompt_tokens,
                            completion_tokens: u.completion_tokens,
                            total_tokens: u.total_tokens,
                        };
                        on_delta(&d);
                        deltas.push(d);
                    }
                    for choice in chunk.choices {
                        if let Some(fr) = choice.finish_reason {
                            saw_finish = true;
                            let d = StreamDelta::FinishReason(fr);
                            on_delta(&d);
                            deltas.push(d);
                        }
                        if let Some(r) = choice.delta.reasoning_content.or(choice.delta.reasoning) {
                            if !r.is_empty() {
                                let d = StreamDelta::Reasoning(r);
                                on_delta(&d);
                                deltas.push(d);
                            }
                        }
                        if let Some(c) = choice.delta.content {
                            if !c.is_empty() {
                                let d = StreamDelta::Content(c);
                                on_delta(&d);
                                deltas.push(d);
                            }
                        }
                        if let Some(tcs) = choice.delta.tool_calls {
                            for tc in tcs {
                                let d = StreamDelta::ToolCallDelta {
                                    index: tc.index,
                                    id: tc.id,
                                    name: tc.function.name,
                                    args_fragment: tc.function.arguments.unwrap_or_default(),
                                };
                                on_delta(&d);
                                deltas.push(d);
                            }
                        }
                    }
                }
            }
        }
        Ok(deltas)
    }
}

pub async fn wait_cancelled(cancel: &mut tokio::sync::watch::Receiver<bool>) {
    if *cancel.borrow() {
        return;
    }
    while cancel.changed().await.is_ok() {
        if *cancel.borrow() {
            return;
        }
    }
    // Sender dropped — treat as cancelled.
}

fn format_reqwest_err(e: &reqwest::Error) -> String {
    use std::error::Error;
    let mut parts = vec![e.to_string()];
    let mut cur = e.source();
    while let Some(src) = cur {
        parts.push(src.to_string());
        cur = src.source();
    }
    parts.join(" → ")
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let head: String = s.chars().take(n).collect();
        format!("{head}…[truncated]")
    }
}

/// Assemble streamed tool-call deltas into full envelopes.
pub fn assemble_tool_calls(deltas: &[StreamDelta]) -> Vec<ToolCallEnvelope> {
    // keyed by index
    let mut order: Vec<usize> = Vec::new();
    let mut ids: std::collections::HashMap<usize, String> = Default::default();
    let mut names: std::collections::HashMap<usize, String> = Default::default();
    let mut args: std::collections::HashMap<usize, String> = Default::default();

    for d in deltas {
        if let StreamDelta::ToolCallDelta { index, id, name, args_fragment } = d {
            if !order.contains(index) {
                order.push(*index);
            }
            if let Some(i) = id {
                ids.entry(*index).or_insert_with(|| i.clone());
            }
            if let Some(n) = name {
                names.entry(*index).or_insert_with(|| n.clone());
            }
            args.entry(*index).or_default().push_str(args_fragment);
        }
    }
    order
        .into_iter()
        .filter_map(|i| {
            let name = names.get(&i)?.clone();
            let id = ids.get(&i).cloned().unwrap_or_else(|| format!("call_{i}"));
            Some(ToolCallEnvelope {
                id,
                kind: "function".into(),
                function: ToolCallFunction {
                    name,
                    arguments: args.get(&i).cloned().unwrap_or_else(|| "{}".into()),
                },
            })
        })
        .collect()
}

/// Extract plain content text from deltas.
pub fn assemble_content(deltas: &[StreamDelta]) -> String {
    deltas
        .iter()
        .filter_map(|d| match d {
            StreamDelta::Content(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// Extract reasoning/thinking text from deltas.
pub fn assemble_reasoning(deltas: &[StreamDelta]) -> String {
    deltas
        .iter()
        .filter_map(|d| match d {
            StreamDelta::Reasoning(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real API smoke test: minimal chat call via streaming.
    #[tokio::test]
    #[ignore] // run explicitly: cargo test -- --ignored
    async fn llm_live_chat() {
        let key = resolve_api_key();
        assert!(!key.is_empty(), "api key missing");
        let client = LlmClient::new(key);
        let req = Request {
            messages: vec![ChatMessage::system("Reply briefly."), ChatMessage::user("What is 1+1?")],
            tools: vec![],
        };
        let deltas = client.stream(&req).await.expect("stream failed");
        let text = assemble_content(&deltas);
        println!("model replied: {}", text);
        assert!(!text.is_empty());
    }
}
