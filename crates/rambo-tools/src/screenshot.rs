//! Screenshot capture tool for Linux desktops.

use crate::util::run_program;
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn default_path() -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("rambo-screenshot-{ts}.png"))
}

fn which(name: &str) -> bool {
    std::process::Command::new("sh")
        .args(["-lc", &format!("command -v {name} >/dev/null 2>&1")])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub struct ScreenshotTool;

#[async_trait::async_trait]
impl Tool for ScreenshotTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "screenshot".into(),
            description: "Capture a screenshot on Linux and save it to a file. Tries available tools (grim, gnome-screenshot, scrot, import/ImageMagick, maim). Returns the saved file path.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Output path (default: temp png file)"},
                    "mode": {"type": "string", "enum": ["screen", "window"], "description": "Capture mode (default: screen). Window capture depends on available tool."},
                    "delay_seconds": {"type": "integer", "description": "Optional delay before capture (0-10, default 0)"}
                }
            }),
        }
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let path = if let Some(p) = args.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            crate::resolve(&ctx.cwd, p)
        } else {
            default_path()
        };
        let mode = args
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("screen")
            .trim()
            .to_ascii_lowercase();
        if mode != "screen" && mode != "window" {
            return ToolResult::err("mode must be 'screen' or 'window'");
        }
        let delay = args
            .get("delay_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(10);

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = tokio::fs::create_dir_all(parent).await {
                    return ToolResult::err(format!("create parent dir failed: {e}"));
                }
            }
        }

        let path_s = path.to_string_lossy().to_string();
        // (program, args, supports_window)
        let candidates: Vec<(&str, Vec<String>, bool)> = vec![
            ("grim", vec![path_s.clone()], false),
            ("gnome-screenshot", {
                let mut v = vec!["-f".to_string(), path_s.clone()];
                if mode == "window" { v.insert(0, "-w".to_string()); }
                if delay > 0 { v.push("-d".to_string()); v.push(delay.to_string()); }
                v
            }, true),
            ("scrot", {
                let mut v = Vec::new();
                if mode == "window" { v.push("-u".to_string()); }
                if delay > 0 { v.push("-d".to_string()); v.push(delay.to_string()); }
                v.push(path_s.clone());
                v
            }, true),
            ("maim", {
                let mut v = Vec::new();
                if delay > 0 { v.push("-d".to_string()); v.push(delay.to_string()); }
                // window mode: maim -i $(xdotool getactivewindow) is messy; fallback to screen
                v.push(path_s.clone());
                v
            }, false),
            ("import", {
                let mut v = Vec::new();
                if mode == "screen" { v.push("-window".to_string()); v.push("root".to_string()); }
                v.push(path_s.clone());
                v
            }, true),
        ];

        let mut tried: Vec<String> = Vec::new();
        for (prog, argv, supports_window) in &candidates {
            if !which(prog) {
                continue;
            }
            if mode == "window" && !supports_window {
                continue;
            }
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            // Some tools don't like delay arg position; we pass as-is.
            let (ok, out) = run_program(prog, &refs, ctx, 30 + delay).await;
            if ok && path.exists() {
                let meta = tokio::fs::metadata(&path).await.ok();
                let size = meta.map(|m| m.len()).unwrap_or(0);
                return ToolResult::ok(format!(
                    "Screenshot saved to: {}\nBytes: {}\nTool: {}",
                    path.display(),
                    size,
                    prog
                ));
            }
            tried.push(format!("{prog}: {}", out.trim()));
            // Clean up failed/empty file
            let _ = tokio::fs::remove_file(&path).await;
        }

        if tried.is_empty() {
            return ToolResult::err(
                "No screenshot tool found. Install one of: grim (Wayland), gnome-screenshot, scrot, maim, imagemagick (import).",
            );
        }
        ToolResult::err(format!(
            "Screenshot failed. Tried:\n{}",
            tried.join("\n")
        ))
    }
}
