//! Host-backed delegated subagents for the `task` tool.
//!
//! Each subagent gets a fresh agent context, a read-only/working tool subset
//! based on its mode, host-level permission rules, and a model selected by
//! the smart/balanced/small role router. Nested `task` and interactive
//! `question` tools are withheld.

use crate::config::{ModelRole, ResolvedModel, Settings};
use crate::{permissions, routing, Paths};
use rambo_agent::{
    Agent, SubagentMode, SubagentModel, SubagentOutcome, SubagentRequest, SubagentRunner, Tool,
    ToolContext, ToolResult,
};
use rambo_ai::{ChainEntry, FallbackProvider, Message, OpenAiProvider, Provider, ToolDef};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;

const READ_ONLY_TOOLS: &[&str] = &[
    "read",
    "grep",
    "glob",
    "ls",
    "repo_map",
    "lsp_diagnostics",
    "lsp_definition",
    "lsp_references",
    "lsp_hover",
    "lsp_symbols",
    "lsp_workspace_diagnostics",
    "lsp_call_hierarchy",
    "git_status",
    "git_diff",
    "git_log",
    "git_worktree_list",
    "pr_review",
    "web_fetch",
    "web_search",
    "list_tools",
    "system_info",
    "processes",
    "journal",
    "services",
    "network",
    "todo_read",
];

const MAX_CHILD_TURNS: usize = 20;
const MAX_KEY_FILES: usize = 25;

pub struct HostSubagentRunner {
    paths: Paths,
    settings: Settings,
    tools: Vec<Arc<dyn Tool>>,
    system_prompt: String,
    base_ctx: ToolContext,
    yes: bool,
}

impl HostSubagentRunner {
    pub(crate) fn new(
        paths: Paths,
        settings: Settings,
        tools: Vec<Arc<dyn Tool>>,
        system_prompt: String,
        base_ctx: ToolContext,
        yes: bool,
    ) -> Self {
        Self {
            paths,
            settings,
            tools,
            system_prompt,
            base_ctx,
            yes,
        }
    }

    fn child_ctx(&self) -> ToolContext {
        let mut ctx = self.base_ctx.clone();
        ctx.question = None;
        ctx.subagent = None;
        ctx
    }

    fn tools_for(&self, mode: SubagentMode) -> Vec<Arc<dyn Tool>> {
        let rules = self.settings.permissions.clone();
        self.tools
            .iter()
            .filter(|t| tool_allowed(&t.def().name, mode))
            .map(|inner| {
                Arc::new(SubagentPermTool {
                    inner: inner.clone(),
                    rules: rules.clone(),
                    yes: self.yes,
                }) as Arc<dyn Tool>
            })
            .collect()
    }
}

#[async_trait::async_trait]
impl SubagentRunner for HostSubagentRunner {
    async fn run(&self, request: SubagentRequest) -> Result<SubagentOutcome, String> {
        let prompt = request.prompt.trim();
        if prompt.is_empty() {
            return Err("empty subagent prompt".into());
        }
        let mode = request.mode;
        let role = match request.role {
            Some(SubagentModel::Small) => ModelRole::Small,
            Some(SubagentModel::Balanced) => ModelRole::Balanced,
            Some(SubagentModel::Smart) => ModelRole::Smart,
            None => routing::select_role(prompt, Some(mode.as_str())),
        };
        let resolved = self
            .settings
            .resolved_for_role(role, &self.paths)
            .ok_or_else(|| "no model selected; run /model to choose one".to_string())?;
        let provider = provider_for_resolved(&self.settings, &self.paths, &resolved);
        let system = format!(
            "{}\n\n## Delegated subagent\nMode: {}\n{}\n\nSubagent rules:\n- You are working for a parent agent; complete the task independently.\n- Do not delegate further and do not ask the user questions.\n- Ignore the main-agent next-actions requirement; do not end with a numbered next-actions list.\n- Return a concise report with concrete evidence and key file paths.\n",
            self.system_prompt,
            mode.as_str(),
            mode_instructions(mode),
        );
        let tools = self.tools_for(mode);
        let mut agent = Agent::new(provider, resolved.model.clone(), system).with_tools(tools);
        if let Some(ctx_size) = resolved.context_size {
            agent.compact_after_tokens = ((ctx_size as usize * 3) / 5).max(4000);
        }
        agent.max_turns = MAX_CHILD_TURNS;
        let ctx = self.child_ctx();
        let summary = agent
            .run(prompt, &ctx, None)
            .await
            .map_err(|e| format!("provider error: {e}"))?;
        let tool_calls = agent
            .messages
            .iter()
            .map(|m| match m {
                Message::Assistant { tool_calls, .. } => tool_calls.len(),
                _ => 0,
            })
            .sum();
        let files = collect_key_files(&agent.messages);
        Ok(SubagentOutcome {
            summary,
            files,
            tool_calls,
        })
    }
}

