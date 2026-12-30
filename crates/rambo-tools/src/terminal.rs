//! Persistent PTY terminal sessions for interactive shells, REPLs, dev
//! servers, and background commands.

use crate::util::{arg_str, truncate, MAX_OUTPUT_BYTES};
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MAX_BUFFER_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct TerminalSessionInfo {
    pub id: String,
    pub command: String,
    pub cwd: String,
    pub log_path: String,
    pub pid: Option<u32>,
    pub running: bool,
    pub exit_code: Option<u32>,
    pub bytes: u64,
}

pub struct TerminalManager {
    sessions: Arc<Mutex<HashMap<String, Arc<PtySession>>>>,
    next_id: Arc<AtomicU64>,
}

impl TerminalManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn list(&self) -> Vec<TerminalSessionInfo> {
        let mut items: Vec<TerminalSessionInfo> = self
            .sessions
            .lock()
            .unwrap()
            .values()
            .map(|s| s.info())
            .collect();
        items.sort_by(|a, b| a.id.cmp(&b.id));
        items
    }

    pub fn snapshot(&self, id: &str, cursor: u64) -> Option<TerminalSessionInfoSnapshot> {
        self.sessions.lock().unwrap().get(id).map(|s| {
            let snap = s.snapshot(cursor);
            let info = s.info();
            TerminalSessionInfoSnapshot { info, output: snap.output, cursor: snap.cursor, dropped_since_cursor: snap.dropped_since_cursor }
        })
    }

    pub fn kill(&self, id: &str) -> Result<TerminalSessionInfo, String> {
        let s = self.sessions.lock().unwrap().get(id).cloned().ok_or_else(|| format!("unknown session_id: {id}"))?;
        let _ = s.send(b"\x03");
        {
            let mut child = s.child.lock().unwrap();
            if s.state.lock().unwrap().running {
                let _ = child.kill();
            }
        }
        Ok(s.info())
    }
}

impl Default for TerminalManager {
    fn default() -> Self { Self::new() }
}

#[derive(Clone, Debug)]
pub struct TerminalSessionInfoSnapshot {
    pub info: TerminalSessionInfo,
    pub output: String,
    pub cursor: u64,
    pub dropped_since_cursor: bool,
}

pub struct TerminalTool {
    manager: Arc<TerminalManager>,
}

impl TerminalTool {
    pub fn new() -> Self {
        Self { manager: Arc::new(TerminalManager::new()) }
    }
    pub fn with_manager(manager: Arc<TerminalManager>) -> Self {
        Self { manager }
    }
    pub fn manager(&self) -> Arc<TerminalManager> {
        self.manager.clone()
    }
}

impl Default for TerminalTool {
    fn default() -> Self {
        Self::new()
    }
}

struct SessionState {
    output: VecDeque<u8>,
    dropped: u64,
    total: u64,
    running: bool,
    exit_code: Option<u32>,
}

struct PtySession {
    id: String,
    command: String,
    cwd: String,
    log_path: String,
    pid: Option<u32>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    state: Mutex<SessionState>,
}

struct Snapshot {
    running: bool,
    cursor: u64,
    output: String,
    dropped_since_cursor: bool,
}

impl PtySession {
    fn info(&self) -> TerminalSessionInfo {
        let st = self.state.lock().unwrap();
        TerminalSessionInfo {
            id: self.id.clone(),
            command: self.command.clone(),
            cwd: self.cwd.clone(),
            log_path: self.log_path.clone(),
            pid: self.pid,
            running: st.running,
            exit_code: st.exit_code,
            bytes: st.total,
        }
    }

    fn snapshot(&self, cursor: u64) -> Snapshot {
        let state = self.state.lock().unwrap();
        let start = if cursor < state.dropped {
            state.dropped
        } else if cursor > state.total {
            state.total
        } else {
            cursor
        };
        let skip = (start.saturating_sub(state.dropped)) as usize;
        let bytes: Vec<u8> = state.output.iter().skip(skip).copied().collect();
        let raw = String::from_utf8_lossy(&bytes);
        Snapshot {
            running: state.running,
            cursor: state.total,
            output: clean_output(&raw),
            dropped_since_cursor: cursor < state.dropped,
        }
    }

