//! `task` tool: delegate a self-contained job to an isolated subagent.

use crate::util::truncate;
use rambo_agent::{
    SubagentMode, SubagentModel, SubagentOutcome, SubagentRequest, Tool, ToolContext, ToolResult,
};
use rambo_ai::ToolDef;
use serde_json::{json, Value};

const MAX_SUBAGENT_OUTPUT: usize = 48 * 1024;

pub struct TaskTool;

#[async_trait::async_trait]
impl Tool for TaskTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "task".into(),
            description: "Delegate a self-contained task to an isolated subagent with a fresh context. Use multiple task calls in one turn for independent parallel work. Modes: explore (read-only research), plan (read-only implementation planning), build (make edits, only when the user explicitly asks for delegated implementation; avoid parallel build calls editing the same files). Child agents cannot delegate further or ask the user questions. Returns a concise summary and key file paths.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "description": {"type": "string", "description": "Short label for the delegated task"},
                    "prompt": {"type": "string", "description": "Self-contained instructions and context for the subagent"},
                    "mode": {
                        "type": "string",
                        "enum": ["explore", "plan", "build"],
                        "description": "explore/plan are read-only; build may edit files (default: explore)"
                    },
                    "role": {
                        "type": "string",
                        "enum": ["small", "balanced", "smart"],
                        "description": "Optional model role override; otherwise routed from the prompt and mode"
                    }
                },
                "required": ["description", "prompt"]
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(description) = args
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolResult::err("missing description");
        };
        let Some(prompt) = args
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return ToolResult::err("missing prompt");
        };
        let mode = match parse_mode(args.get("mode")) {
            Ok(m) => m,
            Err(e) => return ToolResult::err(e),
        };
        let role = match parse_role(args.get("role")) {
            Ok(r) => r,
            Err(e) => return ToolResult::err(e),
        };
        let Some(runner) = ctx.subagent.clone() else {
            return ToolResult::err("no subagent runner available in this host");
        };
        let request = SubagentRequest {
            call_id: ctx.current_call_id.clone(),
            description: description.to_string(),
            prompt: prompt.to_string(),
            mode,
            role,
        };
        match runner.run(request).await {
            Ok(outcome) => ToolResult::ok(format_outcome(mode, role, &outcome)),
            Err(e) => ToolResult::err(format!("subagent failed: {e}")),
        }
    }
}

fn parse_mode(v: Option<&Value>) -> Result<SubagentMode, String> {
    let Some(raw) = v else {
        return Ok(SubagentMode::Explore);
    };
    let Some(s) = raw.as_str() else {
        return Err("mode must be explore, plan, or build".into());
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "" | "explore" => Ok(SubagentMode::Explore),
        "plan" => Ok(SubagentMode::Plan),
        "build" => Ok(SubagentMode::Build),
        other => Err(format!(
            "invalid mode '{other}': expected explore, plan, or build"
        )),
    }
}

fn parse_role(v: Option<&Value>) -> Result<Option<SubagentModel>, String> {
    let Some(raw) = v else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let Some(s) = raw.as_str() else {
        return Err("role must be small, balanced, or smart".into());
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "small" => Ok(Some(SubagentModel::Small)),
        "balanced" => Ok(Some(SubagentModel::Balanced)),
        "smart" => Ok(Some(SubagentModel::Smart)),
        other => Err(format!(
            "invalid role '{other}': expected small, balanced, or smart"
        )),
    }
}

fn format_outcome(
    mode: SubagentMode,
    role: Option<SubagentModel>,
    outcome: &SubagentOutcome,
) -> String {
    let role_text = role
        .map(|r| format!(", {} model", r.as_str()))
        .unwrap_or_default();
    let calls = match outcome.tool_calls {
        1 => "1 tool call".to_string(),
        n => format!("{n} tool calls"),
    };
    let summary = outcome.summary.trim();
    let summary = if summary.is_empty() {
        "(subagent returned no summary)"
    } else {
        summary
    };
    let mut out = format!(
        "Subagent ({} mode{role_text}) completed with {calls}:\n\n{summary}",
        mode.as_str()
    );
    if !outcome.files.is_empty() {
        out.push_str("\n\nKey files:\n");
        for f in &outcome.files {
            out.push_str(&format!("- {f}\n"));
        }
        while out.ends_with('\n') {
            out.pop();
        }
    }
    truncate(&out, MAX_SUBAGENT_OUTPUT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rambo_agent::SubagentRunner;
    use std::sync::{Arc, Mutex};

    struct MockRunner {
        seen: Mutex<Vec<SubagentRequest>>,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl SubagentRunner for MockRunner {
        async fn run(&self, request: SubagentRequest) -> Result<SubagentOutcome, String> {
            self.seen.lock().unwrap().push(request);
            if self.fail {
                return Err("boom".into());
            }
            Ok(SubagentOutcome {
                summary: "Found the key files.".into(),
                files: vec!["src/lib.rs".into(), "Cargo.toml".into()],
                tool_calls: 2,
            })
        }
    }

    #[tokio::test]
    async fn runs_subagent_with_defaults_and_formats_files() {
        let runner = Arc::new(MockRunner {
            seen: Mutex::new(Vec::new()),
            fail: false,
        });
        let mut ctx = ToolContext::new("/tmp");
        ctx.current_call_id = Some("call-7".into());
        ctx.subagent = Some(runner.clone());
        let res = TaskTool
            .execute(
                &json!({"description": "inspect", "prompt": "Find the important files."}),
                &ctx,
            )
            .await;
        assert!(!res.is_error, "{}", res.content);
        assert!(res.content.contains("Subagent (explore mode) completed with 2 tool calls"));
        assert!(res.content.contains("Found the key files."));
        assert!(res.content.contains("- src/lib.rs"));
        let seen = runner.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].call_id.as_deref(), Some("call-7"));
        assert_eq!(seen[0].description, "inspect");
        assert_eq!(seen[0].mode, SubagentMode::Explore);
        assert_eq!(seen[0].role, None);
    }

    #[tokio::test]
    async fn validates_arguments_and_runner_errors() {
        let mut ctx = ToolContext::new("/tmp");
        let res = TaskTool.execute(&json!({"prompt": "x"}), &ctx).await;
        assert!(res.is_error);
        assert!(res.content.contains("missing description"));
        let res = TaskTool.execute(&json!({"description": "d"}), &ctx).await;
        assert!(res.is_error);
        assert!(res.content.contains("missing prompt"));
        let res = TaskTool
            .execute(
                &json!({"description": "d", "prompt": "p", "mode": "write"}),
                &ctx,
            )
            .await;
        assert!(res.is_error);
        assert!(res.content.contains("invalid mode"));
        let res = TaskTool
            .execute(
                &json!({"description": "d", "prompt": "p", "role": "huge"}),
                &ctx,
            )
            .await;
        assert!(res.is_error);
        assert!(res.content.contains("invalid role"));

        let runner = Arc::new(MockRunner {
            seen: Mutex::new(Vec::new()),
            fail: true,
        });
        ctx.subagent = Some(runner);
        let res = TaskTool
            .execute(
                &json!({"description": "d", "prompt": "p", "mode": "build", "role": "small"}),
                &ctx,
            )
            .await;
        assert!(res.is_error);
        assert!(res.content.contains("subagent failed: boom"));
    }

    #[tokio::test]
    async fn reports_missing_runner() {
        let ctx = ToolContext::new("/tmp");
        let res = TaskTool
            .execute(&json!({"description": "d", "prompt": "p"}), &ctx)
            .await;
        assert!(res.is_error);
        assert!(res.content.contains("no subagent runner"));
    }
}
