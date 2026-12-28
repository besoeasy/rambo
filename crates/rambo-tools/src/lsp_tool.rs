use crate::resolve;
use crate::util::arg_str;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{json, Value};

pub struct LspDiagnosticsTool;

#[async_trait::async_trait]
impl Tool for LspDiagnosticsTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "lsp_diagnostics".into(),
            description: "Get LSP diagnostics for a file (errors/warnings). Auto-runs after edit/write; call manually when needed.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "File path"}},
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else {
            return ToolResult::err("missing path");
        };
        let full = resolve(&ctx.cwd, &path);
        let Some(diag) = &ctx.diagnostics else {
            return ToolResult::ok("No LSP diagnostics provider configured.");
        };
        match diag.diagnostics_for(&full).await {
            Some(text) => ToolResult::ok(text),
            None => ToolResult::ok(format!("No LSP server available for {} (or server not installed).", full.display())),
        }
    }
}
