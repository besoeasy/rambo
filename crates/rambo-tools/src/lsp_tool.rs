use crate::resolve;
use crate::util::arg_str;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{json, Value};

pub struct LspDiagnosticsTool;
#[async_trait::async_trait]
impl Tool for LspDiagnosticsTool {
    fn def(&self) -> ToolDef {
        ToolDef { name: "lsp_diagnostics".into(), description: "Get LSP diagnostics for a file (errors/warnings). Auto-runs after edit/write; call manually when needed.".into(),
            parameters: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}) }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else { return ToolResult::err("missing path"); };
        let full = resolve(&ctx.cwd, &path);
        let Some(diag) = &ctx.diagnostics else { return ToolResult::ok("No LSP diagnostics provider configured."); };
        match diag.diagnostics_for(&full).await { Some(t) => ToolResult::ok(t), None => ToolResult::ok(format!("No LSP server available for {}.", full.display())) }
    }
}

fn pos_args() -> Value {
    json!({"type":"object","properties":{"path":{"type":"string"},"line":{"type":"integer","description":"1-based line"},"col":{"type":"integer","description":"1-based column"}},"required":["path","line","col"]})
}
fn pos(args: &Value, ctx: &ToolContext) -> Result<(std::path::PathBuf, u32, u32), String> {
    let path = arg_str(args, "path").ok_or("missing path")?;
    let line = args.get("line").and_then(|v| v.as_u64()).ok_or("missing line")? as u32;
    let col = args.get("col").and_then(|v| v.as_u64()).ok_or("missing col")? as u32;
    Ok((resolve(&ctx.cwd, &path), line, col))
}

pub struct LspDefinitionTool;
#[async_trait::async_trait]
impl Tool for LspDefinitionTool {
    fn def(&self) -> ToolDef { ToolDef { name: "lsp_definition".into(), description: "Jump to definition via LSP for a symbol at file/line/col (1-based).".into(), parameters: pos_args() } }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let (path,line,col) = match pos(args,ctx) { Ok(v)=>v, Err(e)=>return ToolResult::err(e) };
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.definition(&path,line,col).await { Some(t)=>ToolResult::ok(t), None=>ToolResult::ok("No definition found (or no LSP server).") }
    }
}

pub struct LspReferencesTool;
#[async_trait::async_trait]
impl Tool for LspReferencesTool {
    fn def(&self) -> ToolDef { ToolDef { name: "lsp_references".into(), description: "Find references via LSP for a symbol at file/line/col (1-based).".into(), parameters: pos_args() } }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let (path,line,col) = match pos(args,ctx) { Ok(v)=>v, Err(e)=>return ToolResult::err(e) };
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.references(&path,line,col).await { Some(t)=>ToolResult::ok(t), None=>ToolResult::ok("No references found (or no LSP server).") }
    }
}

pub struct LspHoverTool;
#[async_trait::async_trait]
impl Tool for LspHoverTool {
    fn def(&self) -> ToolDef { ToolDef { name: "lsp_hover".into(), description: "Get hover/type info via LSP for a symbol at file/line/col (1-based).".into(), parameters: pos_args() } }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let (path,line,col) = match pos(args,ctx) { Ok(v)=>v, Err(e)=>return ToolResult::err(e) };
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.hover(&path,line,col).await { Some(t)=>ToolResult::ok(t), None=>ToolResult::ok("No hover info (or no LSP server).") }
    }
}

pub struct LspSymbolsTool;
#[async_trait::async_trait]
impl Tool for LspSymbolsTool {
    fn def(&self) -> ToolDef { ToolDef { name: "lsp_symbols".into(), description: "List document symbols via LSP for a file.".into(),
            parameters: json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}) } }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(path) = arg_str(args, "path") else { return ToolResult::err("missing path"); };
        let full = resolve(&ctx.cwd, &path);
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.symbols(&full).await { Some(t)=>ToolResult::ok(t), None=>ToolResult::ok("No symbols found (or no LSP server).") }
    }
}

pub struct LspRenameTool;
#[async_trait::async_trait]
impl Tool for LspRenameTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "lsp_rename_symbol".into(),
            description: "Rename a symbol across the workspace via LSP and apply all edits (note: mutates files).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "line": {"type": "integer", "description": "1-based line"},
                    "col": {"type": "integer", "description": "1-based column"},
                    "new_name": {"type": "string"}
                },
                "required": ["path", "line", "col", "new_name"]
            }),
        }
    }
    fn sequential(&self) -> bool { true }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let (path, line, col) = match pos(args, ctx) { Ok(v) => v, Err(e) => return ToolResult::err(e) };
        let Some(new_name) = arg_str(args, "new_name") else { return ToolResult::err("missing new_name"); };
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.rename_symbol(&path, line, col, &new_name).await {
            Some(t) => ToolResult::ok(t),
            None => ToolResult::ok(format!("Rename failed (or no LSP server) for {}.", path.display())),
        }
    }
}

pub struct LspCodeActionsTool;
#[async_trait::async_trait]
impl Tool for LspCodeActionsTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "lsp_code_actions".into(),
            description: "List LSP code actions at file/line/col; pass apply=<index> to apply one.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "line": {"type": "integer", "description": "1-based line"},
                    "col": {"type": "integer", "description": "1-based column"},
                    "apply": {"type": "integer", "description": "Optional 0-based action index to apply"}
                },
                "required": ["path", "line", "col"]
            }),
        }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let (path, line, col) = match pos(args, ctx) { Ok(v) => v, Err(e) => return ToolResult::err(e) };
        let apply = args.get("apply").and_then(Value::as_u64);
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.code_actions(&path, line, col, apply).await {
            Some(t) => ToolResult::ok(t),
            None => ToolResult::ok(format!("No code actions (or no LSP server) for {}.", path.display())),
        }
    }
}

pub struct LspCallHierarchyTool;
#[async_trait::async_trait]
impl Tool for LspCallHierarchyTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "lsp_call_hierarchy".into(),
            description: "Show incoming or outgoing call hierarchy for a symbol via LSP.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "line": {"type": "integer", "description": "1-based line"},
                    "col": {"type": "integer", "description": "1-based column"},
                    "direction": {"type": "string", "description": "incoming (default) or outgoing"}
                },
                "required": ["path", "line", "col"]
            }),
        }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let (path, line, col) = match pos(args, ctx) { Ok(v) => v, Err(e) => return ToolResult::err(e) };
        let direction = arg_str(args, "direction").unwrap_or_else(|| "incoming".into());
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.call_hierarchy(&path, line, col, &direction).await {
            Some(t) => ToolResult::ok(t),
            None => ToolResult::ok(format!("No call hierarchy (or no LSP server) for {}.", path.display())),
        }
    }
}

pub struct LspWorkspaceDiagnosticsTool;
#[async_trait::async_trait]
impl Tool for LspWorkspaceDiagnosticsTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "lsp_workspace_diagnostics".into(),
            description: "Get aggregated LSP diagnostics from open/workspace language servers.".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn execute(&self, _args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(lsp) = &ctx.diagnostics else { return ToolResult::ok("No LSP provider configured."); };
        match lsp.workspace_diagnostics(&ctx.cwd).await {
            Some(t) => ToolResult::ok(t),
            None => ToolResult::ok("No workspace diagnostics available."),
        }
    }
}