fn mode_instructions(mode: SubagentMode) -> &'static str {
    match mode {
        SubagentMode::Explore => {
            "Read-only research mode. Inspect files and search the repository, then report findings. Editing and shell/execute tools are unavailable."
        }
        SubagentMode::Plan => {
            "Read-only planning mode. Inspect the codebase and return a concrete implementation plan, trade-offs, and key files. Editing and shell/execute tools are unavailable."
        }
        SubagentMode::Build => {
            "Implementation mode. Make the requested edits with the available tools, run focused checks when useful, and report what changed plus any remaining issues. The parent turn snapshots the project before work starts."
        }
    }
}

fn tool_allowed(name: &str, mode: SubagentMode) -> bool {
    if matches!(name, "task" | "question") {
        return false;
    }
    match mode {
        SubagentMode::Explore | SubagentMode::Plan => READ_ONLY_TOOLS.contains(&name),
        SubagentMode::Build => true,
    }
}

fn provider_for_resolved(settings: &Settings, paths: &Paths, resolved: &ResolvedModel) -> Arc<dyn Provider> {
    let selected = &resolved.provider;
    let mut entries = vec![ChainEntry {
        name: selected.name.clone(),
        model: resolved.model.clone(),
        provider: Arc::new(OpenAiProvider::new(
            selected.base_url.clone(),
            selected.api_key.clone(),
        )) as Arc<dyn Provider>,
    }];
    for p in settings.provider_chain(paths) {
        if p.base_url == selected.base_url && p.name == selected.name {
            continue;
        }
        entries.push(ChainEntry {
            name: p.name,
            model: p.model,
            provider: Arc::new(OpenAiProvider::new(p.base_url, p.api_key)) as Arc<dyn Provider>,
        });
    }
    Arc::new(FallbackProvider::new(entries)) as Arc<dyn Provider>
}

struct SubagentPermTool {
    inner: Arc<dyn Tool>,
    rules: Vec<permissions::PermissionRule>,
    yes: bool,
}

#[async_trait::async_trait]
impl Tool for SubagentPermTool {
    fn def(&self) -> ToolDef {
        self.inner.def()
    }

    fn sequential(&self) -> bool {
        self.inner.sequential()
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let name = self.inner.def().name;
        let (action, resource) = permissions::classify_tool(&name, args);
        match permissions::decide(&self.rules, &action, &resource) {
            permissions::Decision::Allow => self.inner.execute(args, ctx).await,
            permissions::Decision::Deny => ToolResult::err(format!("permission denied: {name}")),
            permissions::Decision::Ask => {
                if self.yes {
                    self.inner.execute(args, ctx).await
                } else {
                    ToolResult::err(format!(
                        "permission denied for subagent tool {name} ({action}: {resource}); adjust permission rules or run with --yes"
                    ))
                }
            }
        }
    }
}

fn collect_key_files(messages: &[Message]) -> Vec<String> {
    let mut files = BTreeSet::new();
    for message in messages {
        let Message::Assistant { tool_calls, .. } = message else {
            continue;
        };
        for call in tool_calls {
            match call.name.as_str() {
                "read" | "write" | "edit" | "lsp_rename_symbol" => {
                    if let Some(path) = call
                        .arguments
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                    {
                        files.insert(path.to_string());
                    }
                }
                "patch" => {
                    if let Some(patch) = call.arguments.get("patch").and_then(Value::as_str) {
                        collect_patch_files(patch, &mut files);
                    }
                }
                _ => {}
            }
            if files.len() >= MAX_KEY_FILES {
                break;
            }
        }
    }
    files.into_iter().take(MAX_KEY_FILES).collect()
}

