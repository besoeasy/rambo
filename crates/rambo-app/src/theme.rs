use crate::icons::icon;
use gpui::prelude::*;
use gpui::{Div, ElementId, FontWeight, InteractiveElement, SharedString, Stateful, div, px, rgb};

pub(crate) const BG: u32 = 0x111318;
pub(crate) const PANEL: u32 = 0x171a21;
pub(crate) const PANEL2: u32 = 0x1d212b;
pub(crate) const BORDER: u32 = 0x2a2f3a;
pub(crate) const TEXT: u32 = 0xc8d0dc;
pub(crate) const MUTED: u32 = 0x7a8494;
pub(crate) const ACCENT: u32 = 0x7aa2f7;
pub(crate) const GREEN: u32 = 0x9ece6a;
pub(crate) const YELLOW: u32 = 0xe0af68;
pub(crate) const RED: u32 = 0xf7768e;
pub(crate) const DARK: u32 = 0x0d1015;
pub(crate) const HOVER: u32 = 0x262d3b;

/// Neutral ghost button; the accent colour is reserved for primary
/// actions (passed as `bg == ACCENT`).
pub(crate) fn btn(id: impl Into<ElementId>, label: impl Into<SharedString>, bg: u32) -> Stateful<Div> {
    let primary = bg == ACCENT;
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(if primary { ACCENT } else { PANEL2 }))
        .text_color(rgb(if primary { DARK } else { TEXT }))
        .border_1()
        .border_color(rgb(if primary { ACCENT } else { BORDER }))
        .child(label.into())
}

pub(crate) fn tab_btn(id: &'static str, label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_color(rgb(if active { TEXT } else { MUTED }))
        .bg(rgb(if active { HOVER } else { PANEL }))
        .border_1()
        .border_color(rgb(if active { BORDER } else { PANEL }))
        .child(label)
}

/// Icon-rail page button (Variant C shell): embedded SVG icon,
/// optional accent dot badge (e.g. uncommitted changes on Diff).
pub(crate) fn rail_btn(id: &'static str, data: &'static [u8], active: bool, badge: bool) -> Stateful<Div> {
    let color = if active { TEXT } else { MUTED };
    let mut inner = div().flex().items_center().gap_1().child(icon(data, color, 19.));
    if badge {
        inner = inner.child(div().w(px(6.)).h(px(6.)).rounded_md().bg(rgb(ACCENT)));
    }
    div()
        .id(id)
        .w(px(40.))
        .h(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(if active { HOVER } else { PANEL }))
        .child(inner)
}

/// Small bordered pill used in the composer status row.
pub(crate) fn pill(id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_xs()
        .text_color(rgb(TEXT))
        .bg(rgb(DARK))
        .border_1()
        .border_color(rgb(BORDER))
        .child(text)
}

pub(crate) fn lines(text: &str, max_lines: usize) -> Div {
    let mut d = div().flex().flex_col();
    let mut n = 0;
    for line in text.lines() {
        if n >= max_lines {
            d = d.child(format!("… ({} lines total)", text.lines().count()));
            break;
        }
        d = d.child(line.to_string());
        n += 1;
    }
    if text.is_empty() {
        d = d.child(SharedString::from(" "));
    }
    d
}

/// Last `max` lines of `text` (terminals/editors show the tail, not the
/// first screenful of history).
pub(crate) fn tail_lines(text: &str, max: usize) -> String {
    let total = text.lines().count();
    if total <= max {
        return text.to_string();
    }
    text.lines().skip(total - max).collect::<Vec<_>>().join("\n")
}

/// `text` with a block caret inserted at byte-offset `cursor`
/// (clamped to a char boundary).
pub(crate) fn cursor_text(text: &str, cursor: usize) -> String {
    let mut c = cursor.min(text.len());
    while c > 0 && !text.is_char_boundary(c) {
        c -= 1;
    }
    format!("{}▌{}", &text[..c], &text[c..])
}

/// One terminal grid row as monospace StyledText runs.
pub(crate) fn vt_line(row: &crate::terminal::VtRow) -> Div {
    let mut text = String::new();
    let mut ranges = Vec::new();
    for run in &row.runs {
        let start = text.len();
        text.push_str(&run.text);
        ranges.push((
            start..text.len(),
            gpui::HighlightStyle {
                color: Some(rgb(run.fg).into()),
                background_color: run.bg.map(|c| rgb(c).into()),
                font_style: if run.italic { Some(gpui::FontStyle::Italic) } else { None },
                font_weight: if run.bold { Some(gpui::FontWeight::BOLD) } else { None },
                underline: if run.underline {
                    Some(gpui::UnderlineStyle { thickness: px(1.), color: None, wavy: false })
                } else {
                    None
                },
                ..Default::default()
            },
        ));
    }
    if text.is_empty() {
        text.push(' ');
    }
    let mut style = gpui::TextStyle::default();
    style.font_family = "monospace".into();
    style.color = rgb(TEXT).into();
    style.font_size = px(13.).into();
    style.white_space = gpui::WhiteSpace::Nowrap;
    div().child(gpui::StyledText::new(text).with_default_highlights(&style, ranges))
}

pub(crate) fn label(text: &'static str, color: u32) -> Div {
    div()
        .text_color(rgb(color))
        .font_weight(FontWeight::BOLD)
        .child(text)
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let t: String = s.chars().take(max).collect();
    format!("{t}…")
}
