use super::{arg_str, def, run_args, run_program};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};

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
