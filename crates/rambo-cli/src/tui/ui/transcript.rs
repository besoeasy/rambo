//! Transcript rendering: prompts, markdown answers, grouped tool activity,
//! scrollbar, focus selection and a new-output marker.

use crate::tui::app::{App, Entry, EntryKind};
use crate::tui::ui::markdown;
use crate::tui::ui::theme::{Theme, spinner, width};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};

pub fn draw(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut entry_starts: Vec<usize> = Vec::with_capacity(app.entries.len());
    let mut entry_ends: Vec<usize> = Vec::with_capacity(app.entries.len());
    let sep_width = area.width.saturating_sub(2).max(3) as usize;
    for (i, entry) in app.entries.iter().enumerate() {
        if i > 0 {
            let prev = &app.entries[i - 1];
            let both_tools = prev.kind == EntryKind::Tool && entry.kind == EntryKind::Tool;
            if !both_tools {
                if entry.kind == EntryKind::User {
                    lines.push(Line::from(Span::styled(
                        "─".repeat(sep_width),
                        Style::new().fg(theme.faint),
                    )));
                } else {
                    lines.push(Line::raw(""));
                }
            }
        }
        let start = lines.len();
        entry_starts.push(start);
        lines.extend(entry_lines(entry, theme, app.tick, app.show_tool_details));
        entry_ends.push(lines.len());
    }
    if let Some(idx) = app.focus_entry {
        if let (Some(&s), Some(&e)) = (entry_starts.get(idx), entry_ends.get(idx)) {
            for line in lines.iter_mut().take(e).skip(s) {
                line.style = line.style.bg(theme.selected_bg);
            }
        }
    }

    let height = area.height as usize;
    let mut content_w = area.width;
    let mut paragraph = Paragraph::new(lines.clone())
        .wrap(Wrap { trim: false })
        .style(Style::new().bg(ratatui::style::Color::Reset));
    let mut total = paragraph.line_count(content_w.max(1));
    if total > height && area.width > 1 {
        content_w = area.width - 1;
        paragraph = Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .style(Style::new().bg(ratatui::style::Color::Reset));
        total = paragraph.line_count(content_w.max(1));
    }
    let max_scroll = total.saturating_sub(height);
    let offset = if let Some(idx) = app.focus_entry {
        entry_starts
            .get(idx)
            .map(|s| s.saturating_sub(1).min(max_scroll))
            .unwrap_or(max_scroll)
    } else if app.auto_scroll {
        max_scroll
    } else {
        max_scroll.saturating_sub(app.scroll_back)
    };
    let content_area = Rect::new(area.x, area.y, content_w, area.height);
    let paragraph = paragraph.scroll((offset.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(paragraph, content_area);

    if total > height && area.width > 1 {
        let track = height as u16;
        let thumb = (((height * height) / total.max(1)).max(1) as u16).min(track.max(1));
        let travel = track.saturating_sub(thumb);
        let pos = if max_scroll == 0 || travel == 0 {
            0
        } else {
            ((offset * travel as usize) / max_scroll) as u16
        };
        let mut sb = Vec::with_capacity(height);
        for row in 0..height {
            let on = (row as u16) >= pos && (row as u16) < pos + thumb;
            sb.push(Line::from(Span::styled(
                if on { "█" } else { "│" },
                Style::new().fg(if on { theme.accent } else { theme.faint }),
            )));
        }
        let bar_area = Rect::new(area.right() - 1, area.y, 1, area.height);
        frame.render_widget(Paragraph::new(sb), bar_area);
    }

    if !app.auto_scroll && app.focus_entry.is_none() && max_scroll > 0 {
        let marker = " ↓ new output ";
        let mw = width(marker) as u16;
        if area.width >= mw + 1 {
            let rect = Rect::new(area.right() - mw, area.bottom() - 1, mw, 1);
            frame.render_widget(Clear, rect);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    marker,
                    Style::new()
                        .fg(theme.chip_fg)
                        .bg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ))),
                rect,
            );
        }
    }
}

pub fn entry_lines(
    entry: &Entry,
    theme: &Theme,
    tick: u64,
    show_details: bool,
) -> Vec<Line<'static>> {
    match entry.kind {
        EntryKind::User => user_lines(entry, theme),
        EntryKind::Assistant => assistant_lines(&entry.text, theme),
        EntryKind::Tool => tool_lines(entry, theme, tick, show_details),
        EntryKind::System => system_lines(&entry.text, theme),
        EntryKind::Error => error_lines(&entry.text, theme),
    }
}

