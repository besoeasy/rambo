//! Command/file popups, model picker, next-action cards and jobs panel.

use crate::tui::app::App;
use crate::tui::ui::theme::{Theme, clip, fill_row, width};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

pub fn draw_suggestions(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let visible = area.height.saturating_sub(2) as usize;
    if visible == 0 {
        return;
    }
    let total = app.suggestions.len();
    let start = app.selected.saturating_sub(visible.saturating_sub(1));
    let inner_w = area.width.saturating_sub(2) as usize;
    let mut lines = Vec::new();
    for (i, item) in app.suggestions.iter().enumerate().skip(start).take(visible) {
        let selected = i == app.selected;
        let bg = if selected {
            theme.selected_bg
        } else {
            Color::Reset
        };
        let fg = if selected {
            theme.selected_fg
        } else {
            theme.text
        };
        let row_style = if selected {
            Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(fg)
        };
        let name = format!("/{}", item.name);
        let name_style = if selected {
            row_style
        } else {
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD)
        };
        let desc_style = if selected {
            Style::new().fg(fg).bg(bg)
        } else {
            Style::new().fg(theme.dim)
        };
        let prefix_style = if selected {
            row_style
        } else {
            Style::new().fg(theme.faint)
        };
        let desc_budget = inner_w.saturating_sub(2 + width(&name) + 2);
        let desc = clip(&item.description, desc_budget);
        let mut spans = vec![
            Span::styled(if selected { "▸ " } else { "  " }, prefix_style),
            Span::styled(name, name_style),
            Span::styled("  ", row_style),
            Span::styled(desc, desc_style),
        ];
        if selected {
            spans = fill_row(spans, inner_w, Style::new().bg(bg));
        }
        lines.push(Line::from(spans));
    }
    let title = if total > visible {
        format!(
            "Commands · {}/{} ↑/↓ · Tab complete · Enter run",
            app.selected + 1,
            total
        )
    } else {
        format!("Commands · {total} · Tab complete · Enter run")
    };
    frame.render_widget(
        Paragraph::new(lines).block(theme.panel(title, theme.accent_dim)),
        area,
    );
}

pub fn draw_file_suggestions(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let visible = area.height.saturating_sub(2) as usize;
    if visible == 0 {
        return;
    }
    let total = app.file_suggestions.len();
    let start = app.selected.saturating_sub(visible.saturating_sub(1));
    let inner_w = area.width.saturating_sub(2) as usize;
    let mut lines = Vec::new();
    for (i, path) in app
        .file_suggestions
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
    {
        let selected = i == app.selected;
        let bg = if selected {
            theme.selected_bg
        } else {
            Color::Reset
        };
        let fg = if selected {
            theme.selected_fg
        } else {
            theme.text
        };
        let row_style = if selected {
            Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(fg)
        };
        let (dir, file) = match path.rfind('/') {
            Some(idx) => (&path[..=idx], &path[idx + 1..]),
            None => ("", path.as_str()),
        };
        let dir_style = if selected {
            Style::new().fg(fg).bg(bg)
        } else {
            Style::new().fg(theme.dim)
        };
        let mut spans = vec![
            Span::styled(
                if selected { "▸ " } else { "  " },
                if selected {
                    row_style
                } else {
                    Style::new().fg(theme.faint)
                },
            ),
            Span::styled("@", Style::new().fg(theme.accent).bg(bg)),
            Span::styled(clip(dir, inner_w.saturating_sub(4)), dir_style),
            Span::styled(
                clip(file, inner_w.saturating_sub(4 + width(dir))),
                if selected {
                    row_style
                } else {
                    Style::new()
                        .fg(theme.accent_bright)
                        .add_modifier(Modifier::BOLD)
                },
            ),
        ];
        if selected {
            spans = fill_row(spans, inner_w, Style::new().bg(bg));
        }
        lines.push(Line::from(spans));
    }
    let title = if total > visible {
        format!(
            "Files · {}/{} ↑/↓ · Tab complete · Enter attach",
            app.selected + 1,
            total
        )
    } else {
        format!("Files · {total} · Tab complete · Enter attach · Esc close")
    };
    frame.render_widget(
        Paragraph::new(lines).block(theme.panel(title, theme.accent_dim)),
        area,
    );
}

