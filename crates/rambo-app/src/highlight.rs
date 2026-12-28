//! Syntax highlighting for the file editor via syntect (Sublime
//! grammars/themes, pure Rust with fancy-regex). Produces per-line
//! styled runs in display order, with the text cursor inserted as its
//! own accent-coloured run so rendering stays a single StyledText.

use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Style as SynStyle, Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

#[derive(Clone, Debug, PartialEq)]
pub struct HlStyle {
    pub color: u32,
    pub italic: bool,
    pub bold: bool,
}

pub struct HlLine {
    /// Line text including the inserted caret glyph (if on this line).
    pub text: String,
    /// Byte ranges into `text` with their styles (caret run included).
    pub ranges: Vec<(Range<usize>, HlStyle)>,
}

fn syntaxes() -> &'static SyntaxSet {
    static PS: OnceLock<SyntaxSet> = OnceLock::new();
    PS.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        let set = ThemeSet::load_defaults();
        set.themes
            .get("base16-ocean.dark")
            .cloned()
            .unwrap_or_else(|| set.themes.values().next().cloned().unwrap_or_default())
    })
}

fn syn_color(c: syntect::highlighting::Color) -> u32 {
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32
}

/// Highlight up to `max_lines` of `text` (chosen by `path` extension),
/// inserting the caret at byte `cursor` as an accent run.
pub fn highlight_lines(text: &str, path: Option<&Path>, max_lines: usize, cursor: usize) -> Vec<HlLine> {
    let ps = syntaxes();
    let syntax = path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .and_then(|e| ps.find_syntax_by_extension(e))
        .unwrap_or_else(|| ps.find_syntax_plain_text());
    let mut highlighter = HighlightLines::new(syntax, theme());

    let mut display: Vec<&str> = text.lines().collect();
    if text.is_empty() || text.ends_with('\n') {
        display.push("");
    }

    let mut out = Vec::new();
    let mut line_start = 0usize;
    for line in display.into_iter().take(max_lines) {
        let with_nl = format!("{line}\n");
        let runs: Vec<(SynStyle, String)> = highlighter
            .highlight_line(&with_nl, ps)
            .unwrap_or_default()
            .into_iter()
            .map(|(s, piece)| (s, piece.trim_end_matches('\n').to_string()))
            .filter(|(_, piece)| !piece.is_empty())
            .collect();

        // Cursor column (byte offset within this line), if it lands here.
        let col = if cursor >= line_start && cursor <= line_start + line.len() {
            Some(cursor - line_start)
        } else {
            None
        };

        let mut hl_text = String::with_capacity(line.len() + 3);
        let mut ranges: Vec<(Range<usize>, HlStyle)> = Vec::new();
        let mut offset = 0usize;
        // Display-coordinate shift once the 3-byte caret has been inserted:
        // every subsequent run's range must move by +3 in the display text.
        let mut shift = 0usize;
        for (style, piece) in &runs {
            let start = offset;
            let end = offset + piece.len();
            let dstart = start + shift;
            let dend = end + shift;
            match col {
                Some(c) if c > start && c < end => {
                    // Split this run around the caret.
                    ranges.push((dstart..c, hl_style(style)));
                    ranges.push((c..c + 3, HlStyle { color: 0x3291ff, italic: false, bold: false }));
                    ranges.push((c + 3..dend + 3, hl_style(style)));
                    shift = 3;
                }
                Some(c) if c == start => {
                    ranges.push((dstart..dstart + 3, HlStyle { color: 0x3291ff, italic: false, bold: false }));
                    ranges.push((dstart + 3..dend + 3, hl_style(style)));
                    shift = 3;
                }
                _ => ranges.push((dstart..dend, hl_style(style))),
            }
            offset = end;
        }
        if col == Some(line.len()) {
            ranges.push((offset..offset + 3, HlStyle { color: 0x3291ff, italic: false, bold: false }));
        }
        match col {
            Some(c) => {
                hl_text.push_str(&line[..c]);
                hl_text.push('▌');
                hl_text.push_str(&line[c..]);
            }
            None => hl_text.push_str(line),
        }
        if hl_text.is_empty() {
            hl_text.push(' ');
        }
        // Rebuild ranges against hl_text when the caret insertion above
        // used char iteration (ranges already account for +3 shift).
        out.push(HlLine { text: hl_text, ranges });
        line_start += line.len() + 1;
    }
    out
}

fn hl_style(style: &SynStyle) -> HlStyle {
    HlStyle {
        color: syn_color(style.foreground),
        italic: style.font_style.contains(syntect::highlighting::FontStyle::ITALIC),
        bold: style.font_style.contains(syntect::highlighting::FontStyle::BOLD),
    }
}

#[cfg(test)]
mod tests {
    use super::highlight_lines;
    use std::path::Path;

    #[test]
    fn rust_gets_multiple_colours() {
        let lines = highlight_lines("fn main() { let x = 1; } // hi", Some(Path::new("a.rs")), 10, 0);
        assert_eq!(lines.len(), 1);
        let colors: Vec<u32> = lines[0].ranges.iter().map(|(_, s)| s.color).collect();
        assert!(colors.len() > 2, "expected several styled runs, got {colors:?}");
        assert!(lines[0].text.contains("fn"));
    }

    #[test]
    fn caret_inserted_at_cursor() {
        let lines = highlight_lines("abcd", Some(Path::new("a.txt")), 10, 2);
        assert_eq!(lines[0].text, "ab▌cd");
        assert!(lines[0].ranges.iter().any(|(r, s)| r.start == 2 && r.end == 5 && s.color == 0x3291ff));
    }

    #[test]
    fn caret_shifts_following_runs() {
        // Cursor on '=' (byte 6): runs after it must shift +3 in display
        // coordinates so the final range ends at display_len, not orig len.
        let lines = highlight_lines("let x = 1;", Some(Path::new("a.rs")), 10, 6);
        assert_eq!(lines[0].text.len(), 13);
        let max_end = lines[0].ranges.iter().map(|(r, _)| r.end).max().unwrap_or(0);
        assert_eq!(max_end, 13);
    }

    #[test]
    fn unknown_extension_still_renders() {
        let lines = highlight_lines("plain text", Some(Path::new("a.zzzunknown")), 10, 10);
        assert_eq!(lines[0].text, "plain text▌");
    }
}
