//! Host-backed delegated subagents for the `task` tool.
//!
//! Each subagent gets a fresh agent context, a read-only/working tool subset
//! based on its mode, host-level permission rules, and a model selected by
//! the smart/balanced/small role router. Nested `task` and interactive
//! `question` tools are withheld.

use crate::config::{ModelRole, ResolvedModel, Settings};
use crate::{permissions, routing, Paths};
use rambo_agent::{
    Agent, AgentEvent, SubagentMode, SubagentModel, SubagentOutcome, SubagentProgress,
    SubagentRequest, SubagentRunner, Tool, ToolContext, ToolResult,
};
use rambo_ai::{ChainEntry, FallbackProvider, Message, OpenAiProvider, Provider, ToolDef};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

mod progress;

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
    progress: Option<UnboundedSender<AgentEvent>>,
}

impl HostSubagentRunner {
    pub(crate) fn new(
        paths: Paths,
        settings: Settings,
        tools: Vec<Arc<dyn Tool>>,
        system_prompt: String,
        base_ctx: ToolContext,
        yes: bool,
        progress: Option<UnboundedSender<AgentEvent>>,
    ) -> Self {
        Self {
            paths,
            settings,
            tools,
            system_prompt,
            base_ctx,
            yes,
            progress,
        }
    }

    fn child_ctx(&self) -> ToolContext {
        let mut ctx = self.base_ctx.clone();
        ctx.question = None;
        ctx.subagent = None;
        ctx.current_call_id = None;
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
        progress::emit(
            self.progress.as_ref(),
            &request.call_id,
            SubagentProgress::Started {
                description: request.description.clone(),
                mode,
                role: progress_role(role),
                model: resolved.model.clone(),
            },
        );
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
        let (child_tx, forward) = match self.progress.clone() {
            Some(tx) => {
                let (child_tx, child_rx) = tokio::sync::mpsc::unbounded_channel();
                let handle = tokio::spawn(progress::forward(request.call_id.clone(), child_rx, tx));
                (Some(child_tx), Some(handle))
            }
            None => (None, None),
        };
        let result = agent.run(prompt, &ctx, child_tx.as_ref()).await;
        drop(child_tx);
        if let Some(handle) = forward {
            let _ = handle.await;
        }
        let summary = match result {
            Ok(summary) => summary,
            Err(e) => {
                let message = e.to_string();
                progress::emit(
                    self.progress.as_ref(),
                    &request.call_id,
                    SubagentProgress::Completed {
                        ok: false,
                        detail: Some(message.clone()),
                    },
                );
                return Err(format!("provider error: {message}"));
            }
        };
        let tool_calls = agent
            .messages
            .iter()
            .map(|m| match m {
                Message::Assistant { tool_calls, .. } => tool_calls.len(),
                _ => 0,
            })
            .sum();
        let files = collect_key_files(&agent.messages);
        let detail = summary
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_string);
        progress::emit(
            self.progress.as_ref(),
            &request.call_id,
            SubagentProgress::Completed { ok: true, detail },
        );
        Ok(SubagentOutcome {
            summary,
            files,
            tool_calls,
        })
    }
}

fn progress_role(role: ModelRole) -> SubagentModel {
    match role {
        ModelRole::Small => SubagentModel::Small,
        ModelRole::Balanced => SubagentModel::Balanced,
        ModelRole::Smart => SubagentModel::Smart,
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
mod tests;