pub fn draw_model_picker(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(wiz) = &app.model_wizard else {
        return;
    };
    let visible = area.height.saturating_sub(2) as usize;
    if visible == 0 {
        return;
    }
    let items = wiz.options();
    let start = wiz.selected.saturating_sub(visible.saturating_sub(1));
    let inner_w = area.width.saturating_sub(2) as usize;
    let mut lines = Vec::new();
    for (i, item) in items.iter().enumerate().skip(start).take(visible) {
        let selected = i == wiz.selected;
        let bg = if selected { theme.warn } else { Color::Reset };
        let fg = if selected { theme.chip_fg } else { theme.text };
        let row_style = if selected {
            Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(fg)
        };
        let mut spans = vec![Span::styled(
            if selected { "▸ " } else { "  " },
            if selected {
                row_style
            } else {
                Style::new().fg(theme.faint)
            },
        )];
        if let Some((head, tail)) = item.split_once(" — ") {
            spans.push(Span::styled(head.to_string(), row_style));
            spans.push(Span::styled(
                "  ",
                if selected {
                    Style::new().bg(bg)
                } else {
                    Style::new()
                },
            ));
            spans.push(Span::styled(
                clip(tail, inner_w.saturating_sub(2 + width(head) + 2)),
                if selected {
                    Style::new().fg(fg).bg(bg)
                } else {
                    Style::new().fg(theme.dim)
                },
            ));
        } else {
            spans.push(Span::styled(
                clip(item, inner_w.saturating_sub(2)),
                row_style,
            ));
        }
        if selected {
            spans = fill_row(spans, inner_w, Style::new().bg(bg));
        }
        lines.push(Line::from(spans));
    }
    let title = wiz.popup_title();
    frame.render_widget(
        Paragraph::new(lines).block(theme.panel(title.trim(), theme.warn)),
        area,
    );
}

pub fn draw_setting_picker(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(wiz) = &app.setting_wizard else { return; };
    let visible = area.height.saturating_sub(2) as usize;
    if visible == 0 { return; }
    let items = app.setting_popup_options();
    let selected = match wiz.step {
        crate::tui::app::SettingStep::Section => wiz.section_selected,
        crate::tui::app::SettingStep::SearchProvider => wiz.provider_selected,
        _ => 0,
    };
    let start = selected.saturating_sub(visible.saturating_sub(1));
    let inner_w = area.width.saturating_sub(2) as usize;
    let mut lines = Vec::new();
    for (i, item) in items.iter().enumerate().skip(start).take(visible) {
        let is_sel = i == selected;
        let bg = if is_sel { theme.warn } else { Color::Reset };
        let fg = if is_sel { theme.chip_fg } else { theme.text };
        let row_style = if is_sel { Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD) } else { Style::new().fg(fg) };
        let mut spans = vec![Span::styled(if is_sel { "▸ " } else { "  " }, if is_sel { row_style } else { Style::new().fg(theme.faint) })];
        spans.push(Span::styled(item.clone(), row_style));
        let used = if is_sel { 2 + item.chars().count() } else { 2 + item.chars().count() };
        if used < inner_w { spans.push(Span::styled(" ".repeat(inner_w - used), if is_sel { Style::new().bg(bg) } else { Style::new() })); }
        lines.push(Line::from(spans));
    }
    let title = app.setting_popup_title();
    frame.render_widget(Paragraph::new(lines).block(theme.panel(title, theme.accent_dim)), area);
}

