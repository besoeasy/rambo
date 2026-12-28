use crate::util::{arg_str, resolve_bin, run_program};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::process::Command;

pub const CANDIDATE_TOOLS: &[&str] = &[
    "rg", "fd", "fdfind", "jq", "yq", "curl", "aria2c", "ffmpeg", "ffprobe", "sqlite3", "zstd",
    "bat", "pandoc", "python3", "git", "gh", "node", "npm", "bun", "cargo", "rustc", "go", "gcc",
    "clang", "clangd", "make", "cmake", "docker", "podman", "kubectl", "systemctl", "journalctl",
    "ss", "ip", "rust-analyzer", "gopls", "pyright", "tsc", "bash", "zsh", "fish", "nvim",
    "code", "ssh", "curl", "wget", "tar", "zip", "unzip", "7z", "duckdb", "uv",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HostTool {
    pub name: String,
    pub path: String,
    pub version: String,
    pub bundled: bool,
}

/// Scan host + bundled directories for available tools and versions.
pub fn scan_host_tools(ctx: &ToolContext) -> Vec<HostTool> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for name in CANDIDATE_TOOLS {
        if !seen.insert(name.to_string()) {
            continue;
        }
        // Bundled binaries are always in extra_bin; host resolution is separate.
        let mut bundled = false;
        let mut path = None;
        for dir in &ctx.extra_bin {
            let p = dir.join(name);
            if p.is_file() {
                bundled = true;
                path = Some(p);
                break;
            }
        }
        if path.is_none() {
            path = resolve_bin(ctx, name);
        }
        let Some(p) = path else { continue };
        let version = tool_version(name, &p);
        out.push(HostTool {
            name: name.to_string(),
            path: p.to_string_lossy().to_string(),
            version,
            bundled,
        });
    }
    out
}

pub fn tool_version(name: &str, path: &std::path::Path) -> String {
    let args: &[&str] = match name {
        "go" => &["version"],
        "ssh" => &["-V"],
        _ => &["--version"],
    };
    let out = Command::new(path).args(args).output();
    match out {
        Ok(o) if o.status.success() || !o.stdout.is_empty() || !o.stderr.is_empty() => {
            let s = String::from_utf8_lossy(&o.stdout).to_string()
                + &String::from_utf8_lossy(&o.stderr);
            s.lines()
                .next()
                .unwrap_or("")
                .trim()
                .chars()
                .take(120)
                .collect()
        }
        _ => String::new(),
    }
}

pub fn detect_package_manager() -> Option<&'static str> {
    for m in ["apt-get", "dnf", "pacman", "zypper", "apk"] {
        if which(m).is_some() {
            return Some(m);
        }
    }
    None
}

fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Package name for a tool under a given package manager.
pub fn package_name(mgr: &str, tool: &str) -> String {
    let deb = match tool {
        "rg" => "ripgrep",
        "fd" => "fd-find",
        "bat" => "bat",
        "yq" => "yq",
        "aria2c" => "aria2",
        "python3" => "python3",
        "ffmpeg" | "ffprobe" => "ffmpeg",
        "sqlite3" => "sqlite3",
        "gh" | "node" | "npm" | "bun" | "cargo" | "go" | "docker" | "podman" | "clangd"
        | "clang" | "make" | "cmake" | "jq" | "zstd" | "pandoc" | "curl" | "git" | "uv"
        | "rust-analyzer" | "gopls" | "kubectl" | "7z" => tool,
        other => other,
    };
    let rpm = match tool {
        "rg" => "ripgrep",
        "fd" | "fdfind" => "fd-find",
        "bat" => "bat",
        "aria2c" => "aria2",
        "sqlite3" => "sqlite",
        "7z" => "p7zip",
        _ => deb,
    };
    let arch = match tool {
        "rg" => "ripgrep",
        "fd" | "fdfind" => "fd",
        "bat" => "bat",
        "aria2c" => "aria2",
        "sqlite3" => "sqlite",
        "7z" => "p7zip",
        _ => deb,
    };
    match mgr {
        "dnf" => rpm.to_string(),
        "pacman" => arch.to_string(),
        _ => deb.to_string(),
    }
}

/// One-line install command for the user's distro.
pub fn install_command(tool: &str) -> Option<String> {
    let mgr = detect_package_manager()?;
    let pkg = package_name(mgr, tool);
    Some(match mgr {
        "apt-get" => format!("sudo apt-get update && sudo apt-get install -y {pkg}"),
        "dnf" => format!("sudo dnf install -y {pkg}"),
        "pacman" => format!("sudo pacman -S --noconfirm {pkg}"),
        "zypper" => format!("sudo zypper install -y {pkg}"),
        "apk" => format!("sudo apk add {pkg}"),
        _ => format!("install {pkg}"),
    })
}

// ---------- tools ----------

pub struct SystemInfoTool;

#[async_trait::async_trait]
impl Tool for SystemInfoTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "system_info".into(),
            description: "Inspect host: distro, kernel, uptime, memory, disk, load.".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn execute(&self, _a: &Value, ctx: &ToolContext) -> ToolResult {
        let mut out = String::new();
        out.push_str("== os-release ==\n");
        out.push_str(&fs::read_to_string("/etc/os-release").unwrap_or_default());
        let (_, kernel) = run_program("uname", &["-srmo"], ctx, 5).await;
        out.push_str(&format!("\n== kernel ==\n{kernel}\n"));
        let (_, up) = run_program("uptime", &[], ctx, 5).await;
        out.push_str(&format!("\n== uptime/load ==\n{up}\n"));
        let (_, mem) = run_program("free", &["-h"], ctx, 5).await;
        out.push_str(&format!("\n== memory ==\n{mem}\n"));
        let (_, df) = run_program("df", &["-hT", "-x", "tmpfs", "-x", "squashfs"], ctx, 5).await;
        out.push_str(&format!("\n== disk ==\n{df}\n"));
        ToolResult::ok(out)
    }
}

