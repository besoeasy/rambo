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
