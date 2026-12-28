//! Minimal LSP client/manager for diagnostics-after-edit.
//! Speaks JSON-RPC over stdio with Content-Length framing.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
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
    child: Child,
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
        let mut c = Self { child, stdin, stdout, next_id: 1, pending_diags: HashMap::new() };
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
}

impl Default for LspManager { fn default() -> Self { Self { conns: Mutex::new(HashMap::new()), opened: Mutex::new(HashMap::new()) } } }

impl LspManager {
    pub fn new() -> Self { Self::default() }

    pub async fn diagnostics_for(&self, path: &Path) -> Result<Vec<Diagnostic>, String> {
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
        drop(opened);
        let diags = conn.collect_diagnostics(path, Duration::from_secs(3)).await;
        Ok(diags)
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

pub fn path_to_uri(path: &Path) -> String {
    let p = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    format!("file://{}", p.display())
}

pub fn uri_to_path(uri: &str) -> PathBuf {
    let s = uri.strip_prefix("file://").unwrap_or(uri);
    PathBuf::from(s)
}
