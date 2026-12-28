use serde_json::{Value, json};

pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_FILE_LINES: usize = 4000;

pub fn arg_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(|s| s.to_string())
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… (truncated, {} bytes total)", &s[..end], s.len())
}

pub fn line_count(s: &str) -> usize {
    if s.is_empty() {
        0
    } else {
        s.lines().count()
    }
}

/// Warn per core instructions: anything over 500 lines becomes a module.
pub fn module_hint(lines: usize) -> String {
    if lines > 500 {
        format!("\n\n[hint] File is {lines} lines (>500): consider splitting into a module/component.")
    } else {
        String::new()
    }
}

pub fn text_result(s: String) -> Value {
    json!({"type": "text", "text": s})
}

use rambo_agent::ToolContext;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

/// PATH for agent commands: bundled bin first, then the user's PATH.
pub fn agent_path(ctx: &ToolContext) -> String {
    let mut parts: Vec<String> = ctx
        .extra_bin
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    if let Ok(p) = std::env::var("PATH") {
        parts.push(p);
    }
    parts.join(":")
}

/// Run a program with args, timeout, captured output. Returns (success, combined output).
pub async fn run_program(
    program: &str,
    args: &[&str],
    ctx: &ToolContext,
    timeout_secs: u64,
) -> (bool, String) {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .current_dir(&ctx.cwd)
        .env("PATH", agent_path(ctx))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let fut = cmd.output();
    match tokio::time::timeout(Duration::from_secs(timeout_secs), fut).await {
        Ok(Ok(out)) => {
            let mut s = String::new();
            s.push_str(&String::from_utf8_lossy(&out.stdout));
            if !out.stderr.is_empty() {
                if !s.is_empty() && !s.ends_with('\n') {
                    s.push('\n');
                }
                s.push_str(&String::from_utf8_lossy(&out.stderr));
            }
            (out.status.success(), truncate(&s, MAX_OUTPUT_BYTES))
        }
        Ok(Err(e)) => (false, format!("failed to run {program}: {e}")),
        Err(_) => (false, format!("{program} timed out after {timeout_secs}s")),
    }
}

pub fn resolve_bin(ctx: &ToolContext, name: &str) -> Option<PathBuf> {
    for dir in &ctx.extra_bin {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}
