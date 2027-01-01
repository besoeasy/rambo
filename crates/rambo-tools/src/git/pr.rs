use super::{arg_str, def, run_args};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};

pub struct PrCreateTool;
pub type GitPrCreateTool = PrCreateTool;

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
    fn sequential(&self) -> bool { true }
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
pub type GitPrReviewTool = PrReviewTool;

#[async_trait::async_trait]
impl Tool for PrReviewTool {
    fn def(&self) -> ToolDef {
        def(
            "pr_review",
            "Fetch GitHub PR metadata and diff using `gh` for review.",
            json!({"pr": {"type": "string", "description": "PR number or URL (default current branch PR)"}}),
        )
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let pr = arg_str(args, "pr");
        let mut view = vec!["pr".to_string(), "view".into()];
        if let Some(p) = pr.clone() { view.push(p); }
        view.push("--json".into());
        view.push("number,title,body,state,author,baseRefName,headRefName,mergeable,url,files".into());
        let (ok, meta) = run_args(ctx, "gh", &view, 60).await;
        if !ok { return ToolResult::err(meta); }
        let mut diff = vec!["pr".to_string(), "diff".into()];
        if let Some(p) = pr { diff.push(p); }
        let (ok, patch) = run_args(ctx, "gh", &diff, 60).await;
        let mut out = meta;
        out.push_str("\n\n--- PR diff ---\n");
        out.push_str(&patch);
        if !ok && out.trim().is_empty() { return ToolResult::err("gh pr diff failed"); }
        ToolResult::ok(out)
    }
}
