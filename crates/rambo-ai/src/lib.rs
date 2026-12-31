//! Unified LLM types and providers. v1 implements the OpenAI-compatible wire
//! API (Chat Completions streaming with tool calls), which covers OpenAI,
//! Ollama, llama.cpp, vLLM, LM Studio, OpenRouter, Groq and most gateways.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Inline image attached to a user message (base64 payload, no data: prefix).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ImageAttachment {
    #[serde(default = "default_image_mime")]
    pub mime: String,
    pub base64: String,
}

fn default_image_mime() -> String {
    "image/png".into()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    User {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageAttachment>,
    },
    Assistant {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ToolCall>,
    },
    Tool {
        tool_call_id: String,
        name: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
}

impl Message {
    pub fn user(content: impl Into<String>) -> Self {
        Self::User { content: content.into(), images: Vec::new() }
    }
    pub fn user_with_images(content: impl Into<String>, images: Vec<ImageAttachment>) -> Self {
        Self::User { content: content.into(), images }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
}

#[derive(Clone, Debug)]
pub struct CompletionRequest {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDef>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AiEvent {
    TextDelta(String),
    ThinkingDelta(String),
    ToolCall(ToolCall),
    Done { usage: Usage, stop_reason: String },
    /// Priority chain failed over from one provider/model to the next.
    Fallback { from: String, to: String, error: String },
    Error(String),
}

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("http error: {0}")]
    Http(String),
    #[error("provider error: {0}")]
    Provider(String),
    #[error("config error: {0}")]
    Config(String),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
}

#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    /// Start a streaming completion. Events arrive on the returned receiver.
    async fn stream(
        &self,
        req: CompletionRequest,
    ) -> Result<UnboundedReceiver<AiEvent>, AiError>;
    /// Optional discovery of available models.
    async fn list_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        Ok(Vec::new())
    }
}

impl fmt::Display for ToolCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}({})", self.name, self.arguments)
    }
}

pub mod fallback;
pub mod openai;
pub use fallback::{ChainEntry, FallbackProvider};
pub use openai::OpenAiProvider;

#[cfg(test)]
mod tests;
