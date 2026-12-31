use crate::{
    AiError, AiEvent, CompletionRequest, Message, ModelInfo, Provider, ToolCall, Usage,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Clone)]
pub struct OpenAiProvider {
    pub base_url: String,
    pub api_key: Option<String>,
    client: reqwest::Client,
}

impl std::fmt::Debug for OpenAiProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiProvider")
            .field("base_url", &self.base_url)
            .finish()
    }
}

impl OpenAiProvider {
    pub fn new(base_url: impl Into<String>, api_key: Option<String>) -> Self {
        let mut base = base_url.into();
        while base.ends_with('/') {
            base.pop();
        }
        Self {
            base_url: base,
            api_key,
            client: reqwest::Client::new(),
        }
    }

    /// Default provider (provider settings are configured via `/connect`).
    pub fn from_env() -> Self {
        Self::new("https://api.openai.com/v1", None)
    }

    fn chat_request(&self, req: &CompletionRequest) -> Value {
        let mut messages: Vec<Value> = Vec::new();
        if let Some(sys) = &req.system {
            if !sys.is_empty() {
                messages.push(json!({"role": "system", "content": sys}));
            }
        }
        for m in &req.messages {
            match m {
                Message::User { content, images } => {
                    if images.is_empty() {
                        messages.push(json!({"role": "user", "content": content}));
                    } else {
                        let mut parts: Vec<Value> = Vec::new();
                        if !content.is_empty() {
                            parts.push(json!({"type": "text", "text": content}));
                        }
                        for img in images {
                            parts.push(json!({
                                "type": "image_url",
                                "image_url": {
                                    "url": format!("data:{};base64,{}", img.mime, img.base64)
                                }
                            }));
                        }
                        messages.push(json!({"role": "user", "content": parts}));
                    }
                }
                Message::Assistant {
                    content,
                    tool_calls,
                } => {
                    let calls: Vec<Value> = tool_calls
                        .iter()
                        .map(|c| {
                            json!({
                                "id": c.id,
                                "type": "function",
                                "function": {
                                    "name": c.name,
                                    "arguments": c.arguments.to_string(),
                                }
                            })
                        })
                        .collect();
                    let mut v = json!({"role": "assistant", "content": content});
                    if !calls.is_empty() {
                        v["tool_calls"] = Value::Array(calls);
                    }
                    messages.push(v);
                }
                Message::Tool {
                    tool_call_id,
                    name,
                    content,
                    ..
                } => {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": tool_call_id,
                        "name": name,
                        "content": content,
                    }));
                }
            }
        }
        let mut body = json!({
            "model": req.model,
            "messages": messages,
            "stream": true,
            // Without this, OpenAI-compatible servers omit `usage` from
            // streamed responses and token counts stay zero forever.
            "stream_options": {"include_usage": true},
        });
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters,
                        }
                    })
                })
                .collect();
            body["tools"] = Value::Array(tools);
        }
        if let Some(t) = req.temperature {
            body["temperature"] = json!(t);
        }
        if let Some(m) = req.max_tokens {
            body["max_tokens"] = json!(m);
        }
        body
    }
}

