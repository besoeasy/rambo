//! Minimal MCP stdio client (newline-delimited JSON-RPC 2.0): initialize,
//! tools/list, tools/call. Tools are namespaced `mcp__<server>__<tool>`.

use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

#[derive(Clone, Debug, Deserialize)]
pub struct McpServerConfig {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct McpConfig {
    #[serde(rename = "mcpServers", default)]
    pub servers: BTreeMap<String, McpServerConfig>,
}

pub struct McpClient {
    pub server: String,
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    pub async fn connect(server: &str, cfg: &McpServerConfig) -> Result<Self, String> {
        let mut cmd = Command::new(&cfg.command);
        cmd.args(&cfg.args)
            .envs(&cfg.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| format!("spawn mcp {server}: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let mut c = Self {
            server: server.to_string(),
            _child: child,
            stdin,
            stdout,
            next_id: 1,
        };
        c.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "rambo", "version": env!("CARGO_PKG_VERSION")}
            }),
        )
        .await?;
        c.notify("notifications/initialized", json!({})).await?;
        Ok(c)
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params});
        let mut line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        self.stdin.flush().await.map_err(|e| e.to_string())
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let mut line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        self.stdin.flush().await.map_err(|e| e.to_string())?;
        loop {
            let mut buf = String::new();
            let n = tokio::time::timeout(Duration::from_secs(30), self.stdout.read_line(&mut buf))
                .await
                .map_err(|_| format!("mcp {} timed out", self.server))?
                .map_err(|e| e.to_string())?;
            if n == 0 {
                return Err(format!("mcp {} exited", self.server));
            }
            let v: Value = match serde_json::from_str(buf.trim()) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(format!("mcp error: {err}"));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    async fn tools(&mut self) -> Result<Vec<ToolDef>, String> {
        let res = self.request("tools/list", json!({})).await?;
        let mut out = Vec::new();
        for t in res.get("tools").and_then(Value::as_array).into_iter().flatten() {
            let name = t.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            out.push(ToolDef {
                name: format!("mcp__{}__{}", self.server, name),
                description: t
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                parameters: t
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
            });
        }
        Ok(out)
    }
}

pub struct McpTool {
    client: Arc<Mutex<McpClient>>,
    def: ToolDef,
    server: String,
}

#[async_trait::async_trait]
impl Tool for McpTool {
    fn def(&self) -> ToolDef {
        self.def.clone()
    }
    async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
        let prefix = format!("mcp__{}__", self.server);
        let name = self.def.name.strip_prefix(&prefix).unwrap_or(&self.def.name);
        let mut c = self.client.lock().await;
        match c
            .request("tools/call", json!({"name": name, "arguments": args}))
            .await
        {
            Ok(res) => {
                let is_error = res.get("isError").and_then(Value::as_bool).unwrap_or(false);
                let mut texts = Vec::new();
                for item in res.get("content").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(t) = item.get("text").and_then(Value::as_str) {
                        texts.push(t.to_string());
                    }
                }
                let content = if texts.is_empty() {
                    res.to_string()
                } else {
                    texts.join("\n")
                };
                if is_error { ToolResult::err(content) } else { ToolResult::ok(content) }
            }
            Err(e) => ToolResult::err(e),
        }
    }
}

/// Connect configured MCP servers and return their tools.
pub async fn load_mcp_tools(paths: &[PathBuf]) -> (Vec<Arc<dyn Tool>>, Vec<String>) {
    let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
    let mut diagnostics = Vec::new();
    for path in paths {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let cfg: McpConfig = match serde_json::from_str(&text) {
            Ok(c) => c,
            Err(e) => {
                diagnostics.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        for (server, scfg) in cfg.servers {
            match McpClient::connect(&server, &scfg).await {
                Ok(mut client) => match client.tools().await {
                    Ok(defs) => {
                        let client = Arc::new(Mutex::new(client));
                        for def in defs {
                            tools.push(Arc::new(McpTool {
                                client: client.clone(),
                                def,
                                server: server.clone(),
                            }));
                        }
                    }
                    Err(e) => diagnostics.push(e),
                },
                Err(e) => diagnostics.push(e),
            }
        }
    }
    (tools, diagnostics)
}

#[allow(dead_code)]
fn _p(_p: &Path) {}
