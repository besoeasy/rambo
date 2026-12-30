//! Transcript rendering: prompts, markdown answers, tool activity and status
//! entries.

use crate::tui::app::{App, Entry, EntryKind};
use crate::tui::ui::markdown;
use crate::tui::ui::theme::{spinner, Theme};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

pub fn draw(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (i, entry) in app.entries.iter().enumerate() {
        if i > 0 {
            lines.push(Line::raw(""));
        }
        lines.extend(entry_lines(entry, theme, app.tick));
    }
    let paragraph = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .style(Style::new().bg(ratatui::style::Color::Reset));
    let width = area.width.max(1);
    let height = area.height as usize;
    let total = paragraph.line_count(width);
    let max_scroll = total.saturating_sub(height);
    let offset = if app.auto_scroll {
        max_scroll
    } else {
        max_scroll.saturating_sub(app.scroll_back)
    };
    let paragraph = paragraph.scroll((offset.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(paragraph, area);
}

pub fn entry_lines(entry: &Entry, theme: &Theme, tick: u64) -> Vec<Line<'static>> {
    let text = entry.text.clone();
    match entry.kind {
        EntryKind::User => user_lines(&text, theme),
        EntryKind::Assistant => assistant_lines(&text, theme),
        EntryKind::Tool => tool_lines(entry, theme, tick),
        EntryKind::System => system_lines(&text, theme),
        EntryKind::Error => error_lines(&text, theme),
    }
}

fn user_lines(text: &str, theme: &Theme) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for part in split_lines(text) {
        out.push(Line::from(vec![
            Span::styled(
                "▌ ",
                Style::new()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(part.to_string(), Style::new().fg(theme.user)),
        ]));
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

fn tool_lines(entry: &Entry, theme: &Theme, tick: u64) -> Vec<Line<'static>> {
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
    if !status.is_empty() && status != "ok" {
        spans.push(Span::styled(
            format!("  {status}"),
            Style::new().fg(color),
        ));
    }
    let mut out = vec![Line::from(spans)];
    if let Some(detail) = entry.detail.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        let detail_color = if detail.starts_with('✗') || status == "error" {
            theme.error
        } else if detail.starts_with('✓') {
            theme.success
        } else if status == "running" {
            theme.info
        } else {
            theme.muted
        };
        for part in split_lines(detail) {
            out.push(Line::from(vec![
                Span::styled("    │ ", Style::new().fg(theme.faint)),
                Span::styled(part.to_string(), Style::new().fg(detail_color)),
            ]));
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
