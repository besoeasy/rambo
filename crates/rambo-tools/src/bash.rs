use crate::util::{MAX_OUTPUT_BYTES, arg_str, truncate};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};

pub struct BashTool;

#[async_trait::async_trait]
impl Tool for BashTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "bash".into(),
            description: "Run a shell command in the workspace. Returns stdout/stderr and exit code. Use /tmp for experiments; keep the project directory clean.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": {"type": "string", "description": "Shell command (bash -c)"},
                    "cwd": {"type": "string", "description": "Optional working directory (default workspace)"},
                    "timeout": {"type": "integer", "description": "Seconds (default 120, max 600)"}
                },
                "required": ["command"]
            }),
        }
    }

    fn sequential(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(command) = arg_str(args, "command") else {
            return ToolResult::err("missing command");
        };
        let timeout = args
            .get("timeout")
            .and_then(Value::as_u64)
            .unwrap_or(120)
            .clamp(1, 600);
        let mut local_ctx = ctx.clone();
        if let Some(cwd) = arg_str(args, "cwd") {
            local_ctx.cwd = crate::resolve(&ctx.cwd, &cwd);
        }
        let mut cmd = tokio::process::Command::new("bash");
        cmd.arg("-c")
            .arg(&command)
            .current_dir(&local_ctx.cwd)
            .env("PATH", crate::util::agent_path(&local_ctx))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let fut = cmd.output();
        match tokio::time::timeout(std::time::Duration::from_secs(timeout), fut).await {
            Ok(Ok(out)) => {
                let code = out.status.code().unwrap_or(-1);
                let mut s = String::new();
                s.push_str(&String::from_utf8_lossy(&out.stdout));
                if !out.stderr.is_empty() {
                    if !s.is_empty() && !s.ends_with('\n') {
                        s.push('\n');
                    }
                    s.push_str(&String::from_utf8_lossy(&out.stderr));
                }
                let body = truncate(&s, MAX_OUTPUT_BYTES);
                ToolResult::ok(format!("exit_code: {code}\n{body}"))
            }
            Ok(Err(e)) => ToolResult::err(format!("failed to run bash: {e}")),
            Err(_) => ToolResult::err(format!("command timed out after {timeout}s")),
        }
    }
}