pub fn draw_next_actions(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let focused = app.next_selected.is_some();
    let inner_w = area.width.saturating_sub(2) as usize;
    let mut lines = Vec::new();
    for (i, action) in app.next_actions.iter().take(2).enumerate() {
        let selected = app.next_selected == Some(i);
        let bg = if selected {
            theme.selected_bg
        } else {
            Color::Reset
        };
        let fg = if selected {
            theme.selected_fg
        } else {
            theme.text
        };
        let row_style = if selected {
            Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(fg)
        };
        let num_style = if selected {
            row_style
        } else {
            Style::new()
                .fg(theme.chip_fg)
                .bg(theme.accent_dim)
                .add_modifier(Modifier::BOLD)
        };
        let text = clip(action, inner_w.saturating_sub(6));
        let mut spans = vec![
            Span::styled(if selected { " ▸ " } else { "   " }, row_style),
            Span::styled(format!(" {} ", i + 1), num_style),
            Span::styled(" ", row_style),
            Span::styled(text, row_style),
        ];
        if selected {
            spans = fill_row(spans, inner_w, Style::new().bg(bg));
        }
        lines.push(Line::from(spans));
    }
    let title = if focused {
        "Next actions · ↑/↓ select · Enter run · Esc"
    } else {
        "Next actions · 1/2 run · Ctrl+N select"
    };
    let color = if focused {
        theme.accent
    } else {
        theme.accent_dim
    };
    frame.render_widget(Paragraph::new(lines).block(theme.panel(title, color)), area);
}

pub fn draw_search(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(state) = &app.search else {
        return;
    };
    if area.width < 4 || area.height < 3 {
        return;
    }
    let inner_w = area.width.saturating_sub(2) as usize;
    let query: String = state.query.iter().collect();
    let title = if state.matches.is_empty() {
        "Find · ↑/↓ next · Enter select · Ctrl+Y copy · Esc close".to_string()
    } else {
        format!(
            "Find · {}/{} · ↑/↓ next · Enter select · Ctrl+Y copy · Esc close",
            state.current + 1,
            state.matches.len()
        )
    };
    let preview = state
        .matches
        .get(state.current)
        .and_then(|&i| app.entries.get(i))
        .map(|e| {
            e.text
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let mut spans = vec![
        Span::styled(
            "/ ",
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(query.clone(), Style::new().fg(theme.text)),
        Span::styled("▌", Style::new().fg(theme.accent)),
    ];
    let used = width("/ ") + width(&query) + 1;
    if used + 4 < inner_w && !preview.is_empty() {
        spans.push(Span::styled("  ", Style::new()));
        spans.push(Span::styled(
            clip(&preview, inner_w.saturating_sub(used + 2)),
            Style::new().fg(theme.dim),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).block(theme.panel(title, theme.accent)),
        area,
    );
}

pub fn draw_jobs(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let inner_w = area.width.saturating_sub(2) as usize;
    let visible = area.height.saturating_sub(2) as usize;
    let mut lines = Vec::new();
    if app.jobs.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No terminal jobs — the agent can start persistent ones with terminal.",
            Style::new().fg(theme.dim),
        )));
    } else if visible > 0 {
        let start = app.jobs_selected.saturating_sub(visible.saturating_sub(1));
        for (i, j) in app.jobs.iter().enumerate().skip(start).take(visible) {
            let selected = i == app.jobs_selected;
            let bg = if selected {
                theme.selected_bg
            } else {
                Color::Reset
            };
            let fg = if selected {
                theme.selected_fg
            } else {
                theme.text
            };
            let row_style = if selected {
                Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(fg)
            };
            let status = if j.running { "running" } else { "exited" };
            let code = j
                .exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "–".into());
            let dot = if j.running { "●" } else { "○" };
            let status_color = if j.running { theme.success } else { theme.dim };
            let status_style = if selected {
                row_style
            } else {
                Style::new().fg(status_color)
            };
            let prefix = format!("  {dot} {}  [{status} code:{code}]  ", j.id);
            let cmd = clip(&j.command, inner_w.saturating_sub(width(&prefix)));
            let mut spans = vec![
                Span::styled(
                    format!("  {dot} "),
                    if selected {
                        row_style
                    } else {
                        Style::new().fg(status_color)
                    },
                ),
                Span::styled(
                    format!("{}  ", j.id),
                    if selected {
                        row_style
                    } else {
                        Style::new().fg(theme.text)
                    },
                ),
                Span::styled(format!("[{status} code:{code}]  "), status_style),
                Span::styled(cmd, row_style),
            ];
            if selected {
                spans = fill_row(spans, inner_w, Style::new().bg(bg));
            }
            lines.push(Line::from(spans));
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(theme.panel(
                "Jobs · ↑/↓ select · k kill · r refresh · Esc close",
                theme.accent_dim,
            ))
            .wrap(Wrap { trim: true }),
        area,
    );
}
