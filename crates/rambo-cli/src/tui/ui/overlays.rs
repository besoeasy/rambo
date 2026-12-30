//! Centered modal overlays: session picker, side questions, permission
//! dialogs and structured questions.

use crate::tui::app::{App, QuestionState, SessionPicker, SideQuestion};
use crate::tui::ui::markdown;
use crate::tui::ui::theme::{clip, fill_row, spinner, width, Theme};
use ratatui::layout::Rect;
use ratatui::prelude::Stylize;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Wrap};
use ratatui::Frame;

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

pub fn draw_session_picker(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    picker: &SessionPicker,
    theme: &Theme,
) {
    let modal_w = area.width.saturating_sub(8).clamp(44, 96).min(area.width);
    let height = (picker.items.len() as u16 + 2).clamp(5, 16).min(area.height);
    if modal_w < 4 || height < 3 {
        return;
    }
    let rect = centered(area, modal_w, height);
    frame.render_widget(Clear, rect);
    let visible = height.saturating_sub(2) as usize;
    let start = if picker.selected >= visible {
        picker.selected + 1 - visible
    } else {
        0
    };
    let inner_w = modal_w.saturating_sub(2) as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (i, item) in picker
        .items
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
    {
        let selected = i == picker.selected;
        let current = app.session_file.as_deref() == Some(item.path.as_path());
        let bg = if selected { theme.selected_bg } else { Color::Reset };
        let fg = if selected { theme.selected_fg } else { theme.text };
        let row_style = if selected {
            Style::new()
                .fg(fg)
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(fg)
        };
        let show_id = inner_w >= 34;
        let show_current = current && inner_w >= 42;
        let short_id = item.short_id();
        let reserved = if show_id { 2 + width(&short_id) } else { 0 }
            + if show_current { 10 } else { 0 };
        let title_budget = inner_w.saturating_sub(2 + 5 + reserved);
        let title = clip(&item.title, title_budget.max(4));
        let mut spans = vec![
            Span::styled(
                if selected { "▸ " } else { "  " },
                if selected {
                    row_style
                } else {
                    Style::new().fg(theme.accent)
                },
            ),
            Span::styled(
                format!("{}. ", i + 1),
                if selected {
                    row_style
                } else {
                    Style::new().fg(theme.dim)
                },
            ),
            Span::styled(title, row_style),
        ];
        if show_id {
            spans.push(Span::styled(
                format!("  {short_id}"),
                if selected {
                    Style::new().fg(fg).bg(bg)
                } else {
                    Style::new().fg(theme.faint)
                },
            ));
        }
        if show_current {
            spans.push(Span::styled(
                "  current",
                if selected {
                    Style::new().fg(fg).bg(bg)
                } else {
                    Style::new().fg(theme.success)
                },
            ));
        }
        if selected {
            spans = fill_row(spans, inner_w, Style::new().bg(bg));
        }
        lines.push(Line::from(spans));
    }
    let title = format!(
        "Sessions · {} · ↑/↓ Enter resume · Esc",
        picker.items.len()
    );
    frame.render_widget(
        Paragraph::new(lines).block(theme.panel(title, theme.accent)),
        rect,
    );
}

pub fn draw_side(frame: &mut Frame, area: Rect, side: &SideQuestion, theme: &Theme) {
    let width = area.width.saturating_sub(8).clamp(40, 88).min(area.width);
    let max_height = area.height.saturating_sub(4).clamp(6, 18).min(area.height);
    if width < 4 || max_height < 3 {
        return;
    }
    let inner_w = width.saturating_sub(2).max(1) as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(vec![
        Span::styled(
            "? ",
            Style::new().fg(theme.info).add_modifier(Modifier::BOLD),
        ),
        Span::styled(side.question.clone(), Style::new().fg(theme.text).bold()),
    ]));
    lines.push(Line::raw(""));
    if let Some(err) = &side.error {
        lines.push(Line::from(vec![
            Span::styled(
                "✖ ",
                Style::new().fg(theme.error).add_modifier(Modifier::BOLD),
            ),
            Span::styled(err.clone(), Style::new().fg(theme.error)),
        ]));
    } else if side.answer.is_empty() {
        if side.loading {
            lines.push(Line::from(Span::styled(
                format!("{} Thinking…", spinner(side.id)),
                Style::new().fg(theme.warn),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                "(no answer)",
                Style::new().fg(theme.dim),
            )));
        }
    } else {
        lines.extend(markdown::render(&side.answer, theme, Span::raw(""), ""));
        if side.loading {
            lines.push(Line::from(Span::styled(
                format!("{} …", spinner(side.id)),
                Style::new().fg(theme.warn),
            )));
        }
    }
    let needed = Paragraph::new(lines.clone())
        .wrap(Wrap { trim: false })
        .line_count(inner_w as u16) as u16
        + 2;
    let height = needed.min(max_height);
    if height < 3 {
        return;
    }
    let rect = centered(area, width, height);
    frame.render_widget(Clear, rect);
    let block = theme.panel("Side question · Esc close · c copy · ↑/↓ scroll", theme.info);
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false })
            .scroll((side.scroll.min(u16::MAX as usize) as u16, 0)),
        rect,
    );
}

