//! The agent loop: model turn -> tool executions -> next turn, with parallel
//! tool execution (sequential override), steering/follow-up queues, abort,
//! and streamed events for the GUI.

use rambo_ai::{AiError, AiEvent, CompletionRequest, ImageAttachment, Message, Provider, ToolCall, ToolDef, Usage};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

#[async_trait::async_trait]
pub trait DiagnosticsProvider: Send + Sync {
    async fn diagnostics_for(&self, path: &Path) -> Option<String>;
    async fn definition(&self, _path: &Path, _line: u32, _col: u32) -> Option<String> { None }
    async fn references(&self, _path: &Path, _line: u32, _col: u32) -> Option<String> { None }
    async fn hover(&self, _path: &Path, _line: u32, _col: u32) -> Option<String> { None }
    async fn symbols(&self, _path: &Path) -> Option<String> { None }
    async fn rename_symbol(&self, _path: &Path, _line: u32, _col: u32, _new_name: &str) -> Option<String> { None }
    async fn code_actions(&self, _path: &Path, _line: u32, _col: u32, _apply: Option<u64>) -> Option<String> { None }
    async fn call_hierarchy(&self, _path: &Path, _line: u32, _col: u32, _direction: &str) -> Option<String> { None }
    async fn workspace_diagnostics(&self, _root: &Path) -> Option<String> { None }
}