#[async_trait::async_trait]
impl Provider for OpenAiProvider {
    async fn stream(
        &self,
        req: CompletionRequest,
    ) -> Result<UnboundedReceiver<AiEvent>, AiError> {
        let url = format!("{}/chat/completions", self.base_url);
        let body = self.chat_request(&req);
        let mut builder = self.client.post(&url).json(&body);
        if let Some(key) = &self.api_key {
            builder = builder.bearer_auth(key);
        }
        let resp = builder
            .send()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AiError::Provider(format!("{status}: {text}")));
        }
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut stream = resp.bytes_stream();
            let mut buf = String::new();
            let mut calls: BTreeMap<usize, PendingCall> = BTreeMap::new();
            let mut usage = Usage::default();
            let mut stop_reason = "stop".to_string();
            let mut saw_done = false;
            'outer: while let Some(chunk) = stream.next().await {
                match chunk {
                    Ok(bytes) => buf.push_str(&String::from_utf8_lossy(&bytes)),
                    Err(e) => {
                        let _ = tx.send(AiEvent::Error(e.to_string()));
                        return;
                    }
                }
                while let Some(pos) = buf.find('\n') {
                    let line = buf[..pos].trim_end_matches('\r').to_string();
                    buf.drain(..=pos);
                    let Some(data) = line.strip_prefix("data:") else {
                        continue;
                    };
                    let data = data.trim();
                    if data.is_empty() {
                        continue;
                    }
                    if data == "[DONE]" {
                        saw_done = true;
                        break 'outer;
                    }
                    let Ok(v) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };
                    if let Some(err) = v.get("error") {
                        let msg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("provider error");
                        let _ = tx.send(AiEvent::Error(msg.to_string()));
                        return;
                    }
                    if let Some(u) = v.get("usage").and_then(Value::as_object) {
                        usage.input_tokens = u
                            .get("prompt_tokens")
                            .and_then(Value::as_u64)
                            .or_else(|| u.get("input_tokens").and_then(Value::as_u64))
                            .unwrap_or(usage.input_tokens);
                        usage.output_tokens = u
                            .get("completion_tokens")
                            .and_then(Value::as_u64)
                            .or_else(|| u.get("output_tokens").and_then(Value::as_u64))
                            .unwrap_or(usage.output_tokens);
                    }
                    let Some(choice) = v.pointer("/choices/0") else {
                        continue;
                    };
                    if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                        stop_reason = reason.to_string();
                    }
                    let Some(delta) = choice.get("delta") else {
                        continue;
                    };
                    if let Some(text) = delta.get("content").and_then(Value::as_str) {
                        if !text.is_empty() {
                            let _ = tx.send(AiEvent::TextDelta(text.to_string()));
                        }
                    }
                    let thinking = delta
                        .get("reasoning_content")
                        .or_else(|| delta.get("reasoning"))
                        .and_then(Value::as_str);
                    if let Some(t) = thinking {
                        if !t.is_empty() {
                            let _ = tx.send(AiEvent::ThinkingDelta(t.to_string()));
                        }
                    }
                    if let Some(arr) = delta.get("tool_calls").and_then(Value::as_array) {
                        for tc in arr {
                            let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                            let entry = calls.entry(idx).or_default();
                            if let Some(id) = tc.get("id").and_then(Value::as_str) {
                                entry.id = id.to_string();
                            }
                            if let Some(func) = tc.get("function") {
                                if let Some(name) = func.get("name").and_then(Value::as_str) {
                                    entry.name.push_str(name);
                                }
                                if let Some(args) = func.get("arguments").and_then(Value::as_str) {
                                    entry.args.push_str(args);
                                }
                            }
                        }
                    }
                }
            }
            for (idx, call) in calls {
                let arguments = if call.args.trim().is_empty() {
                    Value::Object(Default::default())
                } else {
                    serde_json::from_str(&call.args).unwrap_or_else(|_| {
                        Value::String(call.args.clone())
                    })
                };
                let id = if call.id.is_empty() {
                    format!("call_{idx}")
                } else {
                    call.id
                };
                let _ = tx.send(AiEvent::ToolCall(ToolCall {
                    id,
                    name: call.name,
                    arguments,
                }));
            }
            let _ = saw_done;
            let _ = tx.send(AiEvent::Done { usage, stop_reason });
        });
        Ok(rx)
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        let url = format!("{}/models", self.base_url);
        let mut builder = self.client.get(&url);
        if let Some(key) = &self.api_key {
            builder = builder.bearer_auth(key);
        }
        let resp = builder
            .send()
            .await
            .map_err(|e| AiError::Http(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(AiError::Provider(format!("models: {}", resp.status())));
        }
        let v: Value = resp
            .json()
            .await
            .map_err(|e| AiError::Provider(e.to_string()))?;
        let mut out = Vec::new();
        if let Some(arr) = v.get("data").and_then(Value::as_array) {
            for m in arr {
                if let Some(id) = m.get("id").and_then(Value::as_str) {
                    out.push(ModelInfo { id: id.to_string() });
                }
            }
        }
        Ok(out)
    }
}

#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    args: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CompletionRequest, ImageAttachment, Message};

    #[test]
    fn user_images_become_content_parts() {
        let provider = OpenAiProvider::new("http://localhost/v1", None);
        let req = CompletionRequest {
            model: "m".into(),
            system: None,
            messages: vec![Message::user_with_images(
                "what is this?",
                vec![ImageAttachment { mime: "image/png".into(), base64: "AAAA".into() }],
            )],
            tools: vec![],
            temperature: None,
            max_tokens: None,
        };
        let body = provider.chat_request(&req);
        let parts = &body["messages"][0]["content"];
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[0]["text"], "what is this?");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,AAAA");

        let plain = CompletionRequest {
            model: "m".into(),
            system: None,
            messages: vec![Message::user("hi")],
            tools: vec![],
            temperature: None,
            max_tokens: None,
        };
        assert_eq!(provider.chat_request(&plain)["messages"][0]["content"], "hi");
    }
}
