//! Minimal LSP client/manager for diagnostics-after-edit.
//! Speaks JSON-RPC over stdio with Content-Length framing.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: u32,
    pub col: u32,
    pub severity: String,
    pub message: String,
    pub source: Option<String>,
}

impl Diagnostic {
    pub fn format(&self) -> String {
        let src = self.source.as_deref().unwrap_or("lsp");
        format!("{}:{}:{}: [{}] {}: {}", self.file.display(), self.line, self.col, self.severity, src, self.message)
    }
}

#[derive(Clone, Debug)]
pub struct ServerSpec {
    pub name: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    pub language_id: &'static str,
    pub extensions: &'static [&'static str],
    pub root_markers: &'static [&'static str],
}

pub fn builtin_specs() -> &'static [ServerSpec] {
    &[
        ServerSpec { name: "rust-analyzer", command: "rust-analyzer", args: &[], language_id: "rust", extensions: &["rs"], root_markers: &["Cargo.toml"] },
        ServerSpec { name: "gopls", command: "gopls", args: &[], language_id: "go", extensions: &["go"], root_markers: &["go.mod", "go.work"] },
        ServerSpec { name: "pyright", command: "pyright-langserver", args: &["--stdio"], language_id: "python", extensions: &["py"], root_markers: &["pyproject.toml", "setup.py", "requirements.txt"] },
        ServerSpec { name: "typescript-language-server", command: "typescript-language-server", args: &["--stdio"], language_id: "typescript", extensions: &["ts", "tsx", "js", "jsx"], root_markers: &["package.json", "tsconfig.json"] },
        ServerSpec { name: "clangd", command: "clangd", args: &[], language_id: "cpp", extensions: &["c", "cc", "cpp", "h", "hpp"], root_markers: &["compile_commands.json", "CMakeLists.txt"] },
    ]
}

pub fn detect_spec_for(path: &Path) -> Option<&'static ServerSpec> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    builtin_specs().iter().find(|s| s.extensions.iter().any(|e| *e == ext))
}

pub fn find_root(file: &Path, markers: &[&str]) -> PathBuf {
    let mut dir = file.parent().unwrap_or(file);
    loop {
        if markers.iter().any(|m| dir.join(m).exists()) { return dir.to_path_buf(); }
        match dir.parent() { Some(p) => dir = p, None => return file.parent().unwrap_or(file).to_path_buf() }
    }
}

struct LspConn {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    pending_diags: HashMap<String, Vec<Diagnostic>>,
}

