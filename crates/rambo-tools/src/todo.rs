use crate::util::arg_str;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

fn todo_file(project: Option<&std::path::Path>) -> PathBuf {
    if let Some(p) = project {
        return p.join(".rambo").join("todos.json");
    }
    let home = std::env::var_os("RAMBO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".rambo")))
        .unwrap_or_else(|| PathBuf::from("/tmp/.rambo"));
    home.join("todos.json")
}

pub struct TodoWriteTool;

#[async_trait::async_trait]
impl Tool for TodoWriteTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "todo_write".into(),
            description: "Write the task todo list (JSON array of {content, status: pending|in_progress|done}).".into(),
            parameters: json!({
                "type": "object",
                "properties": {"todos": {"type": "array", "items": {"type": "object"}}},
                "required": ["todos"]
            }),
        }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let todos = args.get("todos").cloned().unwrap_or(json!([]));
        let text = serde_json::to_string_pretty(&todos).unwrap_or_default();
        let path = todo_file(Some(&ctx.cwd));
        if let Some(p) = path.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Err(e) = fs::write(&path, &text) {
            return ToolResult::err(format!("write todos: {e}"));
        }
        let _ = ctx;
        ToolResult::ok(format!("Saved {} todo(s) to {}", todos.as_array().map(|a| a.len()).unwrap_or(0), path.display()))
    }
}

pub struct TodoReadTool;

#[async_trait::async_trait]
impl Tool for TodoReadTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "todo_read".into(),
            description: "Read the current task todo list.".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn execute(&self, _args: &Value, _ctx: &ToolContext) -> ToolResult {
        let path = todo_file(Some(&_ctx.cwd));
        match fs::read_to_string(&path) {
            Ok(s) => ToolResult::ok(s),
            Err(_) => ToolResult::ok("[]"),
        }
    }
}

#[allow(dead_code)]
fn _s(_s: Option<String>) {
    let _ = arg_str(&json!({}), "x");
}
