pub(super) use crate::util::{arg_str, run_program};
use rambo_agent::ToolContext;
use rambo_ai::ToolDef;
use serde_json::{Value, json};

mod pr;
mod read;
mod worktree;
mod write;

pub use pr::{GitPrCreateTool, GitPrReviewTool, PrCreateTool, PrReviewTool};
pub use read::{GitBlameTool, GitDiffTool, GitLogTool, GitShowTool, GitStatusTool};
pub use worktree::{GitWorktreeCreateTool, GitWorktreeListTool, GitWorktreeRemoveTool};
pub use write::{
    GitBranchTool, GitCommitTool, GitFetchTool, GitPullTool, GitPushTool, GitRestoreTool,
    GitStashTool,
};

pub(super) fn def(name: &str, desc: &str, props: Value) -> ToolDef {
    ToolDef {
        name: name.into(),
        description: desc.into(),
        parameters: json!({"type": "object", "properties": props}),
    }
}

pub(super) async fn run_args(
    ctx: &ToolContext,
    program: &str,
    args: &[String],
    timeout: u64,
) -> (bool, String) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_program(program, &refs, ctx, timeout).await
}

pub(super) fn str_list(args: &Value, key: &str) -> Vec<String> {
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
