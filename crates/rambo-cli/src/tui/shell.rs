//! `!` shell mode runner for the TUI.

use std::path::PathBuf;
use std::time::Duration;
use tokio::process::Command;

const TIMEOUT_SECS: u64 = 120;
const MAX_OUTPUT_CHARS: usize = 40_000;

pub struct ShellResult {
    pub command: String,
    pub output: String,
    pub exit_code: i32,
    pub success: bool,
}

pub async fn run(project: PathBuf, command: String) -> ShellResult {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "sh".into());
    let fut = Command::new(&shell)
        .arg("-c")
        .arg(&command)
        .current_dir(&project)
        .output();
    match tokio::time::timeout(Duration::from_secs(TIMEOUT_SECS), fut).await {
        Ok(Ok(out)) => {
            let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
            let err = String::from_utf8_lossy(&out.stderr);
            if !err.trim().is_empty() {
                if !combined.is_empty() && !combined.ends_with('\n') {
                    combined.push('\n');
                }
                combined.push_str(&err);
            }
            ShellResult {
                command,
                output: cap_text(combined.trim_end()),
                exit_code: out.status.code().unwrap_or(-1),
                success: out.status.success(),
            }
        }
        Ok(Err(e)) => ShellResult {
            command,
            output: format!("failed to run shell: {e}"),
            exit_code: -1,
            success: false,
        },
        Err(_) => ShellResult {
            command,
            output: format!("command timed out after {TIMEOUT_SECS}s"),
            exit_code: -1,
            success: false,
        },
    }
}

fn cap_text(s: &str) -> String {
    if s.chars().count() <= MAX_OUTPUT_CHARS {
        return s.to_string();
    }
    let mut out: String = s.chars().take(MAX_OUTPUT_CHARS).collect();
    out.push_str("\n... [output truncated]");
    out
}