impl LspConn {
    async fn spawn(spec: &ServerSpec, root: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(spec.command);
        cmd.args(spec.args).current_dir(root)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| format!("spawn {}: {e}", spec.command))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let mut c = Self { _child: child, stdin, stdout, next_id: 1, pending_diags: HashMap::new() };
        let root_uri = path_to_uri(root);
        let init = json!({
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {"textDocument": {"publishDiagnostics": {"relatedInformation": true}}},
            "workspaceFolders": [{"uri": root_uri, "name": root.file_name().unwrap_or_default().to_string_lossy()}]
        });
        let _ = c.request("initialize", init).await?;
        c.notify("initialized", json!({})).await?;
        Ok(c)
    }

    async fn send_raw(&mut self, msg: &Value) -> Result<(), String> {
        let body = serde_json::to_string(msg).map_err(|e| e.to_string())?;
        let header = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        self.stdin.write_all(header.as_bytes()).await.map_err(|e| e.to_string())?;
        self.stdin.flush().await.map_err(|e| e.to_string())
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send_raw(&json!({"jsonrpc":"2.0","method":method,"params":params})).await
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id; self.next_id += 1;
        self.send_raw(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let msg = tokio::time::timeout_at(deadline, self.read_msg()).await
                .map_err(|_| format!("timeout waiting for {method}"))??;
            self.capture_diagnostics(&msg);
            if msg.get("id").and_then(|v| v.as_u64()) == Some(id) {
                if let Some(err) = msg.get("error") { return Err(err.to_string()); }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    async fn read_msg(&mut self) -> Result<Value, String> {
        let mut content_len: usize = 0;
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line).await.map_err(|e| e.to_string())?;
            if n == 0 { return Err("lsp closed".into()); }
            let line_trim = line.trim_end_matches(['\r', '\n']);
            if line_trim.is_empty() { break; }
            if let Some(v) = line_trim.strip_prefix("Content-Length:") {
                content_len = v.trim().parse().map_err(|e| format!("bad content-length: {e}"))?;
            }
        }
        if content_len == 0 { return Err("missing content-length".into()); }
        let mut body = vec![0u8; content_len];
        self.stdout.read_exact(&mut body).await.map_err(|e| e.to_string())?;
        serde_json::from_slice(&body).map_err(|e| e.to_string())
    }

    fn capture_diagnostics(&mut self, msg: &Value) {
        if msg.get("method").and_then(|m| m.as_str()) != Some("textDocument/publishDiagnostics") { return; }
        let Some(params) = msg.get("params") else { return; };
        let Some(uri) = params.get("uri").and_then(|v| v.as_str()) else { return; };
        let file = uri_to_path(uri);
        let mut diags = Vec::new();
        if let Some(arr) = params.get("diagnostics").and_then(|v| v.as_array()) {
            for d in arr {
                let line = d.pointer("/range/start/line").and_then(|v| v.as_u64()).unwrap_or(0) as u32 + 1;
                let col = d.pointer("/range/start/character").and_then(|v| v.as_u64()).unwrap_or(0) as u32 + 1;
                let sev = match d.get("severity").and_then(|v| v.as_u64()).unwrap_or(1) {
                    1 => "error", 2 => "warning", 3 => "info", 4 => "hint", _ => "diag",
                }.to_string();
                let message = d.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let source = d.get("source").and_then(|v| v.as_str()).map(|s| s.to_string());
                diags.push(Diagnostic { file: file.clone(), line, col, severity: sev, message, source });
            }
        }
        self.pending_diags.insert(uri.to_string(), diags);
    }

    async fn did_open(&mut self, path: &Path, language_id: &str, text: &str) -> Result<(), String> {
        self.notify("textDocument/didOpen", json!({"textDocument": {"uri": path_to_uri(path), "languageId": language_id, "version": 1, "text": text}})).await
    }

    async fn did_save(&mut self, path: &Path, text: &str) -> Result<(), String> {
        self.notify("textDocument/didSave", json!({"textDocument": {"uri": path_to_uri(path)}, "text": text})).await
    }

    async fn collect_diagnostics(&mut self, path: &Path, wait: Duration) -> Vec<Diagnostic> {
        let uri = path_to_uri(path);
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() { break; }
            match tokio::time::timeout(remaining, self.read_msg()).await {
                Ok(Ok(msg)) => { self.capture_diagnostics(&msg); if self.pending_diags.contains_key(&uri) { /* keep draining a bit */ } }
                _ => break,
            }
            // drain briefly after first publish
            if self.pending_diags.contains_key(&uri) {
                let drain_until = tokio::time::Instant::now() + Duration::from_millis(150);
                while tokio::time::Instant::now() < drain_until {
                    match tokio::time::timeout(Duration::from_millis(150), self.read_msg()).await {
                        Ok(Ok(msg)) => self.capture_diagnostics(&msg),
                        _ => break,
                    }
                }
                break;
            }
        }
        self.pending_diags.remove(&uri).unwrap_or_default()
    }
}

pub struct LspManager {
    conns: Mutex<HashMap<String, LspConn>>, // key = "spec::root"
    opened: Mutex<HashMap<String, i32>>,     // uri -> version
}

#[async_trait::async_trait]
impl rambo_agent::DiagnosticsProvider for LspManager {
    async fn diagnostics_for(&self, path: &Path) -> Option<String> {
        self.diagnostics_text(path).await
    }
    async fn definition(&self, path: &Path, line: u32, col: u32) -> Option<String> {
        self.definition(path, line, col).await.ok()
    }
    async fn references(&self, path: &Path, line: u32, col: u32) -> Option<String> {
        self.references(path, line, col).await.ok()
    }
    async fn hover(&self, path: &Path, line: u32, col: u32) -> Option<String> {
        self.hover(path, line, col).await.ok()
    }
    async fn symbols(&self, path: &Path) -> Option<String> {
        self.symbols(path).await.ok()
    }
    async fn rename_symbol(&self, path: &Path, line: u32, col: u32, new_name: &str) -> Option<String> {
        self.rename_symbol(path, line, col, new_name).await.ok()
    }
    async fn code_actions(&self, path: &Path, line: u32, col: u32, apply: Option<u64>) -> Option<String> {
        self.code_actions(path, line, col, apply).await.ok()
    }
    async fn call_hierarchy(&self, path: &Path, line: u32, col: u32, direction: &str) -> Option<String> {
        self.call_hierarchy(path, line, col, direction).await.ok()
    }
    async fn workspace_diagnostics(&self, _root: &Path) -> Option<String> {
        self.workspace_diagnostics().await.ok()
    }
}