    fn status_text(&self) -> String {
        let st = self.state.lock().unwrap();
        format!(
            "session_id: {}\ncommand: {}\ncwd: {}\nlog: {}\npid: {}\nrunning: {}\nexit_code: {}\nbytes: {}",
            self.id,
            self.command,
            self.cwd,
            self.log_path,
            self.pid
                .map(|p| p.to_string())
                .unwrap_or_else(|| "none".into()),
            st.running,
            st.exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "none".into()),
            st.total
        )
    }

    fn format_snapshot(&self, snap: Snapshot, extra: Option<&str>) -> String {
        let mut out = self.status_text();
        if let Some(extra) = extra {
            out.push('\n');
            out.push_str(extra);
        }
        out.push_str(&format!("\ncursor: {}", snap.cursor));
        if snap.dropped_since_cursor {
            out.push_str("\noutput_truncated: true");
        }
        out.push_str("\noutput:\n");
        out.push_str(&snap.output);
        if !snap.output.ends_with('\n') && !snap.output.is_empty() {
            out.push('\n');
        }
        truncate(&out, MAX_OUTPUT_BYTES)
    }

    fn send(&self, bytes: &[u8]) -> std::io::Result<()> {
        let mut w = self.writer.lock().unwrap();
        w.write_all(bytes)?;
        w.flush()
    }
}

#[async_trait::async_trait]
impl Tool for TerminalTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "terminal".into(),
            description: "Persistent PTY terminal sessions. Actions: start (command optional; default interactive shell), send (input + enter), poll (incremental output from cursor), wait (for exit/timeout, incremental output), kill, list. Keep session_id to reuse; output includes cursor for next poll.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {"type": "string", "description": "start | send | poll | wait | kill | list"},
                    "session_id": {"type": "string"},
                    "command": {"type": "string", "description": "Command line for start (optional)"},
                    "cwd": {"type": "string", "description": "Working directory for start (optional)"},
                    "input": {"type": "string", "description": "Text to write for send"},
                    "enter": {"type": "boolean", "description": "Append newline for send (default true)"},
                    "timeout": {"type": "integer", "description": "Timeout seconds for wait (default 30, max 300)"},
                    "wait_ms": {"type": "integer", "description": "Optional wait for output in poll (default 100, max 5000)"},
                    "cursor": {"type": "integer", "description": "Next output cursor from previous response"}
                },
                "required": ["action"]
            }),
        }
    }

    fn sequential(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let action = arg_str(args, "action").unwrap_or_else(|| "poll".into());
        match action.as_str() {
            "start" => self.start(args, ctx),
            "send" => self.send_action(args),
            "poll" => self.poll_action(args).await,
            "wait" => self.wait_action(args).await,
            "kill" => self.kill_action(args),
            "list" => self.list_action(),
            other => ToolResult::err(format!("unknown terminal action: {other}")),
        }
    }
}

impl TerminalTool {
    fn start(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let cwd = if let Some(c) = arg_str(args, "cwd") {
            crate::resolve(&ctx.cwd, &c)
        } else {
            ctx.cwd.clone()
        };
        let command = arg_str(args, "command").unwrap_or_default();
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "bash".into());
        let mut cmd = CommandBuilder::new(&shell);
        if command.trim().is_empty() {
            cmd.arg("-l");
        } else {
            cmd.arg("-lc");
            cmd.arg(&command);
        }
        cmd.cwd(&cwd);
        let mut local_ctx = ctx.clone();
        local_ctx.cwd = cwd.clone();
        cmd.env("PATH", crate::util::agent_path(&local_ctx));
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLUMNS", "120");
        cmd.env("LINES", "40");

        let pty = native_pty_system();
        let pair = match pty.openpty(PtySize {
            rows: 40,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            Ok(p) => p,
            Err(e) => return ToolResult::err(format!("openpty: {e}")),
        };
        let child = match pair.slave.spawn_command(cmd) {
            Ok(c) => c,
            Err(e) => return ToolResult::err(format!("spawn: {e}")),
        };
        let pid = child.process_id();
        let mut reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(e) => return ToolResult::err(format!("pty reader: {e}")),
        };
        let writer = match pair.master.take_writer() {
            Ok(w) => w,
            Err(e) => return ToolResult::err(format!("pty writer: {e}")),
        };
        let id = format!("term-{}", self.manager.next_id.fetch_add(1, Ordering::SeqCst));
        let log_dir = ctx.rambo_home.join("terminal");
        let _ = std::fs::create_dir_all(&log_dir);
        let log_path = log_dir.join(format!("{id}.log"));
        let log_path_text = log_path.display().to_string();
        let mut log_file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .ok();
        let child = Arc::new(Mutex::new(child));
        let session = Arc::new(PtySession {
            id: id.clone(),
            command: if command.trim().is_empty() {
                format!("{shell} (interactive)")
            } else {
                command
            },
            cwd: cwd.display().to_string(),
            log_path: log_path_text,
            pid,
            writer: Mutex::new(writer),
            child: child.clone(),
            state: Mutex::new(SessionState {
                output: VecDeque::new(),
                dropped: 0,
                total: 0,
                running: true,
                exit_code: None,
            }),
        });
        let reader_session = session.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Some(f) = &mut log_file {
                            let _ = f.write_all(&buf[..n]);
                            let _ = f.flush();
                        }
                        let mut st = reader_session.state.lock().unwrap();
                        for b in &buf[..n] {
                            st.output.push_back(*b);
                            st.total += 1;
                        }
                        while st.output.len() > MAX_BUFFER_BYTES {
                            st.output.pop_front();
                            st.dropped += 1;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        let wait_session = session.clone();
        thread::spawn(move || loop {
            let status = {
                let mut ch = child.lock().unwrap();
                ch.try_wait()
            };
            match status {
                Ok(Some(status)) => {
                    let mut st = wait_session.state.lock().unwrap();
                    st.running = false;
                    st.exit_code = Some(status.exit_code());
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(40)),
                Err(_) => {
                    let mut st = wait_session.state.lock().unwrap();
                    st.running = false;
                    break;
                }
            }
        });
        self.manager.sessions
            .lock()
            .unwrap()
            .insert(id, session.clone());

        // Give quick commands a moment to produce initial output/exit state.
        thread::sleep(Duration::from_millis(120));
        let snap = session.snapshot(0);
        ToolResult::ok(session.format_snapshot(snap, None))
    }

