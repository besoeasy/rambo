use crate::icons::icon;
use gpui::prelude::*;
use gpui::{Div, ElementId, FontWeight, InteractiveElement, SharedString, Stateful, div, px, rgb};

// Surfaces, darkest to lightest: DARK (wells/inputs, code) < BG (page)
// < PANEL (chrome) < PANEL2 (rows) < HOVER (hover/selected).
pub(crate) const DARK: u32 = 0x0b0e13;
pub(crate) const BG: u32 = 0x0f1218;
pub(crate) const PANEL: u32 = 0x151921;
pub(crate) const PANEL2: u32 = 0x1b202a;
pub(crate) const HOVER: u32 = 0x242b37;
pub(crate) const BORDER: u32 = 0x2b3240;
pub(crate) const BORDER_HI: u32 = 0x3a4354;
pub(crate) const TEXT: u32 = 0xd6dbe5;
pub(crate) const MUTED: u32 = 0x8a93a5;
pub(crate) const ACCENT: u32 = 0x7aa2f7;
pub(crate) const ACCENT_HI: u32 = 0x9ab9fa;
pub(crate) const GREEN: u32 = 0x9ece6a;
pub(crate) const YELLOW: u32 = 0xe0af68;
pub(crate) const RED: u32 = 0xf7768e;

/// Spacing scale (px): use for page padding / gaps instead of ad-hoc
/// values — 4 (XS, icon-label), 8 (SM, rows), 12 (MD, page padding),
/// 16 (LG, section spacing).
#[allow(dead_code)]
pub(crate) const SP_XS: f32 = 4.;
#[allow(dead_code)]
pub(crate) const SP_SM: f32 = 8.;
#[allow(dead_code)]
pub(crate) const SP_MD: f32 = 12.;
#[allow(dead_code)]
pub(crate) const SP_LG: f32 = 16.;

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
        .hover(|s| s.bg(rgb(if primary { ACCENT_HI } else { HOVER })))
        .text_color(rgb(if primary { DARK } else { TEXT }))
        .border_1()
        .border_color(rgb(if primary { ACCENT } else { BORDER }))
        .child(label.into())
}

pub(crate) fn tab_btn(id: &'static str, label: &'static str, active: bool) -> Stateful<Div> {
    // Ghost tab: no box, accent underline when active.
    div()
        .id(id)
        .px_2()
        .py_1()
        .cursor_pointer()
        .hover(|s| s.text_color(rgb(TEXT)))
        .text_color(rgb(if active { TEXT } else { MUTED }))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
        .border_b_2()
        .border_color(rgb(if active { ACCENT } else { PANEL }))
        .child(label)
}

/// Icon-rail page button (Variant C shell): embedded SVG icon with a
/// tiny label under it and an accent bar on the active page.
pub(crate) fn rail_btn(id: &'static str, data: &'static [u8], label: &str, active: bool, badge: bool) -> Stateful<Div> {
    let color = if active { TEXT } else { MUTED };
    let mut label_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_1()
        .child(div().text_xs().text_color(rgb(color)).child(label.to_string()));
    if badge {
        label_row = label_row.child(div().w(px(5.)).h(px(5.)).rounded_md().bg(rgb(ACCENT)));
    }
    let inner = div()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(icon(data, color, 17.))
        .child(label_row);
    div()
        .id(id)
        .w(px(48.))
        .h(px(52.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .border_l_2()
        .border_color(rgb(if active { ACCENT } else { PANEL }))
        .bg(rgb(if active { HOVER } else { PANEL }))
        .hover(|s| s.bg(rgb(HOVER)))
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
        .hover(|s| s.bg(rgb(PANEL2)).border_color(rgb(BORDER_HI)))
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

/// One unified-diff line, tinted by kind (+ green, - red, @@ blue).
pub(crate) fn diff_line_div(line: &str) -> Div {
    let (color, bg): (u32, u32) = if line.starts_with('+') && !line.starts_with("+++") {
        (GREEN, 0x16200f)
    } else if line.starts_with('-') && !line.starts_with("---") {
        (RED, 0x26141a)
    } else if line.starts_with("@@") {
        (ACCENT, 0x10151f)
    } else {
        (MUTED, 0x0d1015)
    };
    div()
        .px_1()
        .rounded_md()
        .bg(rgb(bg))
        .font_family("monospace")
        .text_xs()
        .text_color(rgb(color))
        .child(line.to_string())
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

/// Page heading (sentence case, semibold) — replaces all-caps accents.
pub(crate) fn page_title(text: &'static str) -> Div {
    div()
        .text_base()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT))
        .child(text)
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