impl Default for LspManager { fn default() -> Self { Self { conns: Mutex::new(HashMap::new()), opened: Mutex::new(HashMap::new()) } } }

impl LspManager {
    pub fn new() -> Self { Self::default() }

    async fn ensure_open(&self, path: &Path) -> Result<(String, &'static ServerSpec), String> {
        let spec = detect_spec_for(path).ok_or_else(|| "no LSP server for this file type".to_string())?;
        let root = find_root(path, spec.root_markers);
        let key = format!("{}::{}", spec.name, root.display());
        let text = tokio::fs::read_to_string(path).await.map_err(|e| format!("read {}: {e}", path.display()))?;
        let uri = path_to_uri(path);
        let mut conns = self.conns.lock().await;
        if !conns.contains_key(&key) {
            let conn = LspConn::spawn(spec, &root).await?;
            conns.insert(key.clone(), conn);
        }
        let conn = conns.get_mut(&key).unwrap();
        let mut opened = self.opened.lock().await;
        if let std::collections::hash_map::Entry::Vacant(e) = opened.entry(uri.clone()) {
            conn.did_open(path, spec.language_id, &text).await?;
            e.insert(1);
        } else {
            conn.did_save(path, &text).await?;
        }
        Ok((key, spec))
    }

    pub async fn diagnostics_for(&self, path: &Path) -> Result<Vec<Diagnostic>, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let mut conns = self.conns.lock().await;
        let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
        let diags = conn.collect_diagnostics(path, Duration::from_secs(3)).await;
        Ok(diags)
    }

    pub async fn definition(&self, path: &Path, line: u32, col: u32) -> Result<String, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let mut conns = self.conns.lock().await;
        let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
        let params = json!({"textDocument": {"uri": path_to_uri(path)}, "position": {"line": line.saturating_sub(1), "character": col.saturating_sub(1)}});
        let res = conn.request("textDocument/definition", params).await?;
        Ok(format_locations(&res))
    }

    pub async fn references(&self, path: &Path, line: u32, col: u32) -> Result<String, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let mut conns = self.conns.lock().await;
        let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
        let params = json!({"textDocument": {"uri": path_to_uri(path)}, "position": {"line": line.saturating_sub(1), "character": col.saturating_sub(1)}, "context": {"includeDeclaration": true}});
        let res = conn.request("textDocument/references", params).await?;
        Ok(format_locations(&res))
    }

    pub async fn hover(&self, path: &Path, line: u32, col: u32) -> Result<String, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let mut conns = self.conns.lock().await;
        let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
        let params = json!({"textDocument": {"uri": path_to_uri(path)}, "position": {"line": line.saturating_sub(1), "character": col.saturating_sub(1)}});
        let res = conn.request("textDocument/hover", params).await?;
        Ok(format_hover(&res))
    }

    pub async fn symbols(&self, path: &Path) -> Result<String, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let mut conns = self.conns.lock().await;
        let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
        let params = json!({"textDocument": {"uri": path_to_uri(path)}});
        let res = conn.request("textDocument/documentSymbol", params).await?;
        Ok(format_symbols(&res))
    }

    pub async fn rename_symbol(
        &self,
        path: &Path,
        line: u32,
        col: u32,
        new_name: &str,
    ) -> Result<String, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let params = json!({
            "textDocument": {"uri": path_to_uri(path)},
            "position": {"line": line.saturating_sub(1), "character": col.saturating_sub(1)},
            "newName": new_name,
        });
        let res = {
            let mut conns = self.conns.lock().await;
            let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
            conn.request("textDocument/rename", params).await?
        };
        if res.is_null() {
            return Ok("No rename edits returned.".into());
        }
        let summary = self.apply_workspace_edit(&res).await?;
        Ok(format!("Renamed symbol to {new_name}: {summary}"))
    }

    pub async fn code_actions(
        &self,
        path: &Path,
        line: u32,
        col: u32,
        apply: Option<u64>,
    ) -> Result<String, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let line0 = line.saturating_sub(1);
        let col0 = col.saturating_sub(1);
        let params = json!({
            "textDocument": {"uri": path_to_uri(path)},
            "range": {
                "start": {"line": line0, "character": col0},
                "end": {"line": line0, "character": col0}
            },
            "context": {"diagnostics": [], "triggerKind": 1}
        });
        let res = {
            let mut conns = self.conns.lock().await;
            let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
            conn.request("textDocument/codeAction", params).await?
        };
        if let Some(idx) = apply {
            let arr = res
                .as_array()
                .ok_or_else(|| "code actions response was not an array".to_string())?;
            let action = arr
                .get(idx as usize)
                .ok_or_else(|| format!("code action index {idx} out of range ({} available)", arr.len()))?;
            let title = action
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("action");
            if let Some(edit) = action.get("edit") {
                let summary = self.apply_workspace_edit(edit).await?;
                return Ok(format!("Applied code action [{idx}] {title}: {summary}"));
            }
            if let Some(command) = action.get("command") {
                let (cmd, arguments) = if let Some(s) = command.as_str() {
                    (s.to_string(), json!([]))
                } else {
                    (
                        command
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        command.get("arguments").cloned().unwrap_or_else(|| json!([])),
                    )
                };
                if cmd.is_empty() {
                    return Ok(format!("Code action [{idx}] {title} has no edit or command."));
                }
                let mut conns = self.conns.lock().await;
                let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
                conn.request(
                    "workspace/executeCommand",
                    json!({"command": cmd, "arguments": arguments}),
                )
                .await?;
                return Ok(format!("Executed code action [{idx}] {title}"));
            }
            return Ok(format!("Code action [{idx}] {title} has no edit or command."));
        }
        let mut lines = Vec::new();
        if let Some(arr) = res.as_array() {
            for (i, action) in arr.iter().enumerate() {
                let title = action.get("title").and_then(Value::as_str).unwrap_or("?");
                let kind = action.get("kind").and_then(Value::as_str).unwrap_or("");
                let preferred = action
                    .get("isPreferred")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let mut line = format!("{i}. {title}");
                if !kind.is_empty() {
                    line.push_str(&format!(" [{kind}]"));
                }
                if preferred {
                    line.push_str(" *preferred*");
                }
                lines.push(line);
            }
        }
        if lines.is_empty() {
            Ok("No code actions available.".into())
        } else {
            Ok(format!(
                "Code actions (use apply=<index> to run):\n{}",
                lines.join("\n")
            ))
        }
    }

    pub async fn call_hierarchy(
        &self,
        path: &Path,
        line: u32,
        col: u32,
        direction: &str,
    ) -> Result<String, String> {
        let (key, _spec) = self.ensure_open(path).await?;
        let params = json!({
            "textDocument": {"uri": path_to_uri(path)},
            "position": {"line": line.saturating_sub(1), "character": col.saturating_sub(1)}
        });
        let prepared = {
            let mut conns = self.conns.lock().await;
            let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
            conn.request("textDocument/prepareCallHierarchy", params).await?
        };
        let Some(item) = prepared.as_array().and_then(|a| a.first()).cloned() else {
            return Ok("No call hierarchy item at position.".into());
        };
        let name = item.get("name").and_then(Value::as_str).unwrap_or("?");
        let outgoing = direction.eq_ignore_ascii_case("outgoing");
        let method = if outgoing {
            "callHierarchy/outgoingCalls"
        } else {
            "callHierarchy/incomingCalls"
        };
        let res = {
            let mut conns = self.conns.lock().await;
            let conn = conns.get_mut(&key).ok_or("lsp connection missing")?;
            conn.request(method, json!({"item": item})).await?
        };
        let mut lines = Vec::new();
        if let Some(arr) = res.as_array() {
            for entry in arr {
                let node = if outgoing {
                    entry.get("to")
                } else {
                    entry.get("from")
                };
                let Some(node) = node else { continue };
                let n = node.get("name").and_then(Value::as_str).unwrap_or("?");
                let uri = node.get("uri").and_then(Value::as_str).unwrap_or("");
                let line = node
                    .pointer("/range/start/line")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    + 1;
                lines.push(format!("{n} — {}:{line}", uri_to_path(uri).display()));
            }
        }
        if lines.is_empty() {
            Ok(format!(
                "No {} calls for {name}.",
                if outgoing { "outgoing" } else { "incoming" }
            ))
        } else {
            Ok(format!(
                "{} calls for {name}:\n{}",
                if outgoing { "Outgoing" } else { "Incoming" },
                lines.join("\n")
            ))
        }
    }

    pub async fn workspace_diagnostics(&self) -> Result<String, String> {
        let mut conns = self.conns.lock().await;
        let mut lines: Vec<String> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for conn in conns.values_mut() {
            let res = conn
                .request("workspace/diagnostic", json!({"previousResultIds": []}))
                .await;
            if let Ok(v) = res {
                if let Some(items) = v.as_array() {
                    for item in items {
                        let uri = item.get("uri").and_then(Value::as_str).unwrap_or("");
                        if let Some(diags) = item.get("items").and_then(Value::as_array) {
                            for d in diags {
                                if let Some(diag) = parse_diagnostic(uri, d) {
                                    let text = diag.format();
                                    if seen.insert(text.clone()) {
                                        lines.push(text);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            for (uri, diags) in &conn.pending_diags {
                let _ = uri;
                for diag in diags {
                    let text = diag.format();
                    if seen.insert(text.clone()) {
                        lines.push(text);
                    }
                }
            }
        }
        if lines.is_empty() {
            Ok("No workspace diagnostics.".into())
        } else {
            let total = lines.len();
            let shown: Vec<String> = lines.into_iter().take(200).collect();
            let mut out = format!("Workspace diagnostics ({total}):\n{}", shown.join("\n"));
            if total > 200 {
                out.push_str(&format!("\n... and {} more", total - 200));
            }
            Ok(out)
        }
    }

    async fn apply_workspace_edit(&self, edit: &Value) -> Result<String, String> {
        let changes = collect_workspace_edit(edit);
        if changes.is_empty() {
            return Ok("no edits".into());
        }
        let mut files = 0usize;
        let mut edits_count = 0usize;
        let mut names = Vec::new();
        for (path, edits) in changes {
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("read {}: {e}", path.display()))?;
            let updated = apply_text_edits(&text, &edits)?;
            std::fs::write(&path, updated)
                .map_err(|e| format!("write {}: {e}", path.display()))?;
            files += 1;
            edits_count += edits.len();
            names.push(path.display().to_string());
        }
        Ok(format!(
            "{files} file(s), {edits_count} edit(s): {}",
            names.join(", ")
        ))
    }

    pub async fn diagnostics_text(&self, path: &Path) -> Option<String> {
        match self.diagnostics_for(path).await {
            Ok(diags) if diags.is_empty() => Some("LSP diagnostics: no issues".to_string()),
            Ok(diags) => {
                let mut out = format!("LSP diagnostics ({}):", diags.len());
                for d in diags.iter().take(30) { out.push('\n'); out.push_str(&d.format()); }
                if diags.len() > 30 { out.push_str(&format!("\n... and {} more", diags.len()-30)); }
                Some(out)
            }
            Err(_) => None, // no server / not applicable — silent
        }
    }
}


fn parse_diagnostic(uri: &str, d: &Value) -> Option<Diagnostic> {
    let message = d.get("message").and_then(Value::as_str).unwrap_or("").to_string();
    let line = d.pointer("/range/start/line").and_then(Value::as_u64).unwrap_or(0) as u32 + 1;
    let col = d.pointer("/range/start/character").and_then(Value::as_u64).unwrap_or(0) as u32 + 1;
    let severity = match d.get("severity").and_then(Value::as_u64).unwrap_or(1) {
        1 => "error",
        2 => "warning",
        3 => "info",
        4 => "hint",
        _ => "diag",
    }
    .to_string();
    let source = d.get("source").and_then(Value::as_str).map(|s| s.to_string());
    Some(Diagnostic {
        file: uri_to_path(uri),
        line,
        col,
        severity,
        message,
        source,
    })
}

#[derive(Clone, Debug)]
struct TextEditSpec {
    start_line: u32,
    start_character: u32,
    end_line: u32,
    end_character: u32,
    new_text: String,
}

fn parse_edits(arr: &Value) -> Vec<TextEditSpec> {
    let mut out = Vec::new();
    let Some(items) = arr.as_array() else {
        return out;
    };
    for e in items {
        let Some(new_text) = e.get("newText").and_then(Value::as_str) else {
            continue;
        };
        let sl = e.pointer("/range/start/line").and_then(Value::as_u64).unwrap_or(0) as u32;
        let sc = e.pointer("/range/start/character").and_then(Value::as_u64).unwrap_or(0) as u32;
        let el = e.pointer("/range/end/line").and_then(Value::as_u64).unwrap_or(sl as u64) as u32;
        let ec = e.pointer("/range/end/character").and_then(Value::as_u64).unwrap_or(sc as u64) as u32;
        out.push(TextEditSpec {
            start_line: sl,
            start_character: sc,
            end_line: el,
            end_character: ec,
            new_text: new_text.to_string(),
        });
    }
    out
}

fn collect_workspace_edit(edit: &Value) -> Vec<(PathBuf, Vec<TextEditSpec>)> {
    let mut out: Vec<(PathBuf, Vec<TextEditSpec>)> = Vec::new();
    let mut add = |uri: &str, edits: Vec<TextEditSpec>| {
        if edits.is_empty() || uri.is_empty() {
            return;
        }
        let path = uri_to_path(uri);
        if let Some((_, existing)) = out.iter_mut().find(|(p, _)| *p == path) {
            existing.extend(edits);
        } else {
            out.push((path, edits));
        }
    };
    if let Some(changes) = edit.get("changes").and_then(Value::as_object) {
        for (uri, edits) in changes {
            add(uri, parse_edits(edits));
        }
    }
    if let Some(changes) = edit.get("documentChanges").and_then(Value::as_array) {
        for change in changes {
            let Some(uri) = change.pointer("/textDocument/uri").and_then(Value::as_str) else {
                continue;
            };
            let Some(edits) = change.get("edits") else {
                continue;
            };
            add(uri, parse_edits(edits));
        }
    }
    out
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in text.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn offset_of(text: &str, starts: &[usize], line: u32, character: u32) -> usize {
    let Some(&line_start) = starts.get(line as usize) else {
        return text.len();
    };
    if line_start >= text.len() {
        return text.len();
    }
    let line_end = text[line_start..]
        .find('\n')
        .map(|p| line_start + p)
        .unwrap_or(text.len());
    let mut byte = line_start;
    let mut units = 0u32;
    for ch in text[line_start..line_end].chars() {
        if units >= character {
            break;
        }
        let w = ch.len_utf16() as u32;
        if units + w > character {
            break;
        }
        units += w;
        byte += ch.len_utf8();
    }
    byte
}

fn apply_text_edits(text: &str, edits: &[TextEditSpec]) -> Result<String, String> {
    let starts = line_starts(text);
    let mut spans: Vec<(usize, usize, &str)> = Vec::new();
    for e in edits {
        let s = offset_of(text, &starts, e.start_line, e.start_character);
        let en = offset_of(text, &starts, e.end_line, e.end_character);
        if s > en || en > text.len() {
            return Err("invalid text edit range".into());
        }
        spans.push((s, en, &e.new_text));
    }
    spans.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut out = text.to_string();
    let mut last_start = usize::MAX;
    for (s, en, new_text) in spans {
        if en > last_start {
            return Err("overlapping text edits".into());
        }
        if !out.is_char_boundary(s) || !out.is_char_boundary(en) {
            return Err("text edit not on char boundary".into());
        }
        out.replace_range(s..en, new_text);
        last_start = s;
    }
    Ok(out)
}

fn format_locations(v: &Value) -> String {
    let mut out = Vec::new();
    match v {
        Value::Array(arr) => {
            for item in arr {
                if let Some(s) = format_one_location(item) { out.push(s); }
            }
        }
        Value::Object(_) => {
            if let Some(s) = format_one_location(v) { out.push(s); }
            // LocationLink[]
            if let Some(arr) = v.get("targetUri") { let _ = arr; }
        }
        _ => {}
    }
    // handle LocationLink array shape
    if out.is_empty() {
        if let Value::Array(arr) = v {
            for item in arr {
                if let Some(uri) = item.get("targetUri").and_then(|v| v.as_str()) {
                    let line = item.pointer("/targetSelectionRange/start/line").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
                    let col = item.pointer("/targetSelectionRange/start/character").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
                    out.push(format!("{}:{}:{}", uri_to_path(uri).display(), line, col));
                }
            }
        }
    }
    if out.is_empty() { "No locations found.".into() } else { out.join("\n") }
}

fn format_one_location(v: &Value) -> Option<String> {
    let uri = v.get("uri").and_then(|v| v.as_str())?;
    let line = v.pointer("/range/start/line").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
    let col = v.pointer("/range/start/character").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
    Some(format!("{}:{}:{}", uri_to_path(uri).display(), line, col))
}

fn format_hover(v: &Value) -> String {
    if v.is_null() { return "No hover info.".into(); }
    if let Some(contents) = v.get("contents") {
        return hover_contents(contents);
    }
    "No hover info.".into()
}

fn hover_contents(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => {
            if let Some(s) = o.get("value").and_then(|v| v.as_str()) { return s.to_string(); }
            if let Some(s) = o.get("kind").and_then(|_| o.get("value")).and_then(|v| v.as_str()) { return s.to_string(); }
            v.to_string()
        }
        Value::Array(arr) => arr.iter().map(hover_contents).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n"),
        _ => v.to_string(),
    }
}

fn format_symbols(v: &Value) -> String {
    let mut out = Vec::new();
    collect_symbols(v, "", &mut out, 0);
    if out.is_empty() { "No symbols found.".into() } else { out.join("\n") }
}

fn collect_symbols(v: &Value, prefix: &str, out: &mut Vec<String>, depth: usize) {
    let Value::Array(arr) = v else { return; };
    for item in arr {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let kind = symbol_kind(item.get("kind").and_then(|v| v.as_u64()).unwrap_or(0));
        let line = item.pointer("/range/start/line").or_else(|| item.pointer("/location/range/start/line")).and_then(|v| v.as_u64()).unwrap_or(0) + 1;
        out.push(format!("{prefix}{kind} {name} (line {line})"));
        if depth < 4 {
            if let Some(children) = item.get("children") {
                let p = format!("{prefix}  ");
                collect_symbols(children, &p, out, depth + 1);
            }
        }
    }
}

fn symbol_kind(k: u64) -> &'static str {
    match k { 1=>"file",2=>"module",3=>"namespace",4=>"package",5=>"class",6=>"method",7=>"property",8=>"field",9=>"constructor",10=>"enum",11=>"interface",12=>"function",13=>"variable",14=>"constant",15=>"string",16=>"number",17=>"boolean",18=>"array",19=>"object",20=>"key",21=>"null",22=>"enum-member",23=>"struct",24=>"event",25=>"operator",26=>"type-param", _=>"symbol" }
}
pub fn path_to_uri(path: &Path) -> String {
    let p = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    format!("file://{}", p.display())
}

pub fn uri_to_path(uri: &str) -> PathBuf {
    let s = uri.strip_prefix("file://").unwrap_or(uri);
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_text_edits_with_utf16_positions() {
        let text = "a😀b\nsecond\n";
        let edits = vec![TextEditSpec {
            start_line: 0,
            start_character: 3,
            end_line: 0,
            end_character: 3,
            new_text: "X".into(),
        }];
        let out = apply_text_edits(text, &edits).unwrap();
        assert_eq!(out, "a😀Xb\nsecond\n");
    }

    #[test]
    fn collects_workspace_changes_and_document_changes() {
        let edit = json!({
            "changes": {
                "file:///tmp/a.rs": [
                    {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}, "newText": "b"}
                ]
            },
            "documentChanges": [{
                "textDocument": {"uri": "file:///tmp/b.rs"},
                "edits": [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "new"}]
            }]
        });
        let changes = collect_workspace_edit(&edit);
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].0, PathBuf::from("/tmp/a.rs"));
    }
}
