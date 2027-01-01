use super::{arg_str, def, run_args};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};

pub struct GitWorktreeListTool;

#[async_trait::async_trait]
impl Tool for GitWorktreeListTool {
    fn def(&self) -> ToolDef {
        def("git_worktree_list", "List git worktrees and their branches.", json!({}))
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, _args: &Value, ctx: &ToolContext) -> ToolResult {
        let argv = vec!["worktree".to_string(), "list".into(), "--porcelain".into()];
        let (ok, out) = run_args(ctx, "git", &argv, 30).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct GitWorktreeCreateTool;

#[async_trait::async_trait]
impl Tool for GitWorktreeCreateTool {
    fn def(&self) -> ToolDef {
        def(
            "git_worktree_create",
            "Create a git worktree at path. If branch is given, creates a new branch by default (new_branch=false attaches existing); otherwise creates detached HEAD at base.",
            json!({
                "path": {"type": "string"},
                "branch": {"type": "string"},
                "base": {"type": "string"},
                "new_branch": {"type": "boolean", "description": "default true when branch is set"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let branch = arg_str(args, "branch");
        let base = arg_str(args, "base");
        let new_branch = args.get("new_branch").and_then(Value::as_bool).unwrap_or(true);
        let mut argv = vec!["worktree".to_string(), "add".into()];
        if let Some(b) = branch {
            if new_branch {
                argv.push("-b".into());
                argv.push(b);
                argv.push(path);
                if let Some(base) = base { argv.push(base); }
            } else {
                argv.push(path);
                argv.push(b);
            }
        } else {
            argv.push("--detach".into());
            argv.push(path);
            argv.push(base.unwrap_or_else(|| "HEAD".into()));
        }
        let (ok, out) = run_args(ctx, "git", &argv, 120).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct GitWorktreeRemoveTool;

#[async_trait::async_trait]
impl Tool for GitWorktreeRemoveTool {
    fn def(&self) -> ToolDef {
        def(
            "git_worktree_remove",
            "Remove a git worktree.",
            json!({
                "path": {"type": "string"},
                "force": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
        let mut argv = vec!["worktree".to_string(), "remove".into()];
        if force { argv.push("--force".into()); }
        argv.push(path);
        let (ok, out) = run_args(ctx, "git", &argv, 60).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}
