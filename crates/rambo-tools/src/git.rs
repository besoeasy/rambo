use crate::util::{arg_str, run_program};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};

fn def(name: &str, desc: &str, props: Value) -> ToolDef {
    ToolDef {
        name: name.into(),
        description: desc.into(),
        parameters: json!({"type": "object", "properties": props}),
    }
}

pub struct GitStatusTool;

#[async_trait::async_trait]
impl Tool for GitStatusTool {
    fn def(&self) -> ToolDef {
        def("git_status", "Show git working tree status.", json!({}))
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, _args: &Value, ctx: &ToolContext) -> ToolResult {
        let (ok, out) = run_program("git", &["status", "--short", "--branch"], ctx, 30).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct GitDiffTool;

#[async_trait::async_trait]
impl Tool for GitDiffTool {
    fn def(&self) -> ToolDef {
        def(
            "git_diff",
            "Show git diff (unstaged by default; set staged=true or path).",
            json!({
                "staged": {"type": "boolean"},
                "path": {"type": "string"}
            }),
        )
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let mut argv: Vec<&str> = vec!["diff"];
        if args.get("staged").and_then(Value::as_bool).unwrap_or(false) {
            argv.push("--staged");
        }
        let path = arg_str(args, "path");
        if let Some(p) = &path {
            argv.push("--");
            argv.push(p);
        }
        let (ok, out) = run_program("git", &argv, ctx, 30).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct GitLogTool;

#[async_trait::async_trait]
impl Tool for GitLogTool {
    fn def(&self) -> ToolDef {
        def(
            "git_log",
            "Show recent git commits.",
            json!({"limit": {"type": "integer", "description": "default 10"}}),
        )
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let n = args.get("limit").and_then(Value::as_u64).unwrap_or(10).clamp(1, 50);
        let ns = format!("-{n}");
        let (ok, out) = run_program("git", &["log", "--oneline", "--decorate", &ns], ctx, 30).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

async fn run_args(
    ctx: &ToolContext,
    program: &str,
    args: &[String],
    timeout: u64,
) -> (bool, String) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_program(program, &refs, ctx, timeout).await
}

fn str_list(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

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
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(message) = arg_str(args, "message") else {
            return ToolResult::err("missing message");
        };
        let paths = str_list(args, "paths");
        let mut add = vec!["add".to_string()];
        if paths.is_empty() {
            add.push("-A".into());
        } else {
            add.push("--".into());
            add.extend(paths);
        }
        let (ok, out) = run_args(ctx, "git", &add, 60).await;
        if !ok {
            return ToolResult::err(format!("git add failed:\n{out}"));
        }
        let commit = vec!["commit".to_string(), "-m".to_string(), message];
        let (ok, out) = run_args(ctx, "git", &commit, 120).await;
        if ok {
            ToolResult::ok(out)
        } else {
            ToolResult::err(format!("git commit failed:\n{out}"))
        }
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
    fn sequential(&self) -> bool {
        true
    }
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

pub struct GitWorktreeListTool;

#[async_trait::async_trait]
impl Tool for GitWorktreeListTool {
    fn def(&self) -> ToolDef {
        def("git_worktree_list", "List git worktrees and their branches.", json!({}))
    }
    fn sequential(&self) -> bool {
        true
    }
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
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let branch = arg_str(args, "branch");
        let base = arg_str(args, "base");
        let new_branch = args
            .get("new_branch")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let mut argv = vec!["worktree".to_string(), "add".into()];
        if let Some(b) = branch {
            if new_branch {
                argv.push("-b".into());
                argv.push(b);
                argv.push(path);
                if let Some(base) = base {
                    argv.push(base);
                }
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
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
        let mut argv = vec!["worktree".to_string(), "remove".into()];
        if force {
            argv.push("--force".into());
        }
        argv.push(path);
        let (ok, out) = run_args(ctx, "git", &argv, 60).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct PrCreateTool;

#[async_trait::async_trait]
impl Tool for PrCreateTool {
    fn def(&self) -> ToolDef {
        def(
            "pr_create",
            "Create a GitHub PR using `gh`.",
            json!({
                "title": {"type": "string"},
                "body": {"type": "string"},
                "base": {"type": "string"},
                "draft": {"type": "boolean"}
            }),
        )
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(title) = arg_str(args, "title") else {
            return ToolResult::err("missing title");
        };
        let body = arg_str(args, "body").unwrap_or_default();
        let mut argv = vec![
            "pr".to_string(),
            "create".into(),
            "--title".into(),
            title,
            "--body".into(),
            body,
        ];
        if let Some(base) = arg_str(args, "base") {
            argv.push("--base".into());
            argv.push(base);
        }
        if args.get("draft").and_then(Value::as_bool).unwrap_or(false) {
            argv.push("--draft".into());
        }
        let (ok, out) = run_args(ctx, "gh", &argv, 120).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct PrReviewTool;

#[async_trait::async_trait]
impl Tool for PrReviewTool {
    fn def(&self) -> ToolDef {
        def(
            "pr_review",
            "Fetch GitHub PR metadata and diff using `gh` for review.",
            json!({"pr": {"type": "string", "description": "PR number or URL (default current branch PR)"}}),
        )
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let pr = arg_str(args, "pr");
        let mut view = vec!["pr".to_string(), "view".into()];
        if let Some(p) = pr.clone() {
            view.push(p);
        }
        view.push("--json".into());
        view.push("number,title,body,state,author,baseRefName,headRefName,mergeable,url,files".into());
        let (ok, meta) = run_args(ctx, "gh", &view, 60).await;
        if !ok {
            return ToolResult::err(meta);
        }
        let mut diff = vec!["pr".to_string(), "diff".into()];
        if let Some(p) = pr {
            diff.push(p);
        }
        let (ok, patch) = run_args(ctx, "gh", &diff, 60).await;
        let mut out = meta;
        out.push_str("\n\n--- PR diff ---\n");
        if ok {
            out.push_str(&patch);
        } else {
            out.push_str(&patch);
        }
        ToolResult::ok(out)
    }
}

pub struct GitShowTool;

#[async_trait::async_trait]
impl Tool for GitShowTool {
    fn def(&self) -> ToolDef {
        def(
            "git_show",
            "Show a commit/object. Args: rev (default HEAD), path (optional file path).",
            json!({
                "rev": {"type": "string", "description": "Commit/ref to show (default HEAD)"},
                "path": {"type": "string", "description": "Optional path to limit the show output"}
            }),
        )
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let rev = arg_str(args, "rev").unwrap_or_else(|| "HEAD".to_string());
        let path = arg_str(args, "path");
        let mut argv = vec!["show", "--stat", "--patch", "--format=fuller", &rev];
        if let Some(p) = &path {
            argv.push("--");
            argv.push(p);
        }
        let (ok, out) = run_program("git", &argv, ctx, 60).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct GitBlameTool;

#[async_trait::async_trait]
impl Tool for GitBlameTool {
    fn def(&self) -> ToolDef {
        def(
            "git_blame",
            "Show line-by-line blame for a file. Args: path (required), rev (optional), start_line/end_line (optional 1-based range).",
            json!({
                "path": {"type": "string", "description": "File path to blame"},
                "rev": {"type": "string", "description": "Optional revision (default working tree/HEAD)"},
                "start_line": {"type": "integer", "description": "Optional start line (1-based)"},
                "end_line": {"type": "integer", "description": "Optional end line (1-based)"}
            }),
        )
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let rev = arg_str(args, "rev");
        let start = args.get("start_line").and_then(Value::as_u64);
        let end = args.get("end_line").and_then(Value::as_u64);
        let mut argv: Vec<String> = vec!["blame".to_string()];
        if let (Some(s), Some(e)) = (start, end) {
            if s == 0 || e < s {
                return ToolResult::err("invalid line range");
            }
            argv.push(format!("-L{s},{e}"));
        } else if let Some(s) = start {
            if s == 0 {
                return ToolResult::err("invalid start_line");
            }
            argv.push(format!("-L{},+200", s));
        }
        if let Some(r) = rev {
            argv.push(r);
        }
        argv.push("--".to_string());
        argv.push(path);
        let (ok, out) = run_args(ctx, "git", &argv, 60).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}
