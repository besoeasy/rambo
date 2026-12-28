//! PTY-backed terminal on the alacritty_terminal VT core: the reader
//! thread feeds raw bytes into a `Term` grid (parser + semantics), and
//! the GUI renders snapshot rows of styled cell runs. Full-screen apps
//! (vim/htop), colours, cursor addressing and the alternate screen all
//! work through the real emulator; `portable-pty` still owns the PTY.

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const TERM_BG: u32 = 0x100e0d;
pub const TERM_FG: u32 = 0xebe7dc;
pub const TERM_SEL_BG: u32 = 0x3a3734;
const INITIAL_COLS: usize = 120;
const INITIAL_ROWS: usize = 30;

/// A grid cell coordinate in the terminal viewport (0-based).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellPos {
    pub row: usize,
    pub col: usize,
}

/// Mouse selection anchor/end in viewport cells (order-independent).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSelection {
    pub anchor: CellPos,
    pub end: CellPos,
}

impl TermSelection {
    fn normalized(&self) -> (CellPos, CellPos) {
        let (a, b) = (self.anchor, self.end);
        if (a.row, a.col) <= (b.row, b.col) {
            (a, b)
        } else {
            (b, a)
        }
    }

    fn contains(&self, row: usize, col: usize) -> bool {
        let (a, b) = self.normalized();
        (row, col) >= (a.row, a.col) && (row, col) <= (b.row, b.col)
    }
}