fn user_lines(entry: &Entry, theme: &Theme) -> Vec<Line<'static>> {
    let stamp = chrono::DateTime::<chrono::Local>::from(entry.created_at)
        .format("%H:%M")
        .to_string();
    let mut out = Vec::new();
    for (i, part) in split_lines(&entry.text).into_iter().enumerate() {
        let mut spans = vec![Span::styled(
            "▌ ",
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        )];
        if i == 0 {
            spans.push(Span::styled(
                format!("{stamp} "),
                Style::new().fg(theme.dim),
            ));
        } else {
            spans.push(Span::raw("     "));
        }
        spans.push(Span::styled(part.to_string(), Style::new().fg(theme.user)));
        out.push(Line::from(spans));
    }
    out
}

fn assistant_lines(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let marker = Span::styled(
        "✦ ",
        Style::new()
            .fg(theme.assistant)
            .add_modifier(Modifier::BOLD),
    );
    if text.trim().is_empty() {
        return vec![Line::from(vec![
            marker,
            Span::styled("…", Style::new().fg(theme.dim)),
        ])];
    }
    markdown::render(text, theme, marker, "  ")
}

fn fmt_duration(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else if ms >= 10 {
        format!("{ms}ms")
    } else {
        format!("{}ms", ms.max(1))
    }
}

fn tool_lines(entry: &Entry, theme: &Theme, tick: u64, show_details: bool) -> Vec<Line<'static>> {
    let status = entry.status.as_deref().unwrap_or("");
    let (glyph, color) = match status {
        "ok" => ("✔", theme.success),
        "error" => ("✖", theme.error),
        "running" => (spinner(tick), theme.warn),
        _ => ("•", theme.dim),
    };
    let mut spans = vec![
        Span::styled("  ", Style::new()),
        Span::styled(
            format!("{glyph} "),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(entry.text.clone(), Style::new().fg(theme.text)),
    ];
    let elapsed = if status == "running" {
        entry.started_at.map(|s| s.elapsed().as_millis() as u64)
    } else {
        entry.duration_ms
    };
    if let Some(ms) = elapsed {
        spans.push(Span::styled(
            format!("  · {}", fmt_duration(ms)),
            Style::new().fg(theme.dim),
        ));
    }
    let mut out = vec![Line::from(spans)];
    if let Some(detail) = entry
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        let always = status == "error" || detail.starts_with('✓') || detail.starts_with('✗');
        if show_details || always {
            for part in split_lines(detail) {
                let detail_color = if part.starts_with('+') || part.starts_with('✓') {
                    theme.success
                } else if part.starts_with('-') || part.starts_with('✗') {
                    theme.error
                } else if part.starts_with('@') || part.starts_with('$') {
                    theme.info
                } else if part.starts_with('…') {
                    theme.faint
                } else if status == "running" {
                    theme.info
                } else {
                    theme.muted
                };
                out.push(Line::from(vec![
                    Span::styled("    │ ", Style::new().fg(theme.faint)),
                    Span::styled(part.to_string(), Style::new().fg(detail_color)),
                ]));
            }
        }
    }
    out
}

fn system_lines(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for part in split_lines(text) {
        out.push(Line::from(vec![
            Span::styled("  · ", Style::new().fg(theme.faint)),
            Span::styled(part.to_string(), Style::new().fg(theme.muted)),
        ]));
    }
    out
}

fn error_lines(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for part in split_lines(text) {
        out.push(Line::from(vec![
            Span::styled(
                "  ✖ ",
                Style::new().fg(theme.error).add_modifier(Modifier::BOLD),
            ),
            Span::styled(part.to_string(), Style::new().fg(theme.error)),
        ]));
    }
    out
}

fn split_lines(s: &str) -> Vec<&str> {
    let v: Vec<&str> = s.split('\n').collect();
    if v.is_empty() { vec![""] } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::App;

    #[test]
    fn groups_consecutive_tool_entries_tightly() {
        let mut app = App::new(
            "/tmp".into(),
            "/tmp".into(),
            "m".into(),
            "s".into(),
            Vec::new(),
        );
        app.push_user("do it");
        app.push_tool_start("a".into(), "read a.rs".into());
        app.push_tool_end("a", "read a.rs", false);
        app.push_tool_start("b".into(), "edit b.rs".into());
        app.push_tool_end("b", "edit b.rs", false);
        let lines = entry_lines(app.entries.last().unwrap(), &app.theme, 0, true);
        assert!(lines[0].to_string().contains("edit b.rs"));
    }
}
