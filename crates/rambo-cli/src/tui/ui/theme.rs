//! Terminal palette, panel helpers, width utilities and animation glyphs.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy, Debug)]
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
    pub chip_fg: Color,
    pub selected_fg: Color,
    pub selected_bg: Color,
}

#[derive(Deserialize, Default)]
struct ThemeFile {
    preset: Option<String>,
    #[serde(default)]
    colors: BTreeMap<String, String>,
}

impl Theme {
    pub fn detect() -> Self {
        Self::from_env()
    }

    pub fn cached() -> &'static Theme {
        static CACHED: OnceLock<Theme> = OnceLock::new();
        CACHED.get_or_init(Self::from_env)
    }

    /// Load palette from environment and optional `~/.rambo/theme.json`.
    pub fn load(rambo_home: &Path) -> Self {
        let mut theme = Self::detect();
        let path = rambo_home.join("theme.json");
        let Ok(raw) = std::fs::read_to_string(path) else {
            return theme;
        };
        let Ok(cfg) = serde_json::from_str::<ThemeFile>(&raw) else {
            return theme;
        };
        if let Some(preset) = cfg.preset.as_deref() {
            if let Some(t) = Self::preset(preset) {
                theme = t;
            }
        }
        for (key, value) in cfg.colors {
            if let Some(color) = parse_color(&value) {
                if !theme.set_color(&key, color) {
                    // Unknown key: keep going so one typo doesn't discard others.
                }
            }
        }
        theme
    }

    fn from_env() -> Self {
        if let Ok(name) = std::env::var("RAMBO_THEME") {
            if let Some(theme) = Self::preset(&name) {
                return theme;
            }
        }
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        if no_color {
            return Self::mono();
        }
        let colorterm = std::env::var("COLORTERM")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let term = std::env::var("TERM")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if colorterm.contains("truecolor") || colorterm.contains("24bit") {
            Self::truecolor()
        } else if term.contains("256color") || colorterm.contains("color") {
            Self::indexed()
        } else {
            Self::basic()
        }
    }

    pub fn preset(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "truecolor" | "24bit" | "dark" => Some(Self::truecolor()),
            "indexed" | "256" | "256color" => Some(Self::indexed()),
            "basic" | "ansi" => Some(Self::basic()),
            "light" => Some(Self::light()),
            "mono" | "none" | "nocolor" => Some(Self::mono()),
            "auto" => Some(Self::from_env()),
            _ => None,
        }
    }

    fn set_color(&mut self, key: &str, c: Color) -> bool {
        match key {
            "accent" => self.accent = c,
            "accent_bright" => self.accent_bright = c,
            "accent_dim" => self.accent_dim = c,
            "text" => self.text = c,
            "muted" => self.muted = c,
            "dim" => self.dim = c,
            "faint" => self.faint = c,
            "success" => self.success = c,
            "warn" => self.warn = c,
            "error" => self.error = c,
            "info" => self.info = c,
            "assistant" => self.assistant = c,
            "user" => self.user = c,
            "build" => self.build = c,
            "plan" => self.plan = c,
            "code_fg" => self.code_fg = c,
            "code_bg" => self.code_bg = c,
            "code_text" => self.code_text = c,
            "chip_fg" => self.chip_fg = c,
            "selected_fg" => self.selected_fg = c,
            "selected_bg" => self.selected_bg = c,
            _ => return false,
        }
        true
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
            chip_fg: Color::Rgb(15, 23, 42),
            selected_fg: Color::Rgb(226, 232, 240),
            selected_bg: Color::Rgb(30, 64, 74),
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
            chip_fg: Color::Indexed(16),
            selected_fg: Color::Indexed(252),
            selected_bg: Color::Indexed(24),
        }
    }

    pub fn light() -> Self {
        Self {
            accent: Color::Rgb(13, 148, 136),
            accent_bright: Color::Rgb(15, 118, 110),
            accent_dim: Color::Rgb(94, 234, 212),
            text: Color::Rgb(15, 23, 42),
            muted: Color::Rgb(71, 85, 105),
            dim: Color::Rgb(100, 116, 139),
            faint: Color::Rgb(148, 163, 184),
            success: Color::Rgb(22, 163, 74),
            warn: Color::Rgb(202, 138, 4),
            error: Color::Rgb(220, 38, 38),
            info: Color::Rgb(2, 132, 199),
            assistant: Color::Rgb(124, 58, 237),
            user: Color::Rgb(15, 23, 42),
            build: Color::Rgb(22, 163, 74),
            plan: Color::Rgb(202, 138, 4),
            code_fg: Color::Rgb(180, 83, 9),
            code_bg: Color::Rgb(241, 245, 249),
            code_text: Color::Rgb(15, 23, 42),
            chip_fg: Color::Rgb(15, 23, 42),
            selected_fg: Color::Rgb(15, 23, 42),
            selected_bg: Color::Rgb(204, 251, 241),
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
            chip_fg: Color::Black,
            selected_fg: Color::Black,
            selected_bg: Color::Cyan,
        }
    }

    pub fn mono() -> Self {
        Self {
            accent: Color::Reset,
            accent_bright: Color::Reset,
            accent_dim: Color::Reset,
            text: Color::Reset,
            muted: Color::Reset,
            dim: Color::Reset,
            faint: Color::Reset,
            success: Color::Reset,
            warn: Color::Reset,
            error: Color::Reset,
            info: Color::Reset,
            assistant: Color::Reset,
            user: Color::Reset,
            build: Color::Reset,
            plan: Color::Reset,
            code_fg: Color::Reset,
            code_bg: Color::Reset,
            code_text: Color::Reset,
            chip_fg: Color::Reset,
            selected_fg: Color::Reset,
            selected_bg: Color::Reset,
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

fn parse_color(raw: &str) -> Option<Color> {
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "reset" | "default" => return Some(Color::Reset),
        "black" => return Some(Color::Black),
        "red" => return Some(Color::Red),
        "green" => return Some(Color::Green),
        "yellow" => return Some(Color::Yellow),
        "blue" => return Some(Color::Blue),
        "magenta" => return Some(Color::Magenta),
        "cyan" => return Some(Color::Cyan),
        "gray" | "grey" => return Some(Color::Gray),
        "darkgray" | "darkgrey" => return Some(Color::DarkGray),
        "white" => return Some(Color::White),
        _ => {}
    }
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color::Rgb(r, g, b))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_named_colors() {
        assert_eq!(parse_color("#5eead4"), Some(Color::Rgb(94, 234, 212)));
        assert_eq!(parse_color("cyan"), Some(Color::Cyan));
        assert_eq!(parse_color("bad"), None);
    }

    #[test]
    fn presets_are_available() {
        for name in ["truecolor", "indexed", "basic", "light", "mono"] {
            assert!(Theme::preset(name).is_some(), "missing preset {name}");
        }
    }

    #[test]
    fn loads_preset_and_color_overrides_from_file() {
        let home = std::env::temp_dir().join(format!("rambo-theme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("theme.json"),
            r##"{"preset":"light","colors":{"accent":"#112233","warn":"red"}}"##,
        )
        .unwrap();
        let t = Theme::load(&home);
        assert_eq!(t.accent, Color::Rgb(17, 34, 51));
        assert_eq!(t.warn, Color::Red);
        let _ = std::fs::remove_dir_all(&home);
    }
}