/// Text for a selection from rendered rows (columns are cell indices;
/// trailing spaces per row are trimmed, newline between rows).
pub fn selected_text(rows: &[VtRow], sel: TermSelection) -> String {
    let (a, b) = sel.normalized();
    let mut out = String::new();
    for row in a.row..=b.row.min(rows.len().saturating_sub(1)) {
        let Some(vt_row) = rows.get(row) else { break };
        let chars: Vec<char> = vt_row.runs.iter().flat_map(|r| r.text.chars()).collect();
        let start = if row == a.row { a.col } else { 0 };
        let end = if row == b.row { (b.col + 1).min(chars.len()) } else { chars.len() };
        if start < end {
            let mut line: String = chars[start..end].iter().collect();
            while line.ends_with(' ') {
                line.pop();
            }
            out.push_str(&line);
        }
        if row != b.row {
            out.push('\n');
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct VtRun {
    pub text: String,
    pub fg: u32,
    pub bg: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VtRow {
    pub runs: Vec<VtRun>,
}

/// alacritty `Dimensions` for our (cols, rows) — the tuple impl in
/// alacritty_terminal is cfg(test)-only.
struct TermSize {
    cols: usize,
    rows: usize,
}

impl alacritty_terminal::grid::Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct VtState {
    term: Term<VoidListener>,
    parser: Processor,
}

impl VtState {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            term: Term::new(Config::default(), &TermSize { cols, rows }, VoidListener),
            parser: Processor::new(),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.term.resize(TermSize { cols, rows });
    }

    /// Scrollback: positive `delta` moves the view up into history.
    pub fn scroll(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
    }

    pub fn scroll_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    fn snapshot(&self) -> Vec<VtRow> {
        self.snapshot_with(None)
    }

    fn snapshot_with(&self, selection: Option<TermSelection>) -> Vec<VtRow> {
        let content = self.term.renderable_content();
        let colors = content.colors;
        let cursor_point = content.cursor.point;
        let cursor_hidden = content.cursor.shape == alacritty_terminal::vte::ansi::CursorShape::Hidden;
        let mut rows: Vec<VtRow> = Vec::new();
        let mut last_line = None;
        for indexed in content.display_iter {
            let cell = indexed.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            if last_line != Some(indexed.point.line) {
                rows.push(VtRow { runs: Vec::new() });
                last_line = Some(indexed.point.line);
            }
            let ch = if cell.flags.contains(Flags::HIDDEN) { ' ' } else { cell.c };
            let mut fg = resolve_color(colors, cell.fg, TERM_FG);
            let mut bg = resolve_color(colors, cell.bg, TERM_BG);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = dim(fg);
            }
            if !cursor_hidden && indexed.point == cursor_point {
                std::mem::swap(&mut fg, &mut bg);
            }
            if let Some(sel) = selection {
                let row_idx = rows.len() - 1;
                if sel.contains(row_idx, indexed.point.column.0) {
                    bg = TERM_SEL_BG;
                }
            }
            let bold = cell.flags.intersects(Flags::BOLD);
            let italic = cell.flags.intersects(Flags::ITALIC);
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
            let bg_opt = if bg == TERM_BG { None } else { Some(bg) };
            let mut text = String::new();
            text.push(ch);
            if let Some(zero) = cell.zerowidth() {
                for z in zero {
                    text.push(*z);
                }
            }
            let row = rows.last_mut().unwrap();
            match row.runs.last_mut() {
                Some(last) if last.fg == fg && last.bg == bg_opt && last.bold == bold && last.italic == italic && last.underline == underline => {
                    last.text.push_str(&text);
                }
                _ => row.runs.push(VtRun { text, fg, bg: bg_opt, bold, italic, underline }),
            }
        }
        rows
    }
}

/// Snapshot the visible grid (cloned, cheap enough at poll cadence).
pub fn snapshot_rows(vt: &Arc<Mutex<VtState>>) -> Vec<VtRow> {
    vt.lock().unwrap().snapshot()
}

/// Snapshot with a selection overlay (copies via `selected_text`).
pub fn snapshot_rows_sel(vt: &Arc<Mutex<VtState>>, sel: Option<TermSelection>) -> Vec<VtRow> {
    vt.lock().unwrap().snapshot_with(sel)
}

/// Plain-text rendering of snapshot rows (for attach-to-chat etc.).
pub fn plain_text(rows: &[VtRow]) -> String {
    let mut out = String::new();
    for row in rows {
        for run in &row.runs {
            out.push_str(&run.text);
        }
        out.push('\n');
    }
    out
}

fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

fn dim(c: u32) -> u32 {
    let r = ((c >> 16) & 0xff) * 7 / 10;
    let g = ((c >> 8) & 0xff) * 7 / 10;
    let b = (c & 0xff) * 7 / 10;
    (r << 16) | (g << 8) | b
}

/// base16-ocean.dark-ish system palette (matches the editor theme).
const ANSI16: [u32; 16] = [
    0x1b2b34, 0xec5f67, 0x99c794, 0xfac863, 0x6699cc, 0xc594c5, 0x5fb3b3, 0xc0c5ce,
    0x65737e, 0xf99157, 0x99c794, 0xfac863, 0x6699cc, 0xc594c5, 0x5fb3b3, 0xf5f7fa,
];

fn xterm256(i: u8) -> u32 {
    match i {
        0..16 => ANSI16[i as usize],
        16..=231 => {
            const STEPS: [u32; 6] = [0, 95, 135, 175, 215, 255];
            let i = (i - 16) as usize;
            (STEPS[i / 36 % 6] << 16) | (STEPS[i / 6 % 6] << 8) | STEPS[i % 6]
        }
        n => {
            let v = 8 + 10 * (n as u32 - 232);
            (v << 16) | (v << 8) | v
        }
    }
}

fn named_default(n: NamedColor, default: u32) -> u32 {
    use NamedColor::*;
    match n {
        Foreground => TERM_FG,
        Background => TERM_BG,
        Black => ANSI16[0],
        Red => ANSI16[1],
        Green => ANSI16[2],
        Yellow => ANSI16[3],
        Blue => ANSI16[4],
        Magenta => ANSI16[5],
        Cyan => ANSI16[6],
        White => ANSI16[7],
        BrightBlack => ANSI16[8],
        BrightRed => ANSI16[9],
        BrightGreen => ANSI16[10],
        BrightYellow => ANSI16[11],
        BrightBlue => ANSI16[12],
        BrightMagenta => ANSI16[13],
        BrightCyan => ANSI16[14],
        BrightWhite => ANSI16[15],
        _ => default,
    }
}

fn resolve_color(colors: &Colors, c: Color, default: u32) -> u32 {
    match c {
        Color::Spec(rgb) => pack_rgb(rgb.r, rgb.g, rgb.b),
        Color::Indexed(i) => colors[i as usize]
            .map(|rgb| pack_rgb(rgb.r, rgb.g, rgb.b))
            .unwrap_or_else(|| xterm256(i)),
        Color::Named(n) => colors[n]
            .map(|rgb| pack_rgb(rgb.r, rgb.g, rgb.b))
            .unwrap_or_else(|| named_default(n, default)),
    }
}

pub struct PtySession {
    pub writer: Box<dyn Write + Send>,
    pub vt: Arc<Mutex<VtState>>,
    master: Box<dyn MasterPty + Send>,
    pub shell: String,
}

impl PtySession {
    pub fn write_line(&mut self, bytes: &[u8]) {
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        let _ = self.master.resize(PtySize {
            rows: rows.min(u16::MAX as usize) as u16,
            cols: cols.min(u16::MAX as usize) as u16,
            pixel_width: 0,
            pixel_height: 0,
        });
        if let Ok(mut vt) = self.vt.lock() {
            vt.resize(cols, rows);
        }
    }
}

/// Spawn the user's login shell in a PTY. Reader thread feeds the VT grid.
pub fn spawn_shell(cwd: &Path) -> Result<PtySession, String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: INITIAL_ROWS as u16,
            cols: INITIAL_COLS as u16,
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
    let mut master = pair.master;
    let mut reader = master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = master.take_writer().map_err(|e| e.to_string())?;
    let vt = Arc::new(Mutex::new(VtState::new(INITIAL_COLS, INITIAL_ROWS)));
    let vt_thread = vt.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut state) = vt_thread.lock() {
                        state.feed(&buf[..n]);
                    }
                }
                Err(_) => break,
            }
        }
    });
    Ok(PtySession { writer, vt, master, shell })
}

