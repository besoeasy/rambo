//! The agent loop: model turn -> tool executions -> next turn, with parallel
//! tool execution (sequential override), steering/follow-up queues, abort,
//! and streamed events for the GUI.

use rambo_ai::{AiError, AiEvent, CompletionRequest, Message, Provider, ToolCall, ToolDef, Usage};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone)]
pub struct ToolContext {
    pub cwd: PathBuf,
    pub workspace: PathBuf,
    /// Directories prepended to PATH for agent commands (bundled bin).
    pub extra_bin: Vec<PathBuf>,
    /// Optional install-request hook: called with a missing tool name.
    pub request_install: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

impl std::fmt::Debug for ToolContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolContext").field("cwd", &self.cwd).finish()
    }
}

impl ToolContext {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        let cwd = cwd.into();
        Self {
            workspace: cwd.clone(),
            cwd,
            extra_bin: Vec::new(),
            request_install: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct InstallRequest {
    pub tool: String,
    pub command: String,
}

#[derive(Clone, Debug, Default)]
pub struct ToolResult {
    pub content: String,
    pub is_error: bool,
    /// When set, the GUI shows `install.command`, pauses the run, and waits
    /// for the user to run it before resuming/rescanning tools.
    pub install: Option<InstallRequest>,
}

impl ToolResult {
    pub fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
            install: None,
        }
    }
    pub fn err(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
            install: None,
        }
    }
    pub fn install(tool: impl Into<String>, command: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
            install: Some(InstallRequest {
                tool: tool.into(),
                command: command.into(),
            }),
        }
    }
}

#[async_trait::async_trait]
pub trait Tool: Send + Sync {
    fn def(&self) -> ToolDef;
    fn sequential(&self) -> bool {
        false
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult;
}

#[derive(Clone, Debug)]
pub enum AgentEvent {
    TextDelta(String),
    ThinkingDelta(String),
    ToolStart { id: String, name: String, arguments: Value },
    ToolEnd { id: String, name: String, content: String, is_error: bool },
    InstallRequested { tool: String, command: String },
    TurnEnd { usage: Usage },
    Done { final_text: String },
    Error(String),
}

pub struct Agent {
    pub provider: Arc<dyn Provider>,
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    pub tools: Vec<Arc<dyn Tool>>,
    pub max_turns: usize,
    steering: VecDeque<String>,
}

impl Agent {
    pub fn new(provider: Arc<dyn Provider>, model: impl Into<String>, system: impl Into<String>) -> Self {
        Self {
            provider,
            model: model.into(),
            system: system.into(),
            messages: Vec::new(),
            tools: Vec::new(),
            max_turns: 50,
            steering: VecDeque::new(),
        }
    }

    pub fn with_tools(mut self, tools: Vec<Arc<dyn Tool>>) -> Self {
        self.tools = tools;
        self
    }

    pub fn steer(&mut self, text: impl Into<String>) {
        self.steering.push_back(text.into());
    }

    fn emit(tx: Option<&UnboundedSender<AgentEvent>>, ev: AgentEvent) {
        if let Some(tx) = tx {
            let _ = tx.send(ev);
        }
    }

