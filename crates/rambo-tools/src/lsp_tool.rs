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
