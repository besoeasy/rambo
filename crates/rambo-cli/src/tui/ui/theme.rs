//! Terminal palette, panel helpers, width utilities and animation glyphs.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy)]
pub struct Theme {
    pub accent: Color,
    pub accent_bright: Color,
    pub accent_dim: Color,
    pub text: Color,
    pub muted: Color,
    pub dim: Color,
    pub faint: Color,
    pub success: Color,
    pub warn: Color,
    pub error: Color,
    pub info: Color,
    pub assistant: Color,
    pub user: Color,
    pub build: Color,
    pub plan: Color,
    pub code_fg: Color,
    pub code_bg: Color,
    pub code_text: Color,
    pub selected_fg: Color,
    pub selected_bg: Color,
}

impl Theme {
    pub fn detect() -> Self {
        let colorterm = std::env::var("COLORTERM").unwrap_or_default().to_ascii_lowercase();
        let term = std::env::var("TERM").unwrap_or_default().to_ascii_lowercase();
        if colorterm.contains("truecolor") || colorterm.contains("24bit") {
            Self::truecolor()
        } else if term.contains("256color") || colorterm.contains("color") {
            Self::indexed()
        } else {
            Self::basic()
        }
    }

    fn truecolor() -> Self {
        Self {
            accent: Color::Rgb(94, 234, 212),
            accent_bright: Color::Rgb(153, 246, 228),
            accent_dim: Color::Rgb(45, 212, 191),
            text: Color::Rgb(226, 232, 240),
            muted: Color::Rgb(148, 163, 184),
            dim: Color::Rgb(100, 116, 139),
            faint: Color::Rgb(71, 85, 105),
            success: Color::Rgb(74, 222, 128),
            warn: Color::Rgb(250, 204, 21),
            error: Color::Rgb(248, 113, 113),
            info: Color::Rgb(125, 211, 252),
            assistant: Color::Rgb(196, 181, 253),
            user: Color::Rgb(241, 245, 249),
            build: Color::Rgb(134, 239, 172),
            plan: Color::Rgb(253, 224, 71),
            code_fg: Color::Rgb(253, 230, 138),
            code_bg: Color::Rgb(30, 41, 59),
            code_text: Color::Rgb(226, 232, 240),
            selected_fg: Color::Rgb(15, 23, 42),
            selected_bg: Color::Rgb(94, 234, 212),
        }
    }

    fn indexed() -> Self {
        Self {
            accent: Color::Indexed(43),
            accent_bright: Color::Indexed(79),
            accent_dim: Color::Indexed(37),
            text: Color::Indexed(252),
            muted: Color::Indexed(245),
            dim: Color::Indexed(241),
            faint: Color::Indexed(238),
            success: Color::Indexed(114),
            warn: Color::Indexed(221),
            error: Color::Indexed(203),
            info: Color::Indexed(117),
            assistant: Color::Indexed(183),
            user: Color::Indexed(255),
            build: Color::Indexed(120),
            plan: Color::Indexed(221),
            code_fg: Color::Indexed(222),
            code_bg: Color::Indexed(236),
            code_text: Color::Indexed(252),
            selected_fg: Color::Indexed(16),
            selected_bg: Color::Indexed(79),
        }
    }

    pub fn basic() -> Self {
        Self {
            accent: Color::Cyan,
            accent_bright: Color::Cyan,
            accent_dim: Color::Cyan,
            text: Color::White,
            muted: Color::Gray,
            dim: Color::DarkGray,
            faint: Color::DarkGray,
            success: Color::Green,
            warn: Color::Yellow,
            error: Color::Red,
            info: Color::Cyan,
            assistant: Color::Magenta,
            user: Color::White,
            build: Color::Green,
            plan: Color::Yellow,
            code_fg: Color::Yellow,
            code_bg: Color::Reset,
            code_text: Color::White,
            selected_fg: Color::Black,
            selected_bg: Color::Cyan,
        }
    }

    /// A rounded, coloured panel with a bold title.
    pub fn panel(&self, title: impl Into<String>, color: Color) -> Block<'static> {
        let title = title.into();
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(color))
            .title(Line::from(Span::styled(
                format!(" {title} "),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            )))
    }

}

pub const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn spinner(tick: u64) -> &'static str {
    SPINNER[(tick as usize) % SPINNER.len()]
}

pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Clip text to a maximum display width, adding an ellipsis when needed.
pub fn clip(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if width(s) <= max {
        return s.to_string();
    }
    if max == 1 {
        return "…".into();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > max - 1 {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

/// Clip text from the left, keeping the tail (useful for ids and paths).
pub fn clip_left(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if width(s) <= max {
        return s.to_string();
    }
    if max == 1 {
        return "…".into();
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 0usize;
    for ch in s.chars().rev() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > max - 1 {
            break;
        }
        tail.push(ch);
        used += cw;
    }
    let tail: String = tail.into_iter().rev().collect();
    format!("…{tail}")
}

/// Abbreviate the home directory and shorten long paths from the left while
/// keeping the most specific trailing components.
pub fn shorten_path(path: &str, home: Option<&str>, max: usize) -> String {
    let display = match home.filter(|h| !h.is_empty()) {
        Some(h) => {
            if path == h {
                "~".to_string()
            } else if let Some(rest) = path.strip_prefix(h) {
                if rest.starts_with('/') {
                    format!("~{rest}")
                } else {
                    path.to_string()
                }
            } else {
                path.to_string()
            }
        }
        None => path.to_string(),
    };
    if width(&display) <= max {
        return display;
    }
    let comps: Vec<&str> = display.split('/').filter(|c| !c.is_empty()).collect();
    let mut tail = String::new();
    for comp in comps.iter().rev() {
        let candidate = if tail.is_empty() {
            format!("…/{comp}")
        } else {
            format!("…/{comp}/{tail}")
        };
        if width(&candidate) > max {
            break;
        }
        tail = if tail.is_empty() {
            (*comp).to_string()
        } else {
            format!("{comp}/{tail}")
        };
    }
    if tail.is_empty() {
        clip_left(&display, max)
    } else {
        format!("…/{tail}")
    }
}

/// Extend a row with styled spaces so a selection highlight fills the panel.
pub fn fill_row(mut spans: Vec<Span<'static>>, width: usize, style: Style) -> Vec<Span<'static>> {
    let used = Line::from(spans.clone()).width();
    if used < width {
        spans.push(Span::styled(" ".repeat(width - used), style));
    }
    spans
}

