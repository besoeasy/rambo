use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct PtySession {
    pub writer: Box<dyn Write + Send>,
    pub output: Arc<Mutex<String>>,
    pub shell: String,
}

impl PtySession {
    pub fn write_line(&mut self, bytes: &[u8]) {
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
    }
}

/// Spawn the user's login shell in a PTY. Output accumulates in a shared buffer.
pub fn spawn_shell(cwd: &Path) -> Result<PtySession, String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 30,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| e.to_string())?;
    let mut cmd = CommandBuilder::new(&shell);
    cmd.cwd(cwd);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    let _child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("spawn {shell}: {e}"))?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let output = Arc::new(Mutex::new(String::new()));
    let out = output.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let mut s = out.lock().unwrap();
                    s.push_str(&String::from_utf8_lossy(&buf[..n]));
                    if s.len() > 200_000 {
                        let cut = s.len() - 200_000;
                        let cut = (0..=cut).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0);
                        s.drain(..cut);
                    }
                }
                Err(_) => break,
            }
        }
    });
    Ok(PtySession {
        writer,
        output,
        shell,
    })
}

/// Strip VT/ANSI escape sequences from raw PTY output for display.
///
/// The PTY advertises `TERM=xterm-256color`, so shells/readline emit
/// colour codes, OSC window titles, bracketed-paste toggles and `\r`
/// progress updates. Rendering those bytes literally is the gibberish
/// you see without a terminal emulator. This state machine removes
/// CSI/OSC/charset escapes, applies `\r` (truncate current line) and
/// backspace semantics, expands tabs, and drops other C0 controls.
/// Full-screen apps (vim/htop) still need a real VT emulator
/// (alacritty_terminal — plan §17.1); line-mode shell output is clean.
pub fn sanitize_terminal(input: &str) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum S {
        Ground,
        Esc,
        Csi,
        Osc,
        OscEsc,
        EscOneMore,
    }
    let mut out = String::with_capacity(input.len());
    let mut state = S::Ground;
    // A `\r` only truncates the current line once more text follows on
    // it; `\r\n` (the PTY line ending) keeps the finished line intact.
    let mut pending_cr = false;
    for ch in input.chars() {
        if state == S::Ground && pending_cr {
            if ch == '\n' {
                out.push('\n');
                pending_cr = false;
                continue;
            }
            if ch != '\r' && ch != '\x1b' {
                match out.rfind('\n') {
                    Some(pos) => out.truncate(pos + 1),
                    None => out.clear(),
                }
                pending_cr = false;
            }
        }
        match state {
            S::Ground => match ch {
                '\x1b' => state = S::Esc,
                '\r' => pending_cr = true,
                '\x08' | '\x7f' => {
                    if !out.ends_with('\n') {
                        out.pop();
                    }
                }
                '\t' => out.push_str("    "),
                '\n' => out.push('\n'),
                c if (c as u32) < 0x20 => {}
                c => out.push(c),
            },
            S::Esc => match ch {
                '[' => state = S::Csi,
                ']' => state = S::Osc,
                '(' | ')' | '*' | '+' | '#' | '%' => state = S::EscOneMore,
                _ => state = S::Ground,
            },
            S::Csi => {
                if ('\x40'..='\x7e').contains(&ch) {
                    state = S::Ground;
                }
            }
            S::Osc => match ch {
                '\x07' => state = S::Ground,
                '\x1b' => state = S::OscEsc,
                _ => {}
            },
            S::OscEsc => state = S::Ground,
            S::EscOneMore => state = S::Ground,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::sanitize_terminal;

    #[test]
    fn strips_ansi_colour_prompt() {
        let raw = "\x1b[1;32muser@host\x1b[0m$ ls\r\nfile.txt\n";
        assert_eq!(sanitize_terminal(raw), "user@host$ ls\nfile.txt\n");
    }

    #[test]
    fn strips_osc_and_bracketed_paste() {
        let raw = "\x1b]0;my title\x07prompt\x1b[?2004h$ \x1b[?2004l";
        assert_eq!(sanitize_terminal(raw), "prompt$ ");
    }

    #[test]
    fn carriage_return_overwrites_progress() {
        assert_eq!(sanitize_terminal("10%\r20%\r100%\n"), "100%\n");
    }

    #[test]
    fn backspace_edits_and_controls_dropped() {
        assert_eq!(sanitize_terminal("ab\x08c\x07\n"), "ac\n");
    }
}