pub struct ProcessesTool;

#[async_trait::async_trait]
impl Tool for ProcessesTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "processes".into(),
            description: "List top processes by CPU/memory.".into(),
            parameters: json!({"type": "object", "properties": {
                "sort": {"type": "string", "description": "cpu (default) or mem"},
                "pattern": {"type": "string", "description": "optional name filter (ps -C pattern)"}
            }}),
        }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let sort = if arg_str(args, "sort").as_deref() == Some("mem") { "-mem" } else { "-cpu" };
        let mut argv: Vec<&str> = vec!["eo", "pid,user,comm,%cpu,%mem,etime", "--sort", sort];
        let pattern = arg_str(args, "pattern");
        if let Some(p) = &pattern {
            argv.push("-C");
            argv.push(p);
        }
        let (_, out) = run_program("ps", &argv, ctx, 10).await;
        ToolResult::ok(out)
    }
}

pub struct JournalTool;

#[async_trait::async_trait]
impl Tool for JournalTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "journal".into(),
            description: "Read systemd journal logs (unit, lines, priority).".into(),
            parameters: json!({"type": "object", "properties": {
                "unit": {"type": "string"},
                "lines": {"type": "integer", "description": "default 100"},
                "priority": {"type": "string", "description": "e.g. err, warning"},
                "since": {"type": "string", "description": "e.g. -1h"}
            }}),
        }
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(100).clamp(1, 2000);
        let ns = format!("-n{lines}");
        let mut argv: Vec<String> = vec!["--no-pager".into(), ns];
        if let Some(u) = arg_str(args, "unit") {
            argv.push("-u".into());
            argv.push(u);
        }
        if let Some(p) = arg_str(args, "priority") {
            argv.push("-p".into());
            argv.push(p);
        }
        if let Some(s) = arg_str(args, "since") {
            argv.push("--since".into());
            argv.push(s);
        }
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let (ok, out) = run_program("journalctl", &refs, ctx, 20).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct ServicesTool;

#[async_trait::async_trait]
impl Tool for ServicesTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "services".into(),
            description: "Inspect systemd services: failed units, one unit status, or list units.".into(),
            parameters: json!({"type": "object", "properties": {
                "action": {"type": "string", "description": "failed (default), status, list"},
                "unit": {"type": "string"}
            }}),
        }
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let action = arg_str(args, "action").unwrap_or_else(|| "failed".into());
        match action.as_str() {
            "status" => {
                let Some(unit) = arg_str(args, "unit") else {
                    return ToolResult::err("status needs unit");
                };
                let (ok, out) = run_program("systemctl", &["status", "--no-pager", "-l", &unit], ctx, 15).await;
                if ok { ToolResult::ok(out) } else { ToolResult::ok(out) }
            }
            "list" => {
                let (ok, out) = run_program("systemctl", &["list-units", "--type=service", "--no-pager", "--all"], ctx, 15).await;
                if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
            }
            _ => {
                let (ok, out) = run_program("systemctl", &["--failed", "--no-pager", "--plain"], ctx, 15).await;
                if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
            }
        }
    }
}

pub struct NetworkTool;

#[async_trait::async_trait]
impl Tool for NetworkTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "network".into(),
            description: "Inspect network: listening ports, interfaces/addresses, routes.".into(),
            parameters: json!({"type": "object", "properties": {
                "action": {"type": "string", "description": "ports (default), addrs, routes"}
            }}),
        }
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let action = arg_str(args, "action").unwrap_or_else(|| "ports".into());
        let argv: Vec<&str> = match action.as_str() {
            "addrs" => vec!["addr"],
            "routes" => vec!["route"],
            _ => vec!["-tulpn"],
        };
        let (ok, out) = run_program("ss", &argv, ctx, 10).await;
        if ok { ToolResult::ok(out) } else { ToolResult::err(out) }
    }
}

pub struct ListToolsTool;

#[async_trait::async_trait]
impl Tool for ListToolsTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "list_tools".into(),
            description: "List tools available on this computer (bundled + host installed) with paths and versions.".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn execute(&self, _args: &Value, ctx: &ToolContext) -> ToolResult {
        let tools = scan_host_tools(ctx);
        let mut out = String::new();
        for t in tools {
            let tag = if t.bundled { "bundled" } else { "host" };
            out.push_str(&format!("{:<16} {:<8} {} {}\n", t.name, tag, t.version, t.path));
        }
        ToolResult::ok(out)
    }
}

pub struct InstallTool;

#[async_trait::async_trait]
impl Tool for InstallTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "install_tool".into(),
            description: "Ensure a tool is installed. If missing, returns a one-liner install command for the user to run and pauses so the user can run it; rescan tools afterwards.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"name": {"type": "string"}},
                "required": ["name"]
            }),
        }
    }
    fn sequential(&self) -> bool {
        true
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(name) = arg_str(args, "name") else {
            return ToolResult::err("missing name");
        };
        if let Some(p) = resolve_bin(ctx, &name) {
            return ToolResult::ok(format!("{name} already available at {}", p.display()));
        }
        match install_command(&name) {
            Some(cmd) => ToolResult::install(
                name.clone(),
                cmd.clone(),
                format!("{name} is not installed. Run this one-liner, then Rambo will rescan:\n{cmd}"),
            ),
            None => ToolResult::install(
                name.clone(),
                format!("install {name}"),
                format!("{name} is not installed and no known package manager was detected. Install it and rescan."),
            ),
        }
    }
}