/// Measure one monospace cell (13px font) for PTY sizing.
pub fn cell_size(window: &gpui::Window) -> (f32, f32) {
    let font = gpui::Font {
        family: "monospace".into(),
        weight: gpui::FontWeight::NORMAL,
        style: gpui::FontStyle::Normal,
        features: Default::default(),
        fallbacks: None,
    };
    let run = gpui::TextRun {
        len: 1,
        font: font.clone(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = window.text_system().layout_line("M", gpui::px(13.), &[run], None);
    (f32::from(layout.width), 18.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_colours_and_lines() {
        let mut vt = VtState::new(20, 5);
        vt.feed(b"hello\x1b[31mRED\x1b[0m plain\r\nsecond line\n");
        let rows = vt.snapshot();
        let text = plain_text(&rows);
        assert!(text.contains("helloRED plain"), "got: {text:?}");
        assert!(text.contains("second line"));
        let red = rows[0].runs.iter().find(|r| r.text.contains("RED")).expect("RED run");
        assert_eq!(red.fg, 0xec5f67);
    }

    #[test]
    fn cursor_cell_is_reversed() {
        let mut vt = VtState::new(10, 3);
        vt.feed(b"ab");
        let rows = vt.snapshot();
        let has_cursor_bg = rows.iter().flat_map(|r| &r.runs).any(|r| r.bg == Some(TERM_FG));
        assert!(has_cursor_bg, "cursor cell should have reversed bg: {:?}", rows[0].runs);
    }

    #[test]
    fn resize_changes_grid() {
        let mut vt = VtState::new(20, 5);
        vt.feed("abcdefghijklmnopqrstuvwxyz0123".as_bytes());
        vt.resize(10, 2);
        let rows = vt.snapshot();
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn selection_text_spans_rows() {
        let mut vt = VtState::new(20, 5);
        vt.feed(b"hello\r\nworld\r\n");
        let rows = vt.snapshot();
        let sel = TermSelection {
            anchor: CellPos { row: 0, col: 1 },
            end: CellPos { row: 1, col: 2 },
        };
        assert_eq!(selected_text(&rows, sel), "ello\nwor");
    }
}