pub fn draw_permission(
    frame: &mut Frame,
    area: Rect,
    tool: &str,
    detail: &str,
    queued: usize,
    theme: &Theme,
) {
    let width = area.width.saturating_sub(8).clamp(36, 72).min(area.width);
    if width < 4 || area.height < 3 {
        return;
    }
    let inner_w = width.saturating_sub(2).max(1) as usize;
    let lines = vec![
        Line::from(Span::styled(
            format!("Allow tool: {tool}"),
            Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            detail.to_string(),
            Style::new().fg(theme.muted),
        )),
        Line::raw(""),
        Line::from(vec![
            Span::styled(
                " y Allow ",
                Style::new()
                    .fg(theme.selected_fg)
                    .bg(theme.success)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                " n Deny ",
                Style::new()
                    .fg(theme.selected_fg)
                    .bg(theme.error)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(
                "Enter allow · Esc deny",
                Style::new().fg(theme.dim),
            ),
        ]),
    ];
    let needed = Paragraph::new(lines.clone())
        .wrap(Wrap { trim: false })
        .line_count(inner_w as u16) as u16
        + 2;
    let height = needed.min(area.height);
    if height < 3 {
        return;
    }
    let rect = centered(area, width, height);
    frame.render_widget(Clear, rect);
    let title = if queued > 0 {
        format!("Permission required · +{queued} queued")
    } else {
        "Permission required".into()
    };
    frame.render_widget(
        Paragraph::new(lines)
            .block(theme.panel(title, theme.warn))
            .wrap(Wrap { trim: false }),
        rect,
    );
}

pub fn draw_question(frame: &mut Frame, area: Rect, state: &QuestionState, theme: &Theme) {
    let req = &state.prompt.request;
    let width = area.width.saturating_sub(8).clamp(36, 84).min(area.width);
    if width < 4 || area.height < 3 {
        return;
    }
    let inner_w = width.saturating_sub(2).max(1) as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        req.question.clone(),
        Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
    )));
    if req.multiple {
        lines.push(Line::from(Span::styled(
            "Select one or more · Space toggles",
            Style::new().fg(theme.info),
        )));
    }
    lines.push(Line::raw(""));
    for (i, opt) in req.options.iter().enumerate() {
        let selected = !state.custom_mode && state.selected == i;
        let bg = if selected { theme.selected_bg } else { Color::Reset };
        let fg = if selected { theme.selected_fg } else { theme.text };
        let row_style = if selected {
            Style::new()
                .fg(fg)
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(fg)
        };
        let checked = state.checked.get(i).copied().unwrap_or(false);
        let mark = if req.multiple {
            if checked {
                "[x]"
            } else {
                "[ ]"
            }
        } else if selected {
            "●"
        } else {
            "○"
        };
        let mut spans = vec![
            Span::styled(
                if selected { "▸ " } else { "  " },
                if selected {
                    row_style
                } else {
                    Style::new().fg(theme.accent)
                },
            ),
            Span::styled(format!("{mark} "), row_style),
            Span::styled(opt.label.clone(), row_style),
        ];
        if selected {
            spans = fill_row(spans, inner_w, Style::new().bg(bg));
        }
        lines.push(Line::from(spans));
        if !opt.description.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("    {}", opt.description),
                Style::new().fg(theme.dim),
            )));
        }
    }
    if req.allow_custom {
        let idx = req.options.len();
        let selected = state.custom_mode || state.selected == idx;
        let bg = if selected { theme.selected_bg } else { Color::Reset };
        let fg = if selected { theme.selected_fg } else { theme.text };
        let row_style = if selected {
            Style::new()
                .fg(fg)
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(fg)
        };
        let label = if state.custom_mode {
            let text: String = state.custom_input.iter().collect();
            format!("  Other: {text}▌")
        } else {
            "    Other (custom answer)".to_string()
        };
        let mut spans = vec![
            Span::styled(
                if selected && !state.custom_mode { "▸ " } else { "  " },
                if selected {
                    row_style
                } else {
                    Style::new().fg(theme.accent)
                },
            ),
            Span::styled(label, row_style),
        ];
        if selected {
            spans = fill_row(spans, inner_w, Style::new().bg(bg));
        }
        lines.push(Line::from(spans));
    }
    lines.push(Line::raw(""));
    let hint = if state.custom_mode {
        "Enter submit · Esc back · Ctrl+U clear"
    } else if req.multiple {
        "↑/↓ select · Space toggle · Enter confirm · Esc cancel"
    } else {
        "↑/↓ select · Enter confirm · Esc cancel"
    };
    lines.push(Line::from(Span::styled(
        hint,
        Style::new().fg(theme.dim),
    )));
    let needed = Paragraph::new(lines.clone())
        .wrap(Wrap { trim: false })
        .line_count(inner_w as u16) as u16
        + 2;
    let height = needed.min(area.height);
    if height < 3 {
        return;
    }
    let rect = centered(area, width, height);
    frame.render_widget(Clear, rect);
    let title = if req.header.trim().is_empty() {
        "Question".to_string()
    } else {
        req.header.trim().to_string()
    };
    frame.render_widget(
        Paragraph::new(lines)
            .block(theme.panel(title, theme.accent))
            .wrap(Wrap { trim: false }),
        rect,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_rect_fits_small_area() {
        let area = Rect::new(0, 0, 20, 6);
        let r = centered(area, 40, 12);
        assert_eq!(r, area);
    }
}
