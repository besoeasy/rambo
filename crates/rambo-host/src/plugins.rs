//! Out-of-process plugin host: newline-delimited JSON-RPC 2.0 over stdio.
//! Manifest: `rambo.toml` with name/version/entry/interpreter.

use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

const STDERR_MAX_BYTES: usize = 8192;
const STDERR_MAX_LINES: usize = 200;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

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

#[derive(Default)]
struct StderrLog {
    lines: VecDeque<String>,
    bytes: usize,
}

impl StderrLog {
    fn push_line(&mut self, line: String) {
        let line = line.trim_end().to_string();
        if line.is_empty() {
            return;
        }
        self.bytes += line.len();
        self.lines.push_back(line);
        while self.lines.len() > STDERR_MAX_LINES || self.bytes > STDERR_MAX_BYTES {
            if let Some(old) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.len());
            } else {
                break;
            }
        }
    }

    fn tail(&self, max_lines: usize) -> Option<String> {
        if self.lines.is_empty() {
            return None;
        }
        let start = self.lines.len().saturating_sub(max_lines);
        Some(self.lines.iter().skip(start).cloned().collect::<Vec<_>>().join(" | "))
    }
}

async fn drain_stderr<R: tokio::io::AsyncRead + Unpin>(reader: R, log: Arc<Mutex<StderrLog>>) {
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        log.lock().await.push_line(line);
    }
}

fn validate_name(kind: &str, name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("{kind} name is empty"));
    }
    if name == "." || name == ".." {
        return Err(format!("{kind} name {name:?} is not allowed"));
    }
    let ok = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !ok {
        return Err(format!(
            "{kind} name {name:?} contains invalid characters (allowed: A-Z a-z 0-9 _ - .)"
        ));
    }
    Ok(())
}

pub struct PluginClient {
    pub name: String,
    source: String,
    version: String,
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr: Arc<Mutex<StderrLog>>,
    next_id: u64,
    dead: bool,
}