#[async_trait::async_trait]
pub trait FormatterProvider: Send + Sync {
    /// Format a file in place. Returns Some(report) only when formatting fails.
    async fn format_file(&self, path: &Path) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct QuestionRequest {
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub multiple: bool,
    pub allow_custom: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestionAnswer {
    pub selected: Vec<String>,
    pub custom: Option<String>,
}

#[async_trait::async_trait]
pub trait QuestionProvider: Send + Sync {
    async fn ask(&self, request: QuestionRequest) -> Option<QuestionAnswer>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubagentMode {
    Explore,
    Plan,
    Build,
}

impl SubagentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SubagentMode::Explore => "explore",
            SubagentMode::Plan => "plan",
            SubagentMode::Build => "build",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubagentModel {
    Small,
    Balanced,
    Smart,
}

impl SubagentModel {
    pub fn as_str(self) -> &'static str {
        match self {
            SubagentModel::Small => "small",
            SubagentModel::Balanced => "balanced",
            SubagentModel::Smart => "smart",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SubagentRequest {
    /// Parent task tool call id, used to route live progress to its TUI entry.
    pub call_id: Option<String>,
    pub description: String,
    pub prompt: String,
    pub mode: SubagentMode,
    pub role: Option<SubagentModel>,
}

#[derive(Clone, Debug)]
pub struct SubagentOutcome {
    pub summary: String,
    pub files: Vec<String>,
    pub tool_calls: usize,
}

/// Live progress emitted by a delegated subagent while it runs.
#[derive(Clone, Debug)]
pub enum SubagentProgress {
    Started {
        description: String,
        mode: SubagentMode,
        role: SubagentModel,
        model: String,
    },
    Activity {
        detail: String,
    },
    Completed {
        ok: bool,
        detail: Option<String>,
    },
}

#[async_trait::async_trait]
pub trait SubagentRunner: Send + Sync {
    async fn run(&self, request: SubagentRequest) -> Result<SubagentOutcome, String>;
}

#[async_trait::async_trait]
pub trait VerifyProvider: Send + Sync {
    /// Returns None when verification passes / not configured, Some(report) on failure.
    async fn verify(&self, cwd: &Path) -> Option<String>;
}

fn default_rambo_home() -> PathBuf {
    if let Ok(h) = std::env::var("RAMBO_HOME") {
        if !h.is_empty() {
            return PathBuf::from(h);
        }
    }
    if let Ok(h) = std::env::var("HOME") {
        if !h.is_empty() {
            return PathBuf::from(h).join(".rambo");
        }
    }
    PathBuf::from("/tmp/.rambo")
}

#[derive(Clone)]
pub struct ToolContext {
    pub cwd: PathBuf,
    pub workspace: PathBuf,
    /// Rambo data home (~/.rambo): file-edit marks/locks live here.
    pub rambo_home: PathBuf,
    /// Directories prepended to PATH for agent commands (bundled bin).
    pub extra_bin: Vec<PathBuf>,
    /// Optional install-request hook: called with a missing tool name.
    pub request_install: Option<Arc<dyn Fn(String) + Send + Sync>>,
    /// Optional LSP diagnostics provider (auto-run after edits).
    pub diagnostics: Option<Arc<dyn DiagnosticsProvider>>,
    /// Optional formatter provider (auto-run after edits).
    pub formatter: Option<Arc<dyn FormatterProvider>>,
    /// Optional interactive question provider for structured decisions.
    pub question: Option<Arc<dyn QuestionProvider>>,
    /// Optional terminal manager for persistent PTY sessions.
    pub terminals: Option<Arc<dyn std::any::Any + Send + Sync>>,
    /// Optional delegated-subagent runner (backed by the host/provider).
    pub subagent: Option<Arc<dyn SubagentRunner>>,
    /// Call id of the tool currently executing (set per tool call by Agent).
    pub current_call_id: Option<String>,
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
            rambo_home: default_rambo_home(),
            cwd,
            extra_bin: Vec::new(),
            request_install: None,
            diagnostics: None,
            formatter: None,
            question: None,
            terminals: None,
            subagent: None,
            current_call_id: None,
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
    /// Live progress from a delegated subagent, routed by parent call id.
    Subagent { call_id: Option<String>, progress: SubagentProgress },
    InstallRequested { tool: String, command: String },
    TurnEnd { usage: Usage },
    /// A message that should be persisted to the session transcript.
    Message(Message),
    /// Context was compacted/elided; UI may show status.
    Compacted { before_tokens: usize, after_tokens: usize },
    /// Provider chain failed over to a backup model.
    ProviderFallback { from: String, to: String, error: String },
    /// Verification (tests/lint) failed before completion; agent will continue.
    VerifyFailed(String),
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
    /// Rough char/4 token budget before auto-compaction.
    pub compact_after_tokens: usize,
    /// Keep this many most-recent tool results intact; older ones are elided.
    pub keep_recent_tool_results: usize,
    /// Optional verify-on-stop hook (run tests/lint before finishing).
    pub verify: Option<Arc<dyn VerifyProvider>>,
    pub max_verify_rounds: usize,
    steering: VecDeque<String>,
    follow_up: VecDeque<String>,
    /// Subdirectories whose AGENTS.md was already injected into a tool
    /// result this run (nested project instructions, once per dir).
    injected_agents: HashSet<PathBuf>,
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
            compact_after_tokens: 48_000,
            keep_recent_tool_results: 8,
            verify: None,
            max_verify_rounds: 2,
            steering: VecDeque::new(),
            follow_up: VecDeque::new(),
            injected_agents: HashSet::new(),
        }
    }

    pub fn with_tools(mut self, tools: Vec<Arc<dyn Tool>>) -> Self {
        self.tools = tools;
        self
    }

    pub fn steer(&mut self, text: impl Into<String>) {
        self.steering.push_back(text.into());
    }

    /// Queue a follow-up: delivered as the next user turn only after the
    /// current run finishes (no steered mid-run injection).
    pub fn follow_up(&mut self, text: impl Into<String>) {
        self.follow_up.push_back(text.into());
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
        self.run_with_steering(user_input, ctx, tx, None).await
    }

    /// Like `run`, but drains steering messages from `steer_rx` between turns.
    pub async fn run_with_steering(
        &mut self,
        user_input: &str,
        ctx: &ToolContext,
        tx: Option<&UnboundedSender<AgentEvent>>,
        steer_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
    ) -> Result<String, AiError> {
        self.run_with_steering_and_followup(user_input, ctx, tx, steer_rx, None).await
    }

    /// Run a prompt with inline image attachments.
    pub async fn run_with_images(
        &mut self,
        user_input: &str,
        images: Vec<ImageAttachment>,
        ctx: &ToolContext,
        tx: Option<&UnboundedSender<AgentEvent>>,
    ) -> Result<String, AiError> {
        self.run_with_steering_and_followup_images(user_input, images, ctx, tx, None, None)
            .await
    }

    /// Steering messages inject between turns; follow-up messages are
    /// held until the run would finish, then start the next turn.
    pub async fn run_with_steering_and_followup(
        &mut self,
        user_input: &str,
        ctx: &ToolContext,
        tx: Option<&UnboundedSender<AgentEvent>>,
        steer_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
        follow_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
    ) -> Result<String, AiError> {
        self.run_with_steering_and_followup_images(
            user_input,
            Vec::new(),
            ctx,
            tx,
            steer_rx,
            follow_rx,
        )
        .await
    }

    pub async fn run_with_steering_and_followup_images(
        &mut self,
        user_input: &str,
        images: Vec<ImageAttachment>,
        ctx: &ToolContext,
        tx: Option<&UnboundedSender<AgentEvent>>,
        mut steer_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
        mut follow_rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>,
    ) -> Result<String, AiError> {
        let user = Message::user_with_images(user_input, images);
        self.messages.push(user.clone());
        Self::emit(tx, AgentEvent::Message(user));
        let mut final_text = String::new();
        let mut verify_rounds: usize = 0;
        for _round in 0..self.max_turns {
            self.drain_steering(&mut steer_rx);
            self.maybe_compact(tx);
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
                    AiEvent::Fallback { from, to, error } => {
                        Self::emit(tx, AgentEvent::ProviderFallback { from, to, error });
                    }
                    AiEvent::Error(e) => {
                        Self::emit(tx, AgentEvent::Error(e.clone()));
                        return Err(AiError::Provider(e));
                    }
                }
            }
            Self::emit(tx, AgentEvent::TurnEnd { usage: usage.clone() });
            let assistant = Message::Assistant {
                content: text.clone(),
                tool_calls: calls.clone(),
            };
            self.messages.push(assistant.clone());
            Self::emit(tx, AgentEvent::Message(assistant));
            final_text = text;
            if calls.is_empty() {
                self.drain_steering(&mut steer_rx);
                if let Some(next) = self.steering.pop_front() {
                    let m = Message::user(next);
                    self.messages.push(m.clone());
                    Self::emit(tx, AgentEvent::Message(m));
                    continue;
                }
                if verify_rounds < self.max_verify_rounds {
                    if let Some(verifier) = &self.verify {
                        if let Some(report) = verifier.verify(&ctx.cwd).await {
                            verify_rounds += 1;
                            Self::emit(tx, AgentEvent::VerifyFailed(report.clone()));
                            let m = Message::user(format!(
                                "Verification failed before completion (attempt {verify_rounds}/{}). Fix the issues, then finish.

{}",
                                self.max_verify_rounds, report
                            ));
                            self.messages.push(m.clone());
                            Self::emit(tx, AgentEvent::Message(m));
                            continue;
                        }
                    }
                }
                if let Some(rx) = &mut follow_rx {
                    while let Ok(msg) = rx.try_recv() {
                        self.follow_up.push_back(msg);
                    }
                }
                if let Some(next) = self.follow_up.pop_front() {
                    let m = Message::user(next);
                    self.messages.push(m.clone());
                    Self::emit(tx, AgentEvent::Message(m));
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
            for (c, mut res) in results {
                let hint = self.nested_agents_hint(&c.arguments, ctx);
                if !hint.is_empty() {
                    res.content.push_str(&hint);
                }
                let tool_msg = Message::Tool {
                    tool_call_id: c.id.clone(),
                    name: c.name.clone(),
                    content: res.content,
                    is_error: res.is_error,
                };
                self.messages.push(tool_msg.clone());
                Self::emit(tx, AgentEvent::Message(tool_msg));
            }
            self.drain_steering(&mut steer_rx);
            if let Some(next) = self.steering.pop_front() {
                let m = Message::user(next);
                self.messages.push(m.clone());
                Self::emit(tx, AgentEvent::Message(m));
            }
        }
        Self::emit(tx, AgentEvent::Done {
            final_text: final_text.clone(),
        });
        Ok(final_text)
    }
}

impl Agent {
    /// AGENTS.md files in subdirectories between the project root and a
    /// tool call's path, injected into the tool result once per dir per
    /// run (root-level files are already in the system prompt).
    fn nested_agents_hint(&mut self, args: &Value, ctx: &ToolContext) -> String {
        let Some(raw) = args.get("path").and_then(Value::as_str) else {
            return String::new();
        };
        let resolved = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            ctx.workspace.join(raw)
        };
        let mut dir_opt = if resolved.is_dir() {
            Some(resolved.clone())
        } else {
            resolved.parent().map(|p| p.to_path_buf())
        };
        let mut found: Vec<(PathBuf, String)> = Vec::new();
        while let Some(dir) = dir_opt {
            if dir == ctx.workspace || !dir.starts_with(&ctx.workspace) {
                break;
            }
            if !self.injected_agents.contains(&dir) {
                self.injected_agents.insert(dir.clone());
                if let Ok(text) = std::fs::read_to_string(dir.join("AGENTS.md")) {
                    let text = text.trim();
                    if !text.is_empty() {
                        found.push((dir.join("AGENTS.md"), text.chars().take(8000).collect()));
                    }
                }
            }
            dir_opt = dir.parent().map(|p| p.to_path_buf());
        }
        found.reverse();
        let mut hint = String::new();
        for (p, text) in found {
            hint.push_str(&format!("\n\n[AGENTS.md: {}]\n{}", p.display(), text));
        }
        hint
    }

    fn drain_steering(&mut self, rx: &mut Option<tokio::sync::mpsc::UnboundedReceiver<String>>) {
        if let Some(rx) = rx {
            while let Ok(text) = rx.try_recv() {
                let text = text.trim().to_string();
                if !text.is_empty() {
                    self.steering.push_back(text);
                }
            }
        }
    }

    fn maybe_compact(&mut self, tx: Option<&UnboundedSender<AgentEvent>>) {
        let before = estimate_tokens(&self.messages);
        if before < self.compact_after_tokens {
            // Rolling hygiene: keep old tool outputs bounded. This happens
            // every turn as results age out, so it is silent — only a
            // threshold compaction is a transcript event worth reporting.
            elide_tool_results(&mut self.messages, self.keep_recent_tool_results);
            return;
        }
        let after = compact_messages(&mut self.messages, self.keep_recent_tool_results);
        if after < before {
            Self::emit(tx, AgentEvent::Compacted { before_tokens: before, after_tokens: after });
        }
    }
}

/// Rough token estimator (~4 chars/token).
pub fn estimate_tokens(messages: &[Message]) -> usize {
    let chars: usize = messages.iter().map(message_chars).sum();
    (chars / 4).max(1)
}

fn message_chars(m: &Message) -> usize {
    match m {
        Message::User { content, images } => content.len() + images.len() * 4000,
        Message::Assistant { content, tool_calls } => {
            content.len() + tool_calls.iter().map(|c| c.name.len() + c.arguments.to_string().len() + c.id.len()).sum::<usize>()
        }
        Message::Tool { content, name, tool_call_id, .. } => content.len() + name.len() + tool_call_id.len(),
    }
}

/// Replace old tool results with a short stub, keeping the most recent `keep_last`.
/// Returns number of messages elided.
pub fn elide_tool_results(messages: &mut [Message], keep_last: usize) -> usize {
    let tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| matches!(m, Message::Tool { .. }).then_some(i))
        .collect();
    if tool_indices.len() <= keep_last {
        return 0;
    }
    let cut = tool_indices.len() - keep_last;
    let mut n = 0;
    for &idx in &tool_indices[..cut] {
        if let Message::Tool { content, name, .. } = &mut messages[idx] {
            if content.starts_with("[elided:") { continue; }
            let chars = content.len();
            *content = format!("[elided: {name} output, {chars} chars — re-run tool if needed]");
            n += 1;
        }
    }
    n
}

/// Deterministic compaction: summarize old messages, keep recent window intact.
/// Preserves tool-call/result pairing by cutting only at user-message boundaries.
pub fn compact_messages(messages: &mut Vec<Message>, keep_recent_tools: usize) -> usize {
    elide_tool_results(messages.as_mut_slice(), keep_recent_tools);
    let before = estimate_tokens(messages);
    if messages.len() <= 10 || before < 20_000 {
        return before;
    }
    // Keep the last 8 messages, but never split an assistant(tool_calls) from its tool results.
    let mut keep_from = messages.len().saturating_sub(8);
    while keep_from > 0 {
        match &messages[keep_from] {
            Message::Tool { .. } => keep_from -= 1,
            Message::Assistant { tool_calls, .. } if !tool_calls.is_empty() => keep_from -= 1,
            _ => break,
        }
    }
    if keep_from < 4 {
        return before;
    }
    let mut summary = String::from("[Compacted earlier conversation]\n");
    for m in &messages[..keep_from] {
        match m {
            Message::User { content, images } => {
                summary.push_str("- user: ");
                summary.push_str(&truncate_for_summary(content, 180));
                if !images.is_empty() {
                    summary.push_str(&format!(" [{} image{}]", images.len(), if images.len() == 1 { "" } else { "s" }));
                }
                summary.push('\n');
            }
            Message::Assistant { content, tool_calls } => {
                if !content.trim().is_empty() {
                    summary.push_str("- assistant: ");
                    summary.push_str(&truncate_for_summary(content, 180));
                    summary.push('\n');
                }
                if !tool_calls.is_empty() {
                    let names: Vec<_> = tool_calls.iter().map(|c| c.name.as_str()).collect();
                    summary.push_str("- tools called: ");
                    summary.push_str(&names.join(", "));
                    summary.push('\n');
                }
            }
            Message::Tool { name, is_error, .. } => {
                summary.push_str("- tool ");
                summary.push_str(name);
                summary.push_str(if *is_error { ": error\n" } else { ": ok\n" });
            }
        }
        if summary.len() > 6000 {
            summary.push_str("- ...\n");
            break;
        }
    }
    let mut new_msgs = Vec::with_capacity(1 + messages.len() - keep_from);
    new_msgs.push(Message::user(summary));
    new_msgs.extend(messages[keep_from..].iter().cloned());
    *messages = new_msgs;
    estimate_tokens(messages)
}

fn truncate_for_summary(s: &str, max: usize) -> String {
    let s = s.replace('\n', " ");
    if s.chars().count() <= max { return s; }
    let t: String = s.chars().take(max).collect();
    format!("{t}…")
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
    let mut call_ctx = ctx.clone();
    call_ctx.current_call_id = Some(call.id.clone());
    let res = match tools.iter().find(|t| t.def().name == call.name) {
        Some(tool) => tool.execute(&call.arguments, &call_ctx).await,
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

    #[test]
    fn elides_old_tool_results() {
        let mut msgs = vec![
            Message::user("u"),
            Message::Tool { tool_call_id: "1".into(), name: "bash".into(), content: "x".repeat(500), is_error: false },
            Message::Tool { tool_call_id: "2".into(), name: "bash".into(), content: "y".repeat(500), is_error: false },
            Message::Tool { tool_call_id: "3".into(), name: "bash".into(), content: "z".repeat(10), is_error: false },
        ];
        let n = elide_tool_results(&mut msgs, 1);
        assert_eq!(n, 2);
        match &msgs[1] { Message::Tool { content, .. } => assert!(content.starts_with("[elided:")), _ => panic!() }
        match &msgs[3] { Message::Tool { content, .. } => assert_eq!(content, "zzzzzzzzzz"), _ => panic!() }
    }

    #[test]
    fn elision_below_threshold_is_silent() {
        let provider = Arc::new(FakeProvider {
            script: std::sync::Mutex::new(VecDeque::new()),
        });
        let mut agent = Agent::new(provider, "mock", "sys");
        agent.keep_recent_tool_results = 1;
        agent.messages = vec![
            Message::user("u"),
            Message::Tool { tool_call_id: "1".into(), name: "bash".into(), content: "x".repeat(2000), is_error: false },
            Message::Tool { tool_call_id: "2".into(), name: "bash".into(), content: "y".repeat(2000), is_error: false },
            Message::Tool { tool_call_id: "3".into(), name: "bash".into(), content: "z".repeat(10), is_error: false },
        ];
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        agent.maybe_compact(Some(&tx));
        assert!(matches!(&agent.messages[1], Message::Tool { content, .. } if content.starts_with("[elided:")));
        assert!(rx.try_recv().is_err(), "rolling elision must not emit a Compacted notice");
    }

    #[test]
    fn threshold_compaction_emits_positive_counts() {
        let provider = Arc::new(FakeProvider {
            script: std::sync::Mutex::new(VecDeque::new()),
        });
        let mut agent = Agent::new(provider, "mock", "sys");
        agent.compact_after_tokens = 100;
        let mut msgs = Vec::new();
        for i in 0..14 {
            if i % 2 == 0 {
                msgs.push(Message::user(format!("user {i} {}", "a".repeat(6000))));
            } else {
                msgs.push(Message::Assistant { content: format!("assistant {i} {}", "b".repeat(6000)), tool_calls: vec![] });
            }
        }
        agent.messages = msgs;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        agent.maybe_compact(Some(&tx));
        match rx.try_recv().unwrap() {
            AgentEvent::Compacted { before_tokens, after_tokens } => {
                assert!(before_tokens > 0);
                assert!(after_tokens < before_tokens);
            }
            other => panic!("expected Compacted, got {other:?}"),
        }
    }

    struct VerifyFailOnce(std::sync::atomic::AtomicBool);
    #[async_trait::async_trait]
    impl VerifyProvider for VerifyFailOnce {
        async fn verify(&self, _cwd: &std::path::Path) -> Option<String> {
            if !self.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
                Some("tests failed".into())
            } else { None }
        }
    }

    #[tokio::test]
    async fn verify_on_stop_loops_back() {
        let provider = Arc::new(FakeProvider {
            script: std::sync::Mutex::new(VecDeque::from(vec![
                vec![
                    AiEvent::TextDelta("first".into()),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
                ],
                vec![
                    AiEvent::TextDelta("fixed".into()),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
                ],
            ])),
        });
        let mut agent = Agent::new(provider, "mock", "sys");
        agent.verify = Some(Arc::new(VerifyFailOnce(std::sync::atomic::AtomicBool::new(false))));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let out = agent.run("go", &ToolContext::new("/tmp"), Some(&tx)).await.unwrap();
        assert_eq!(out, "fixed");
        let mut saw_verify = false;
        while let Ok(ev) = rx.try_recv() { if matches!(ev, AgentEvent::VerifyFailed(_)) { saw_verify = true; } }
        assert!(saw_verify);
    }

    #[tokio::test]
    async fn followup_runs_after_current_run_finishes() {
        let provider = Arc::new(FakeProvider {
            script: std::sync::Mutex::new(VecDeque::from(vec![
                vec![
                    AiEvent::TextDelta("first".into()),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
                ],
                vec![
                    AiEvent::TextDelta("second".into()),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
                ],
            ])),
        });
        let mut agent = Agent::new(provider, "mock", "sys");
        let (follow_tx, follow_rx) = tokio::sync::mpsc::unbounded_channel();
        follow_tx.send("again".into()).unwrap();
        let out = agent
            .run_with_steering_and_followup("go", &ToolContext::new("/tmp"), None, None, Some(follow_rx))
            .await
            .unwrap();
        assert_eq!(out, "second");
        match &agent.messages[2] {
            Message::User { content, .. } => assert_eq!(content, "again"),
            other => panic!("expected follow-up user message, got {other:?}"),
        }
        assert_eq!(agent.messages.len(), 4);
    }

    #[tokio::test]
    async fn nested_agents_md_injected_into_tool_result_once() {
        let base = std::env::temp_dir().join(format!("rambo-nested-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("sub/AGENTS.md"), "SUB_RULE_Z").unwrap();
        let provider = Arc::new(FakeProvider {
            script: std::sync::Mutex::new(VecDeque::from(vec![
                vec![
                    AiEvent::ToolCall(ToolCall {
                        id: "c1".into(),
                        name: "echo".into(),
                        arguments: serde_json::json!({"path": "sub/file.txt", "text": "pong"}),
                    }),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "tool_calls".into() },
                ],
                vec![
                    AiEvent::TextDelta("done".into()),
                    AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
                ],
            ])),
        });
        let mut agent = Agent::new(provider, "mock", "sys").with_tools(vec![Arc::new(EchoTool)]);
        let out = agent.run("go", &ToolContext::new(&base), None).await.unwrap();
        assert_eq!(out, "done");
        let tool_content = agent.messages.iter().find_map(|m| match m {
            Message::Tool { content, .. } => Some(content.clone()),
            _ => None,
        });
        let content = tool_content.expect("tool result present");
        assert!(content.contains("SUB_RULE_Z"), "nested AGENTS.md not injected: {content}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