    /// Run a user prompt through the tool loop, returning the final answer.
    pub async fn run(
        &mut self,
        user_input: &str,
        ctx: &ToolContext,
        tx: Option<&UnboundedSender<AgentEvent>>,
    ) -> Result<String, AiError> {
        self.messages.push(Message::User {
            content: user_input.to_string(),
        });
        let mut final_text = String::new();
        for _round in 0..self.max_turns {
            let req = CompletionRequest {
                model: self.model.clone(),
                system: Some(self.system.clone()),
                messages: self.messages.clone(),
                tools: self.tools.iter().map(|t| t.def()).collect(),
                temperature: None,
                max_tokens: None,
            };
            let mut rx = match self.provider.stream(req).await {
                Ok(rx) => rx,
                Err(e) => {
                    Self::emit(tx, AgentEvent::Error(e.to_string()));
                    return Err(e);
                }
            };
            let mut text = String::new();
            let mut calls: Vec<ToolCall> = Vec::new();
            let mut usage = Usage::default();
            while let Some(ev) = rx.recv().await {
                match ev {
                    AiEvent::TextDelta(t) => {
                        text.push_str(&t);
                        Self::emit(tx, AgentEvent::TextDelta(t));
                    }
                    AiEvent::ThinkingDelta(t) => Self::emit(tx, AgentEvent::ThinkingDelta(t)),
                    AiEvent::ToolCall(c) => calls.push(c),
                    AiEvent::Done { usage: u, .. } => usage = u,
                    AiEvent::Error(e) => {
                        Self::emit(tx, AgentEvent::Error(e.clone()));
                        return Err(AiError::Provider(e));
                    }
                }
            }
            Self::emit(tx, AgentEvent::TurnEnd { usage });
            self.messages.push(Message::Assistant {
                content: text.clone(),
                tool_calls: calls.clone(),
            });
            final_text = text;
            if calls.is_empty() {
                if let Some(next) = self.steering.pop_front() {
                    self.messages.push(Message::User { content: next });
                    continue;
                }
                break;
            }
            // Execute tools: parallel unless a called tool is sequential.
            let sequential = calls.iter().any(|c| {
                self.tools
                    .iter()
                    .find(|t| t.def().name == c.name)
                    .map(|t| t.sequential())
                    .unwrap_or(false)
            });
            let results: Vec<(ToolCall, ToolResult)> = if sequential {
                let mut v = Vec::new();
                for c in calls.clone() {
                    v.push(execute_one(&self.tools, &c, ctx, tx).await);
                }
                v
            } else {
                let futs: Vec<_> = calls
                    .iter()
                    .map(|c| execute_one(&self.tools, c, ctx, tx))
                    .collect();
                futures_util::future::join_all(futs).await
            };
            for (c, res) in results {
                self.messages.push(Message::Tool {
                    tool_call_id: c.id.clone(),
                    name: c.name.clone(),
                    content: res.content,
                    is_error: res.is_error,
                });
            }
            if let Some(next) = self.steering.pop_front() {
                self.messages.push(Message::User { content: next });
            }
        }
        Self::emit(tx, AgentEvent::Done {
            final_text: final_text.clone(),
        });
        Ok(final_text)
    }
}

async fn execute_one(
    tools: &[Arc<dyn Tool>],
    call: &ToolCall,
    ctx: &ToolContext,
    tx: Option<&UnboundedSender<AgentEvent>>,
) -> (ToolCall, ToolResult) {
    Agent::emit(
        tx,
        AgentEvent::ToolStart {
            id: call.id.clone(),
            name: call.name.clone(),
            arguments: call.arguments.clone(),
        },
    );
    let res = match tools.iter().find(|t| t.def().name == call.name) {
        Some(tool) => tool.execute(&call.arguments, ctx).await,
        None => ToolResult::err(format!("Tool not found: {}", call.name)),
    };
    Agent::emit(
        tx,
        AgentEvent::ToolEnd {
            id: call.id.clone(),
            name: call.name.clone(),
            content: res.content.clone(),
            is_error: res.is_error,
        },
    );
    if let Some(install) = &res.install {
        Agent::emit(
            tx,
            AgentEvent::InstallRequested {
                tool: install.tool.clone(),
                command: install.command.clone(),
            },
        );
    }
    (call.clone(), res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rambo_ai::AiEvent;

    struct FakeProvider {
        script: std::sync::Mutex<VecDeque<Vec<AiEvent>>>,
    }

    #[async_trait::async_trait]
    impl Provider for FakeProvider {
        async fn stream(
            &self,
            _req: CompletionRequest,
        ) -> Result<tokio::sync::mpsc::UnboundedReceiver<AiEvent>, AiError> {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            let events = self.script.lock().unwrap().pop_front().unwrap_or_default();
            for ev in events {
                let _ = tx.send(ev);
            }
            Ok(rx)
        }
    }

    struct EchoTool;

    #[async_trait::async_trait]
    impl Tool for EchoTool {
        fn def(&self) -> ToolDef {
            ToolDef {
                name: "echo".into(),
                description: "echo".into(),
                parameters: serde_json::json!({"type":"object"}),
            }
        }
        async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
            ToolResult::ok(args.get("text").and_then(Value::as_str).unwrap_or("").to_string())
        }
    }

    #[tokio::test]
    async fn loop_executes_tool_and_returns_final() {
        let provider = Arc::new(FakeProvider {
            script: std::sync::Mutex::new(VecDeque::from(vec![
                vec![
                    AiEvent::TextDelta("calling ".into()),
                    AiEvent::ToolCall(ToolCall {
                        id: "c1".into(),
                        name: "echo".into(),
                        arguments: serde_json::json!({"text": "pong"}),
                    }),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "tool_calls".into() },
                ],
                vec![
                    AiEvent::TextDelta("done: pong".into()),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
                ],
            ])),
        });
        let mut agent = Agent::new(provider, "mock", "sys").with_tools(vec![Arc::new(EchoTool)]);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let ctx = ToolContext::new("/tmp");
        let out = agent.run("go", &ctx, Some(&tx)).await.unwrap();
        assert_eq!(out, "done: pong");
        let mut saw_tool_end = false;
        while let Ok(ev) = rx.try_recv() {
            if let AgentEvent::ToolEnd { content, .. } = ev {
                saw_tool_end = content == "pong";
            }
        }
        assert!(saw_tool_end);
        assert_eq!(agent.messages.len(), 4);
    }
}