impl PluginClient {
    pub async fn spawn(
        manifest: &PluginManifest,
        dir: &Path,
        python_bin: Option<&Path>,
        source: &Path,
    ) -> Result<Self, String> {
        validate_name("plugin", &manifest.name)?;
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
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn plugin {} ({}): {e}", manifest.name, source.display()))?;
        let stdin = child.stdin.take().ok_or_else(|| format!("plugin {}: no stdin", manifest.name))?;
        let stdout = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| format!("plugin {}: no stdout", manifest.name))?,
        );
        let stderr = Arc::new(Mutex::new(StderrLog::default()));
        if let Some(err) = child.stderr.take() {
            tokio::spawn(drain_stderr(err, stderr.clone()));
        }
        let mut client = Self {
            name: manifest.name.clone(),
            source: source.display().to_string(),
            version: manifest.version.clone(),
            child,
            stdin: Some(stdin),
            stdout,
            stderr,
            next_id: 1,
            dead: false,
        };
        client
            .request(
                "initialize",
                json!({"protocol": manifest.protocol, "name": "rambo"}),
            )
            .await
            .map_err(|e| format!("plugin {} ({}): {e}", manifest.name, source.display()))?;
        Ok(client)
    }

    fn meta(&self) -> String {
        if self.version.is_empty() {
            format!("{} ({})", self.name, self.source)
        } else {
            format!("{} v{} ({})", self.name, self.version, self.source)
        }
    }

    async fn stderr_tail(&self) -> Option<String> {
        self.stderr.lock().await.tail(6)
    }

    async fn exit_detail(&mut self) -> String {
        match self.child.try_wait() {
            Ok(Some(status)) => format!("exited with {status}"),
            Ok(None) => "process still running".to_string(),
            Err(e) => format!("process status unavailable: {e}"),
        }
    }

    async fn diagnostic(&mut self, context: &str) -> String {
        let exit = self.exit_detail().await;
        match self.stderr_tail().await {
            Some(stderr) => format!("{context} [{}, {exit}; stderr: {stderr}]", self.meta()),
            None => format!("{context} [{}, {exit}]", self.meta()),
        }
    }

    fn mark_dead(&mut self, reason: &str) {
        self.dead = true;
        let _ = reason;
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        if self.dead {
            return Err(self.diagnostic("plugin is not running").await);
        }
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let mut line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
        line.push('\n');

        let Some(stdin) = self.stdin.as_mut() else {
            self.mark_dead("stdin closed");
            return Err(self.diagnostic("plugin stdin is closed").await);
        };
        if let Err(e) = stdin.write_all(line.as_bytes()).await {
            self.mark_dead("write failed");
            return Err(self.diagnostic(&format!("plugin stdin write failed: {e}")).await);
        }
        if let Err(e) = stdin.flush().await {
            self.mark_dead("flush failed");
            return Err(self.diagnostic(&format!("plugin stdin flush failed: {e}")).await);
        }

        loop {
            let mut buf = String::new();
            let read = tokio::time::timeout(REQUEST_TIMEOUT, self.stdout.read_line(&mut buf)).await;
            let n = match read {
                Ok(Ok(n)) => n,
                Ok(Err(e)) => {
                    self.mark_dead("stdout read failed");
                    return Err(self.diagnostic(&format!("plugin stdout read failed: {e}")).await);
                }
                Err(_) => {
                    self.mark_dead("timed out");
                    return Err(self
                        .diagnostic(&format!("plugin timed out after {}s waiting for {method}", REQUEST_TIMEOUT.as_secs()))
                        .await);
                }
            };
            if n == 0 {
                self.mark_dead("exited");
                return Err(self.diagnostic(&format!("plugin exited while waiting for {method}")).await);
            }
            let v: Value = match serde_json::from_str(buf.trim()) {
                Ok(v) => v,
                Err(_) => continue, // ignore non-JSON/noise lines on stdout
            };
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = v.get("error") {
                    return Err(format!("plugin error: {err}"));
                }
                return Ok(v.get("result").cloned().unwrap_or(Value::Null));
            }
        }
    }

    pub async fn shutdown(&mut self) {
        if self.dead {
            return;
        }
        // Best-effort graceful shutdown: close stdin, then wait briefly before kill.
        self.stdin.take();
        let wait = tokio::time::timeout(SHUTDOWN_TIMEOUT, self.child.wait()).await;
        match wait {
            Ok(Ok(_)) => {}
            Ok(Err(_)) | Err(_) => {
                let _ = self.child.start_kill();
                let _ = tokio::time::timeout(Duration::from_secs(1), self.child.wait()).await;
            }
        }
        self.dead = true;
    }

    pub async fn tools(&mut self) -> Result<Vec<ToolDef>, String> {
        let res = self.request("tools/list", json!({})).await?;
        let mut out = Vec::new();
        if let Some(arr) = res.get("tools").and_then(Value::as_array) {
            for t in arr {
                let name = t.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                validate_name("tool", &name)
                    .map_err(|e| format!("plugin {} ({}): {e}", self.name, self.source))?;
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

impl Drop for PluginClient {
    fn drop(&mut self) {
        // kill_on_drop is set, but make intent explicit.
        let _ = self.child.start_kill();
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
    let mut seen_tools: HashSet<String> = HashSet::new();
    let mut seen_plugin_names: HashSet<String> = HashSet::new();

    for dir in dirs {
        for manifest_path in find_manifests(dir) {
            let source = manifest_path.display().to_string();
            let Ok(text) = std::fs::read_to_string(&manifest_path) else {
                diagnostics.push(format!("{source}: failed to read manifest"));
                continue;
            };
            let manifest: PluginManifest = match toml::from_str(&text) {
                Ok(m) => m,
                Err(e) => {
                    diagnostics.push(format!("{source}: bad manifest: {e}"));
                    continue;
                }
            };
            if let Err(e) = validate_name("plugin", &manifest.name) {
                diagnostics.push(format!("{source}: {e}"));
                continue;
            }
            if !seen_plugin_names.insert(manifest.name.clone()) {
                diagnostics.push(format!(
                    "{source}: duplicate plugin name {:?}; skipping (already loaded)",
                    manifest.name
                ));
                continue;
            }
            let plugin_dir = manifest_path.parent().unwrap_or(dir);
            match PluginClient::spawn(&manifest, plugin_dir, python_bin, &manifest_path).await {
                Ok(mut client) => match client.tools().await {
                    Ok(defs) => {
                        let label = if manifest.version.is_empty() {
                            format!("{} ({source})", manifest.name)
                        } else {
                            format!("{} v{} ({source})", manifest.name, manifest.version)
                        };
                        let client = Arc::new(Mutex::new(client));
                        for def in defs {
                            if !seen_tools.insert(def.name.clone()) {
                                diagnostics.push(format!(
                                    "{label}: duplicate tool name {:?}; skipping",
                                    def.name
                                ));
                                continue;
                            }
                            tools.push(Arc::new(PluginTool {
                                client: client.clone(),
                                def,
                            }));
                        }
                    }
                    Err(e) => diagnostics.push(format!("plugin {} ({source}): {e}", manifest.name)),
                },
                Err(e) => diagnostics.push(e),
            }
        }
    }
    PluginLoad { tools, diagnostics }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names() {
        assert!(validate_name("plugin", "hello").is_ok());
        assert!(validate_name("plugin", "math-1.2").is_ok());
        assert!(validate_name("plugin", "").is_err());
        assert!(validate_name("plugin", "../x").is_err());
        assert!(validate_name("plugin", "bad/name").is_err());
        assert!(validate_name("tool", "greet").is_ok());
        assert!(validate_name("tool", "bad name").is_err());
    }

    #[tokio::test]
    async fn rejects_duplicate_tool_names() {
        let root = std::env::temp_dir().join(format!("rambo-plugin-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = root.join("p");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("rambo.toml"), "name=\"p\"\nversion=\"0.1.0\"\nprotocol=1\nentry=\"plugin.py\"\ninterpreter=\"python3\"\n").unwrap();
        std::fs::write(p.join("plugin.py"), r#"import sys,json
for line in sys.stdin:
    m=json.loads(line); i=m.get('id'); meth=m.get('method')
    if meth=='initialize': r={'ok':True}
    elif meth=='tools/list': r={'tools':[{'name':'dup','description':'a','parameters':{'type':'object'}},{'name':'dup','description':'b','parameters':{'type':'object'}}]}
    elif meth=='tools/call': r={'content':'ok'}
    else: r={}
    print(json.dumps({'jsonrpc':'2.0','id':i,'result':r}), flush=True)
"#).unwrap();
        let loaded = load_plugins(&[root.clone()], None).await;
        assert_eq!(loaded.tools.len(), 1);
        assert!(loaded.diagnostics.iter().any(|d| d.contains("duplicate tool name")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
