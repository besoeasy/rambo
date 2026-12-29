use crate::icons::icon;
use gpui::prelude::*;
use gpui::{
    BoxShadow, Div, ElementId, FontWeight, HighlightStyle, InteractiveElement, SharedString, Stateful,
    StyleRefinement, div, hsla, point, px, rems, rgb,
};
use gpui_component::text::TextViewStyle;

// OpenChamber-inspired warm ink surface ramp:
// DARK (code/wells) < BG (canvas) < PANEL (chrome/cards) < PANEL2 (tiles)
// < HOVER (hover/active). Primary accent is terracotta; info/links are
// teal; everything else stays in warm neutral ink.
pub(crate) const DARK: u32 = 0x100e0d;
pub(crate) const BG: u32 = 0x120f0e;
pub(crate) const PANEL: u32 = 0x171514;
pub(crate) const PANEL2: u32 = 0x1b1918;
pub(crate) const HOVER: u32 = 0x242220;
pub(crate) const POPOVER: u32 = 0x22201f;
pub(crate) const BORDER: u32 = 0x2a2827;
pub(crate) const BORDER_HI: u32 = 0x504e4c;
pub(crate) const TEXT: u32 = 0xebe7dc;
pub(crate) const MUTED: u32 = 0x9a978d;
pub(crate) const ACCENT: u32 = 0xda7c47;
pub(crate) const ACCENT_HI: u32 = 0xeb8c57;
pub(crate) const INFO: u32 = 0x5d99a9;
pub(crate) const GREEN: u32 = 0x76ad4f;
pub(crate) const YELLOW: u32 = 0xd4952a;
pub(crate) const RED: u32 = 0xda5b4a;
pub(crate) const USER_BG: u32 = 0x2d1c12;
pub(crate) const USER_BORDER: u32 = 0x3d2a1e;

/// Bundled fonts (assets/fonts, loaded at startup in main.rs).
pub(crate) const SANS: &str = "Geist";
pub(crate) const MONO: &str = "Geist Mono";

pub(crate) fn shadow_raised() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., 0.26),
            offset: point(px(0.), px(8.)),
            blur_radius: px(24.),
            spread_radius: px(-8.),
            inset: false,
        },
    ]
}

pub(crate) fn shadow_popover() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., 0.45),
            offset: point(px(0.), px(18.)),
            blur_radius: px(44.),
            spread_radius: px(-10.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., 0.22),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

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

/// Button tones: `bg` names the intent. ACCENT is the primary filled
/// action; GREEN / RED / YELLOW are quiet tinted actions; any other
/// value is the neutral secondary button.
pub(crate) fn btn(id: impl Into<ElementId>, label: impl Into<SharedString>, bg: u32) -> Stateful<Div> {
    let (fill, fg, border, hover_fill, hover_fg) = match bg {
        // OpenChamber primary action: terracotta on warm ink.
        ACCENT => (ACCENT, DARK, ACCENT, ACCENT_HI, DARK),
        GREEN => (PANEL2, GREEN, BORDER, HOVER, GREEN),
        RED => (PANEL2, RED, BORDER, HOVER, RED),
        YELLOW => (PANEL2, YELLOW, BORDER, HOVER, YELLOW),
        _ => (PANEL2, TEXT, BORDER, HOVER, TEXT),
    };
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(fill))
        .hover(move |s| s.bg(rgb(hover_fill)).text_color(rgb(hover_fg)))
        .text_color(rgb(fg))
        .border_1()
        .border_color(rgb(border))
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
        .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
        .border_b_2()
        .border_color(rgb(if active { ACCENT } else { PANEL }))
        .child(label)
}

/// Icon-rail page button (Variant C shell): embedded SVG icon with a
/// tiny label under it and a soft highlight on the active page.
pub(crate) fn rail_btn(id: &'static str, data: &'static [u8], label: &str, active: bool, badge: bool) -> Stateful<Div> {
    let color = if active { TEXT } else { MUTED };
    let icon_color = if active { ACCENT } else { MUTED };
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
        .child(icon(data, icon_color, 17.))
        .child(label_row);
    div()
        .id(id)
        .w(px(56.))
        .h(px(50.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(if active { PANEL2 } else { PANEL }))
        .rounded(px(9.))
        .border_1()
        .border_color(rgb(if active { BORDER } else { PANEL }))
        .hover(|s| s.bg(rgb(PANEL2)))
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
        .text_color(rgb(MUTED))
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(BORDER))
        .hover(|s| s.text_color(rgb(TEXT)).bg(rgb(PANEL2)).border_color(rgb(BORDER_HI)))
        .child(text)
}

/// Compact markdown style for the chat transcript (gpui-component
/// TextView is tuned for documentation pages by default).
pub(crate) fn chat_markdown_style() -> TextViewStyle {
    let mut code = StyleRefinement::default();
    code = code.p_3().rounded(px(12.)).bg(rgb(DARK)).border_1().border_color(rgb(BORDER));
    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(0.5))
        .heading_font_size(|level, _base| match level {
            1 => px(18.),
            2 => px(16.),
            3 => px(15.),
            _ => px(14.),
        })
        .code_block(code)
        .inline_code(HighlightStyle {
            color: Some(rgb(0x99b985).into()),
            background_color: Some(rgb(PANEL).into()),
            ..Default::default()
        });
    style.highlight_theme = gpui_component::highlighter::HighlightTheme::default_dark();
    style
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
        (GREEN, 0x1c2618)
    } else if line.starts_with('-') && !line.starts_with("---") {
        (RED, 0x2e1c1a)
    } else if line.starts_with("@@") {
        (INFO, 0x1b2526)
    } else {
        (MUTED, 0x0e0c0b)
    };
    div()
        .w_full()
        .px_3()
        .py(px(1.))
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
    style.font_family = MONO.into();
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