    fn get_session(&self, args: &Value) -> Result<Arc<PtySession>, ToolResult> {
        let Some(id) = arg_str(args, "session_id") else {
            return Err(ToolResult::err("missing session_id"));
        };
        self.manager.sessions
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| ToolResult::err(format!("unknown session_id: {id}")))
    }

    fn send_action(&self, args: &Value) -> ToolResult {
        let session = match self.get_session(args) {
            Ok(s) => s,
            Err(r) => return r,
        };
        let input = arg_str(args, "input").unwrap_or_default();
        let enter = args.get("enter").and_then(Value::as_bool).unwrap_or(true);
        let mut bytes = input.into_bytes();
        if enter && !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        if let Err(e) = session.send(&bytes) {
            return ToolResult::err(format!("send: {e}"));
        }
        ToolResult::ok(format!(
            "sent_bytes: {}\n{}",
            bytes.len(),
            session.status_text()
        ))
    }

    async fn poll_action(&self, args: &Value) -> ToolResult {
        let session = match self.get_session(args) {
            Ok(s) => s,
            Err(r) => return r,
        };
        let cursor = args.get("cursor").and_then(Value::as_u64).unwrap_or(0);
        let wait_ms = args
            .get("wait_ms")
            .and_then(Value::as_u64)
            .unwrap_or(100)
            .min(5000);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
        loop {
            let snap = session.snapshot(cursor);
            if !snap.output.is_empty() || !snap.running || tokio::time::Instant::now() >= deadline {
                return ToolResult::ok(session.format_snapshot(snap, None));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn wait_action(&self, args: &Value) -> ToolResult {
        let session = match self.get_session(args) {
            Ok(s) => s,
            Err(r) => return r,
        };
        let cursor = args.get("cursor").and_then(Value::as_u64).unwrap_or(0);
        let timeout = args
            .get("timeout")
            .and_then(Value::as_u64)
            .unwrap_or(30)
            .clamp(1, 300);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
        let mut timed_out = false;
        loop {
            if !session.state.lock().unwrap().running {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                timed_out = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        let snap = session.snapshot(cursor);
        let extra = if timed_out {
            Some("timed_out: true")
        } else {
            Some("timed_out: false")
        };
        ToolResult::ok(session.format_snapshot(snap, extra))
    }

    fn kill_action(&self, args: &Value) -> ToolResult {
        let session = match self.get_session(args) {
            Ok(s) => s,
            Err(r) => return r,
        };
        let _ = session.send(b"\x03");
        {
            let mut child = session.child.lock().unwrap();
            let running = session.state.lock().unwrap().running;
            if running {
                let _ = child.kill();
            }
        }
        ToolResult::ok(session.status_text())
    }

    fn list_action(&self) -> ToolResult {
        let sessions = self.manager.sessions.lock().unwrap();
        if sessions.is_empty() {
            return ToolResult::ok("No terminal sessions.");
        }
        let mut ids: Vec<String> = sessions.keys().cloned().collect();
        ids.sort();
        let mut out = String::new();
        for id in ids {
            if let Some(s) = sessions.get(&id) {
                out.push_str(&s.status_text());
                out.push_str("\n---\n");
            }
        }
        ToolResult::ok(out)
    }
}

fn clean_output(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && matches!(chars.peek(), Some('\\')) {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
        } else if c == '\r' {
            if chars.peek() != Some(&'\n') {
                out.push('\n');
            }
        } else if c == '\x08' {
            out.pop();
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_ansi_and_carriage_returns() {
        assert_eq!(clean_output("\x1b[31mred\x1b[0m\r\nnext\r"), "red\nnext\n");
    }
}
