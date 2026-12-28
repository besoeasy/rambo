//! Out-of-process plugin host: newline-delimited JSON-RPC 2.0 over stdio.
//! Manifest: `rambo.toml` with name/version/entry/interpreter.

use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

#[derive(Clone, Debug, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default = "default_protocol")]
    pub protocol: u32,
    pub entry: String,
    #[serde(default)]
    pub interpreter: Option<String>,
}

fn default_protocol() -> u32 {
    1
}

pub struct PluginClient {
    pub name: String,
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl PluginClient {
    pub async fn spawn(manifest: &PluginManifest, dir: &Path, python_bin: Option<&Path>) -> Result<Self, String> {
        let entry = dir.join(&manifest.entry);
        let mut cmd = match manifest.interpreter.as_deref() {
            Some("python") | Some("python3") => {
                let py = python_bin
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("python3"));
                let mut c = Command::new(py);
                c.arg(&entry);
                c
            }
            Some(other) => {
                let mut c = Command::new(other);
                c.arg(&entry);
                c
            }
            None => Command::new(&entry),
        };
        cmd.current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| format!("spawn plugin {}: {e}", manifest.name))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let mut client = Self {
            name: manifest.name.clone(),
            _child: child,
            stdin,
            stdout,
            next_id: 1,
        };
        client
            .request(
                "initialize",
                json!({"protocol": manifest.protocol, "name": "rambo"}),
            )
            .await?;
        Ok(client)
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let mut line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("plugin stdin: {e}"))?;
        self.stdin.flush().await.map_err(|e| e.to_string())?;
        loop {
            let mut buf = String::new();
            let n = tokio::time::timeout(Duration::from_secs(15), self.stdout.read_line(&mut buf))
                .await
                .map_err(|_| format!("plugin {} timed out", self.name))?
                .map_err(|e| format!("plugin stdout: {e}"))?;
            if n == 0 {
                return Err(format!("plugin {} exited", self.name));
            }
            let v: Value = match serde_json::from_str(buf.trim()) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(format!("plugin error: {err}"));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    pub async fn tools(&mut self) -> Result<Vec<ToolDef>, String> {
        let res = self.request("tools/list", json!({})).await?;
        let mut out = Vec::new();
        if let Some(arr) = res.get("tools").and_then(Value::as_array) {
            for t in arr {
                let name = t.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                if name.is_empty() {
                    continue;
                }
                out.push(ToolDef {
                    name: format!("{}/{}", self.name, name),
                    description: t
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    parameters: t
                        .get("parameters")
                        .cloned()
                        .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                });
            }
        }
        Ok(out)
    }

    async fn call_tool(&mut self, full_name: &str, args: &Value) -> ToolResult {
        let short = full_name
            .strip_prefix(&format!("{}/", self.name))
            .unwrap_or(full_name);
        match self
            .request("tools/call", json!({"name": short, "arguments": args}))
            .await
        {
            Ok(res) => {
                let is_error = res.get("isError").and_then(Value::as_bool).unwrap_or(false);
                let content = extract_content(&res);
                if is_error {
                    ToolResult::err(content)
                } else {
                    ToolResult::ok(content)
                }
            }
            Err(e) => ToolResult::err(e),
        }
    }
}

fn extract_content(res: &Value) -> String {
    match res.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|i| i.get("text").and_then(Value::as_str).map(|s| s.to_string()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => res.to_string(),
    }
}

pub struct PluginTool {
    client: Arc<Mutex<PluginClient>>,
    def: ToolDef,
}

#[async_trait::async_trait]
impl Tool for PluginTool {
    fn def(&self) -> ToolDef {
        self.def.clone()
    }
    async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
        let mut c = self.client.lock().await;
        c.call_tool(&self.def.name, args).await
    }
}

pub struct PluginLoad {
    pub tools: Vec<Arc<dyn Tool>>,
    pub diagnostics: Vec<String>,
}

pub fn find_manifests(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if dir.join("rambo.toml").is_file() {
        out.push(dir.join("rambo.toml"));
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && p.join("rambo.toml").is_file() {
                out.push(p.join("rambo.toml"));
            }
        }
    }
    out
}

/// Discover and spawn plugins under the given directories.
pub async fn load_plugins(dirs: &[PathBuf], python_bin: Option<&Path>) -> PluginLoad {
    let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
    let mut diagnostics = Vec::new();
    for dir in dirs {
        for manifest_path in find_manifests(dir) {
            let Ok(text) = std::fs::read_to_string(&manifest_path) else {
                continue;
            };
            let manifest: PluginManifest = match toml::from_str(&text) {
                Ok(m) => m,
                Err(e) => {
                    diagnostics.push(format!("{}: bad manifest: {e}", manifest_path.display()));
                    continue;
                }
            };
            let plugin_dir = manifest_path.parent().unwrap_or(dir);
            match PluginClient::spawn(&manifest, plugin_dir, python_bin).await {
                Ok(mut client) => match client.tools().await {
                    Ok(defs) => {
                        let client = Arc::new(Mutex::new(client));
                        for def in defs {
                            tools.push(Arc::new(PluginTool {
                                client: client.clone(),
                                def,
                            }));
                        }
                    }
                    Err(e) => diagnostics.push(format!("plugin {}: {e}", manifest.name)),
                },
                Err(e) => diagnostics.push(e),
            }
        }
    }
    PluginLoad { tools, diagnostics }
}
