use super::{arg_str, def, run_args, str_list};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};

pub struct GitCommitTool;

#[async_trait::async_trait]
impl Tool for GitCommitTool {
    fn def(&self) -> ToolDef {
        def(
            "git_commit",
            "Stage changes and create a commit. Args: message (required), paths (optional list; default stages all `-A`).",
            json!({
                "message": {"type": "string"},
                "paths": {"type": "array", "items": {"type": "string"}}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(message) = arg_str(args, "message") else {
            return ToolResult::err("missing message");
        };
        let paths = str_list(args, "paths");
        let mut add = vec!["add".to_string()];
        if paths.is_empty() { add.push("-A".into()); } else { add.push("--".into()); add.extend(paths); }
        let (ok, out) = run_args(ctx, "git", &add, 60).await;
        if !ok { return ToolResult::err(format!("git add failed:\n{out}")); }
        let commit = vec!["commit".to_string(), "-m".to_string(), message];
        let (ok, out) = run_args(ctx, "git", &commit, 120).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(format!("git commit failed:\n{out}")) }
    }
}

pub struct GitBranchTool;

#[async_trait::async_trait]
impl Tool for GitBranchTool {
    fn def(&self) -> ToolDef {
        def(
            "git_branch",
            "List, create, switch, or delete git branches. Args: action=list|create|switch|delete, name, force.",
            json!({
                "action": {"type": "string", "description": "list (default), create, switch, delete"},
                "name": {"type": "string"},
                "force": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let action = arg_str(args, "action").unwrap_or_else(|| "list".into());
        let name = arg_str(args, "name");
        let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
        let argv: Vec<String> = match action.as_str() {
            "list" => vec!["branch".into(), "-vv".into()],
            "create" => {
                let Some(n) = name else { return ToolResult::err("missing name"); };
                vec!["branch".into(), n]
            }
            "switch" => {
                let Some(n) = name else { return ToolResult::err("missing name"); };
                vec!["checkout".into(), n]
            }
            "delete" => {
                let Some(n) = name else { return ToolResult::err("missing name"); };
                vec!["branch".into(), if force { "-D".into() } else { "-d".into() }, n]
            }
            other => return ToolResult::err(format!("unknown action: {other}")),
        };
        let (ok, out) = run_args(ctx, "git", &argv, 60).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct GitFetchTool;

#[async_trait::async_trait]
impl Tool for GitFetchTool {
    fn def(&self) -> ToolDef {
        def(
            "git_fetch",
            "Fetch refs from a remote. Args: remote (optional), refspec (optional), prune (bool), tags (bool).",
            json!({
                "remote": {"type": "string", "description": "Remote name (default: origin if omitted by git)"},
                "refspec": {"type": "string", "description": "Branch/refspec to fetch"},
                "prune": {"type": "boolean"},
                "tags": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let mut argv = vec!["fetch".to_string()];
        if args.get("prune").and_then(Value::as_bool).unwrap_or(false) { argv.push("--prune".into()); }
        if args.get("tags").and_then(Value::as_bool).unwrap_or(false) { argv.push("--tags".into()); }
        if let Some(remote) = arg_str(args, "remote") { argv.push(remote); }
        if let Some(refspec) = arg_str(args, "refspec") { argv.push(refspec); }
        let (ok, out) = run_args(ctx, "git", &argv, 120).await;
        if ok { ToolResult::ok(if out.trim().is_empty() { "Fetch completed.".into() } else { out }) }
        else { ToolResult::err(out) }
    }
}

pub struct GitPullTool;

#[async_trait::async_trait]
impl Tool for GitPullTool {
    fn def(&self) -> ToolDef {
        def(
            "git_pull",
            "Pull from a remote. Args: remote (optional), branch (optional), rebase (bool), ff_only (bool).",
            json!({
                "remote": {"type": "string"},
                "branch": {"type": "string"},
                "rebase": {"type": "boolean"},
                "ff_only": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let mut argv = vec!["pull".to_string()];
        if args.get("rebase").and_then(Value::as_bool).unwrap_or(false) { argv.push("--rebase".into()); }
        if args.get("ff_only").and_then(Value::as_bool).unwrap_or(false) { argv.push("--ff-only".into()); }
        if let Some(remote) = arg_str(args, "remote") { argv.push(remote); }
        if let Some(branch) = arg_str(args, "branch") { argv.push(branch); }
        let (ok, out) = run_args(ctx, "git", &argv, 180).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct GitPushTool;

#[async_trait::async_trait]
impl Tool for GitPushTool {
    fn def(&self) -> ToolDef {
        def(
            "git_push",
            "Push commits to a remote. Args: remote (optional), branch (optional), set_upstream (bool), force_with_lease (bool), tags (bool).",
            json!({
                "remote": {"type": "string"},
                "branch": {"type": "string"},
                "set_upstream": {"type": "boolean"},
                "force_with_lease": {"type": "boolean"},
                "tags": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let mut argv = vec!["push".to_string()];
        if args.get("set_upstream").and_then(Value::as_bool).unwrap_or(false) { argv.push("-u".into()); }
        if args.get("force_with_lease").and_then(Value::as_bool).unwrap_or(false) { argv.push("--force-with-lease".into()); }
        if args.get("tags").and_then(Value::as_bool).unwrap_or(false) { argv.push("--tags".into()); }
        if let Some(remote) = arg_str(args, "remote") { argv.push(remote); }
        if let Some(branch) = arg_str(args, "branch") { argv.push(branch); }
        let (ok, out) = run_args(ctx, "git", &argv, 180).await;
        if ok { ToolResult::ok(if out.trim().is_empty() { "Push completed.".into() } else { out }) }
        else { ToolResult::err(out) }
    }
}

pub struct GitStashTool;

#[async_trait::async_trait]
impl Tool for GitStashTool {
    fn def(&self) -> ToolDef {
        def(
            "git_stash",
            "Manage git stashes. Args: action=list|push|pop|apply|drop|show (default list), message (for push), index (for pop/apply/drop/show, default latest), paths (optional list for push), include_untracked (bool for push).",
            json!({
                "action": {"type": "string", "description": "list (default), push, pop, apply, drop, show"},
                "message": {"type": "string"},
                "index": {"type": "string", "description": "Stash ref like stash@{0} or 0"},
                "paths": {"type": "array", "items": {"type": "string"}},
                "include_untracked": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let action = arg_str(args, "action").unwrap_or_else(|| "list".into());
        let index = arg_str(args, "index").map(normalize_stash_ref);
        let mut argv: Vec<String> = vec!["stash".to_string()];
        match action.as_str() {
            "list" => { argv.push("list".into()); }
            "push" => {
                argv.push("push".into());
                if args.get("include_untracked").and_then(Value::as_bool).unwrap_or(false) {
                    argv.push("--include-untracked".into());
                }
                if let Some(msg) = arg_str(args, "message") {
                    argv.push("-m".into());
                    argv.push(msg);
                }
                let paths = str_list(args, "paths");
                if !paths.is_empty() { argv.push("--".into()); argv.extend(paths); }
            }
            "pop" | "apply" | "drop" | "show" => {
                argv.push(action.clone());
                if let Some(idx) = index { argv.push(idx); }
                if action == "show" { argv.push("--patch".into()); }
            }
            other => return ToolResult::err(format!("unknown action: {other}")),
        }
        let (ok, out) = run_args(ctx, "git", &argv, 120).await;
        if ok { ToolResult::ok(if out.trim().is_empty() { format!("stash {action} completed.") } else { out }) }
        else { ToolResult::err(out) }
    }
}

fn normalize_stash_ref(s: String) -> String {
    let t = s.trim();
    if t.starts_with("stash@{") { return t.to_string(); }
    if t.chars().all(|c| c.is_ascii_digit()) { return format!("stash@{{{t}}}"); }
    t.to_string()
}

pub struct GitRestoreTool;

#[async_trait::async_trait]
impl Tool for GitRestoreTool {
    fn def(&self) -> ToolDef {
        def(
            "git_restore",
            "Restore files with git. Args: paths (required list), source (optional ref), staged (bool), worktree (bool). Defaults to worktree restore when neither staged/worktree specified.",
            json!({
                "paths": {"type": "array", "items": {"type": "string"}},
                "source": {"type": "string", "description": "Restore source, e.g. HEAD or a commit"},
                "staged": {"type": "boolean"},
                "worktree": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let paths = str_list(args, "paths");
        if paths.is_empty() { return ToolResult::err("missing paths"); }
        let staged = args.get("staged").and_then(Value::as_bool).unwrap_or(false);
        let worktree = args.get("worktree").and_then(Value::as_bool).unwrap_or(false);
        let mut argv = vec!["restore".to_string()];
        if staged { argv.push("--staged".into()); }
        if worktree { argv.push("--worktree".into()); }
        if !staged && !worktree { argv.push("--worktree".into()); }
        if let Some(source) = arg_str(args, "source") {
            argv.push("--source".into());
            argv.push(source);
        }
        argv.push("--".into());
        argv.extend(paths);
        let (ok, out) = run_args(ctx, "git", &argv, 120).await;
        if ok { ToolResult::ok(if out.trim().is_empty() { "Restore completed.".into() } else { out }) }
        else { ToolResult::err(out) }
    }
}
