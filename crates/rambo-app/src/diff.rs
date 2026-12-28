//! Shared diff rendering for the Changes page and Chat Review pane.

use crate::icons::{ICON_DIFF, icon};
use crate::theme::*;
use gpui::prelude::*;
use gpui::{Div, FontWeight, div, px, rgb};
use std::path::Path;
use std::process::Command;

/// Unified-diff lines for one changed file vs HEAD (includes staged +
/// unstaged; empty for untracked files, which git diff does not show).
pub(crate) fn file_diff_lines(project: &Path, rel: &str) -> Vec<String> {
    let Ok(o) = Command::new("git")
        .args(["-C", &project.to_string_lossy(), "diff", "HEAD", "--", rel])
        .output()
    else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| l.chars().take(180).collect())
        .collect()
}

/// One changed file as a bordered card with a header and tinted diff lines.
pub(crate) fn render_diff_card(project: &Path, rel: &str, max_lines: usize) -> Div {
    let lines = file_diff_lines(project, rel);
    let adds = lines.iter().filter(|l| l.starts_with('+') && !l.starts_with("+++")).count();
    let dels = lines.iter().filter(|l| l.starts_with('-') && !l.starts_with("---")).count();
    let mut body = div().flex().flex_col();
    if lines.is_empty() {
        body = body.child(
            div()
                .px_3()
                .py_3()
                .text_xs()
                .text_color(rgb(MUTED))
                .child("Untracked or binary file — no diff vs HEAD."),
        );
    } else {
        for line in lines.into_iter().take(max_lines) {
            body = body.child(diff_line_div(&line));
        }
    }
    div()
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(DARK))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .items_center()
                .px_3()
                .py_2()
                .bg(rgb(PANEL))
                .border_b_1()
                .border_color(rgb(BORDER))
                .child(icon(ICON_DIFF, MUTED, 14.))
                .child(
                    div()
                        .flex_1()
                        .font_family("monospace")
                        .text_xs()
                        .text_color(rgb(TEXT))
                        .child(rel.to_string()),
                )
                .when(adds > 0, |d| d.child(div().text_xs().text_color(rgb(GREEN)).child(format!("+{adds}"))))
                .when(dels > 0, |d| d.child(div().text_xs().text_color(rgb(RED)).child(format!("−{dels}")))),
        )
        .child(body)
}

pub(crate) fn section_caption(text: &'static str) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .child(text)
}