fn collect_patch_files(patch: &str, files: &mut BTreeSet<String>) {
    for line in patch.lines() {
        let Some(rest) = line.strip_prefix("+++ ") else {
            continue;
        };
        let raw = rest.trim();
        if raw.is_empty() || raw == "/dev/null" {
            continue;
        }
        let path = raw
            .strip_prefix("b/")
            .or_else(|| raw.strip_prefix("B/"))
            .unwrap_or(raw);
        if !path.is_empty() {
            files.insert(path.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn filters_tools_by_mode() {
        for name in ["read", "grep", "git_diff", "lsp_references"] {
            assert!(tool_allowed(name, SubagentMode::Explore), "{name}");
            assert!(tool_allowed(name, SubagentMode::Plan), "{name}");
        }
        for name in ["write", "edit", "bash", "terminal", "execute", "install_tool"] {
            assert!(!tool_allowed(name, SubagentMode::Explore), "{name}");
            assert!(!tool_allowed(name, SubagentMode::Plan), "{name}");
            assert!(tool_allowed(name, SubagentMode::Build), "{name}");
        }
        for mode in [SubagentMode::Explore, SubagentMode::Plan, SubagentMode::Build] {
            assert!(!tool_allowed("task", mode));
            assert!(!tool_allowed("question", mode));
        }
    }

    #[test]
    fn collects_paths_from_file_tools_and_patches() {
        let messages = vec![
            Message::User { content: "go".into() },
            Message::Assistant {
                content: String::new(),
                tool_calls: vec![
                    rambo_ai::ToolCall {
                        id: "1".into(),
                        name: "read".into(),
                        arguments: json!({"path": "src/lib.rs"}),
                    },
                    rambo_ai::ToolCall {
                        id: "2".into(),
                        name: "patch".into(),
                        arguments: json!({"patch": "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n--- /dev/null\n+++ b/new.txt\n"}),
                    },
                ],
            },
        ];
        let files = collect_key_files(&messages);
        assert_eq!(files, vec!["a.txt", "new.txt", "src/lib.rs"]);
    }

    async fn read_http_request(sock: &mut tokio::net::TcpStream) -> String {
        let mut bytes = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match tokio::time::timeout(std::time::Duration::from_millis(500), sock.read(&mut buf)).await {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                Ok(Ok(n)) => {
                    bytes.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    if let Some(pos) = text.find("\r\n\r\n") {
                        let headers = &text[..pos];
                        if let Some(want) = headers.lines().find_map(|line| {
                            let lower = line.to_ascii_lowercase();
                            lower
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        }) {
                            if bytes.len() >= pos + 4 + want {
                                break;
                            }
                        } else if text.ends_with("0\r\n\r\n") {
                            break;
                        }
                    }
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[tokio::test]
    async fn explore_runner_calls_provider_with_readonly_tools() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let captured: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let captured_srv = captured.clone();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let req = read_http_request(&mut sock).await;
            *captured_srv.lock().unwrap() = Some(req);
            let body = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Found the answer.\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4}}\n\n",
                "data: [DONE]\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let mut settings = Settings::default();
        settings.model = "mock-model".into();
        settings.base_url = format!("http://{addr}/v1");
        let paths = Paths::with_root(std::env::temp_dir().join(format!(
            "rambo-subagent-{}",
            std::process::id()
        )));
        let project = std::env::temp_dir();
        let mut tools = rambo_tools::default_tools();
        tools.push(Arc::new(rambo_tools::task::TaskTool));
        let ctx = ToolContext::new(&project);
        let runner = HostSubagentRunner::new(
            paths,
            settings,
            tools,
            "BASE PROMPT".into(),
            ctx,
            false,
        );
        let outcome = runner
            .run(SubagentRequest {
                description: "inspect".into(),
                prompt: "Find the answer.".into(),
                mode: SubagentMode::Explore,
                role: None,
            })
            .await
            .unwrap();
        assert_eq!(outcome.summary, "Found the answer.");
        assert_eq!(outcome.tool_calls, 0);
        server.await.unwrap();

        let req = captured.lock().unwrap().clone().unwrap();
        assert!(req.contains("\"model\":\"mock-model\""), "{req}");
        assert!(req.contains("\"name\":\"read\""), "{req}");
        assert!(!req.contains("\"name\":\"write\""), "{req}");
        assert!(!req.contains("\"name\":\"bash\""), "{req}");
        assert!(!req.contains("\"name\":\"execute\""), "{req}");
        assert!(!req.contains("\"name\":\"task\""), "{req}");
        assert!(req.contains("Read-only research mode"), "{req}");
        assert!(req.contains("do not end with a numbered next-actions list"), "{req}");
    }
}
