//! Rendering: header, transcript, command popup, composer, footer and
//! inline permission modal.

use crate::tui::app::{
    AgentMode, App, ConnectStep, Entry, EntryKind, QuestionState, SessionPicker, SideQuestion,
};
use crate::tui::model_wizard::ModelStep;
use ratatui::Frame;
use ratatui::prelude::Stylize;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let suggest_h = if app.show_suggestions && !app.suggestions.is_empty() {
        (app.suggestions.len().min(8) as u16) + 2
    } else {
        0
    };
    let file_h = if app.show_file_suggestions && !app.file_suggestions.is_empty() {
        (app.file_suggestions.len().min(8) as u16) + 2
    } else {
        0
    };
    let wizard_h = app
        .model_wizard
        .as_ref()
        .map(|w| w.popup_height())
        .unwrap_or(0);
    let popup_h = suggest_h.max(file_h).max(wizard_h);
    let show_next = app.next_open
        && !app.next_actions.is_empty()
        && app.connect.is_none()
        && app.model_wizard.is_none()
        && app.question.is_none();
    let next_h = if show_next { 4 } else { 0 };
    let jobs_h = if app.jobs_open { (app.jobs.len().min(6) as u16 + 2).max(4) } else { 0 };
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(popup_h),
        Constraint::Length(next_h),
        Constraint::Length(jobs_h),
        Constraint::Length(3),
        Constraint::Length(1),
    ])
    .split(area);

    draw_header(frame, chunks[0], app);
    draw_transcript(frame, chunks[1], app);
    if popup_h > 0 {
        if wizard_h > 0 {
            draw_model_picker(frame, chunks[2], app);
        } else if file_h > 0 {
            draw_file_suggestions(frame, chunks[2], app);
        } else {
            draw_suggestions(frame, chunks[2], app);
        }
    }
    if next_h > 0 {
        draw_next_actions(frame, chunks[3], app);
    }
    if jobs_h > 0 {
        draw_jobs(frame, chunks[4], app);
    }
    draw_composer(frame, chunks[5], app);
    draw_footer(frame, chunks[6], app);
    if let Some(picker) = &app.session_picker {
        draw_session_picker(frame, area, app, picker);
    }
    if let Some(side) = &app.side {
        draw_side(frame, area, side);
    }
    if let Some(p) = app.permissions.front() {
        draw_permission(frame, area, &p.tool, &p.detail);
    }
    if let Some(q) = &app.question {
        draw_question(frame, area, q);
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let mode_color = match app.mode {
        AgentMode::Build => Color::Green,
        AgentMode::Plan => Color::Yellow,
    };
    let mode = format!(" {} ", app.mode.label());
    let project = format!(" {} ", app.project);
    let meta = format!(" {}  session {} ", app.model, app.session);
    let line = Line::from(vec![
        Span::styled(" Rambo ", Style::new().fg(Color::Black).bg(Color::Cyan).bold()),
        Span::raw(" "),
        Span::styled(mode, Style::new().fg(Color::Black).bg(mode_color).bold()),
        Span::raw(" "),
        Span::styled(project, Style::new().fg(Color::White)),
        Span::styled(meta, Style::new().fg(Color::DarkGray)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn entry_lines(entry: &Entry) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let text = entry.text.clone();
    match entry.kind {
        EntryKind::User => {
            for (i, part) in split_lines(&text).into_iter().enumerate() {
                let prefix = if i == 0 { "› " } else { "  " };
                out.push(Line::from(vec![
                    Span::styled(prefix, Style::new().fg(Color::Cyan).bold()),
                    Span::styled(part.to_string(), Style::new().fg(Color::White).bold()),
                ]));
            }
        }
        EntryKind::Assistant => {
            for part in split_lines(&text) {
                out.push(Line::from(vec![
                    Span::styled("● ", Style::new().fg(Color::Magenta).bold()),
                    Span::raw(part.to_string()),
                ]));
            }
        }
        EntryKind::Tool => {
            let status = entry.status.as_deref().unwrap_or("");
            let color = match status {
                "ok" => Color::Green,
                "error" => Color::Red,
                "running" => Color::Yellow,
                _ => Color::Gray,
            };
            out.push(Line::from(vec![
                Span::styled("  ⚙ ", Style::new().fg(Color::DarkGray)),
                Span::styled(entry.text.clone(), Style::new().fg(Color::Gray)),
                Span::styled(format!("  {status}"), Style::new().fg(color)),
            ]));
            if let Some(detail) = entry.detail.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                let detail_color = if detail.starts_with('✗') || status == "error" {
                    Color::Red
                } else if detail.starts_with('✓') {
                    Color::Green
                } else if status == "running" {
                    Color::Cyan
                } else {
                    Color::DarkGray
                };
                for part in split_lines(detail) {
                    out.push(Line::from(vec![
                        Span::styled("      ↳ ", Style::new().fg(Color::DarkGray)),
                        Span::styled(part.to_string(), Style::new().fg(detail_color)),
                    ]));
                }
            }
        }
        EntryKind::System => {
            for part in split_lines(&text) {
                out.push(Line::from(Span::styled(
                    format!("  • {part}"),
                    Style::new().fg(Color::DarkGray),
                )));
            }
        }
        EntryKind::Error => {
            for part in split_lines(&text) {
                out.push(Line::from(Span::styled(
                    format!("  ! {part}"),
                    Style::new().fg(Color::Red),
                )));
            }
        }
    }
    out
}

fn split_lines(s: &str) -> Vec<&str> {
    let v: Vec<&str> = s.split('\n').collect();
    if v.is_empty() { vec![""] } else { v }
}

fn draw_transcript(frame: &mut Frame, area: Rect, app: &mut App) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    for (i, entry) in app.entries.iter().enumerate() {
        if i > 0 {
            lines.push(Line::raw(""));
        }
        lines.extend(entry_lines(entry));
    }
    let paragraph = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .style(Style::new().bg(Color::Reset));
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

fn draw_suggestions(frame: &mut Frame, area: Rect, app: &App) {
    let visible = area.height.saturating_sub(2) as usize;
    let start = app.selected.saturating_sub(visible.saturating_sub(1));
    let mut lines = Vec::new();
    for (i, item) in app.suggestions.iter().enumerate().skip(start).take(visible) {
        let selected = i == app.selected;
        let prefix = if selected { "▶ " } else { "  " };
        let name_style = if selected {
            Style::new().fg(Color::Black).bg(Color::Cyan).bold()
        } else {
            Style::new().fg(Color::Cyan)
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::new().fg(Color::Cyan)),
            Span::styled(format!("/{}", item.name), name_style),
            Span::raw("  "),
            Span::styled(item.description.clone(), Style::new().fg(Color::DarkGray)),
        ]));
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::DarkGray))
        .title(" Commands — Tab complete · Enter run ");
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_file_suggestions(frame: &mut Frame, area: Rect, app: &App) {
    let visible = area.height.saturating_sub(2) as usize;
    let start = app.selected.saturating_sub(visible.saturating_sub(1));
    let mut lines = Vec::new();
    for (i, path) in app.file_suggestions.iter().enumerate().skip(start).take(visible) {
        let selected = i == app.selected;
        let prefix = if selected { "▶ " } else { "  " };
        let style = if selected {
            Style::new().fg(Color::Black).bg(Color::Cyan).bold()
        } else {
            Style::new().fg(Color::Cyan)
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::new().fg(Color::Cyan)),
            Span::styled(format!("@{path}"), style),
        ]));
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::DarkGray))
        .title(" Files — Tab complete · Enter attach · Esc close ");
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_model_picker(frame: &mut Frame, area: Rect, app: &App) {
    let Some(wiz) = &app.model_wizard else {
        return;
    };
    let items = wiz.options();
    let visible = area.height.saturating_sub(2) as usize;
    let start = wiz.selected.saturating_sub(visible.saturating_sub(1));
    let mut lines = Vec::new();
    for (i, item) in items.iter().enumerate().skip(start).take(visible) {
        let selected = i == wiz.selected;
        let prefix = if selected { "▶ " } else { "  " };
        let style = if selected {
            Style::new().fg(Color::Black).bg(Color::Yellow).bold()
        } else {
            Style::new().fg(Color::White)
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::new().fg(Color::Yellow)),
            Span::styled(item.clone(), style),
        ]));
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::Yellow))
        .title(wiz.popup_title());
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_next_actions(frame: &mut Frame, area: Rect, app: &App) {
    let mut lines = Vec::new();
    for (i, action) in app.next_actions.iter().take(2).enumerate() {
        let selected = app.next_selected == Some(i);
        let (num_style, text_style, prefix) = if selected {
            (
                Style::new().fg(Color::Black).bg(Color::Yellow).bold(),
                Style::new().fg(Color::Black).bg(Color::Yellow).bold(),
                "▶",
            )
        } else {
            (
                Style::new().fg(Color::Black).bg(Color::Cyan).bold(),
                Style::new().fg(Color::White),
                " ",
            )
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{prefix} {} ", i + 1), num_style),
            Span::raw(" "),
            Span::styled(action.clone(), text_style),
        ]));
    }
    let focused = app.next_selected.is_some();
    let title = if focused {
        " Next actions — ↑/↓ select · Enter run · Esc close "
    } else {
        " Next actions "
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(if focused { Color::Yellow } else { Color::Cyan }))
        .title(title);
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: true }),
        area,
    );
}

fn draw_jobs(frame: &mut Frame, area: Rect, app: &App) {
    let mut lines = Vec::new();
    if app.jobs.is_empty() {
        lines.push(Line::from(Span::styled("  No terminal jobs. (agent can use terminal tool)", Style::new().fg(Color::DarkGray))));
    } else {
        for (i, j) in app.jobs.iter().enumerate() {
            let selected = i == app.jobs_selected;
            let status = if j.running { "running" } else { "exited" };
            let code = j.exit_code.map(|c| c.to_string()).unwrap_or_else(|| "-".into());
            let style = if selected { Style::new().fg(Color::Black).bg(Color::Yellow).bold() } else if j.running { Style::new().fg(Color::Green) } else { Style::new().fg(Color::DarkGray) };
            let prefix = if selected { "▶ " } else { "  " };
            let cmd = j.command.chars().take(60).collect::<String>();
            lines.push(Line::from(vec![
                Span::styled(prefix, Style::new().fg(Color::Yellow)),
                Span::styled(format!("{} ", j.id), style),
                Span::styled(format!("[{status} code:{code}] "), style),
                Span::styled(cmd, style),
            ]));
        }
    }
    let block = Block::default().borders(Borders::ALL).border_style(Style::new().fg(Color::Cyan)).title(" Jobs — ↑/↓ select · k kill · r refresh · Esc close ");
    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: true }), area);
}

fn draw_composer(frame: &mut Frame, area: Rect, app: &mut App) {
    let (title, border) = if let Some(w) = &app.connect {
        let t = match w.step {
            ConnectStep::BaseUrl => " /connect · API URL (Enter next · Esc cancel) ",
            ConnectStep::ApiKey => " /connect · API key optional (Enter next · Esc cancel) ",
            ConnectStep::Priority => " /connect · Priority 1-1000 (Enter save · Esc cancel) ",
        };
        (t.to_string(), Color::Yellow)
    } else if let Some(w) = &app.model_wizard {
        let t = match w.step {
            ModelStep::Role => " /model · Select role (↑/↓ Enter · Esc cancel) ",
            ModelStep::PickModel => " /model · Select model (↑/↓ Enter · Esc cancel) ",
            ModelStep::CustomModel => " /model · Custom model name (Enter next · Esc cancel) ",
            ModelStep::ContextSize => " /model · Context size optional (e.g. 128000 or 128k) ",
            ModelStep::Features => " /model · Features optional (comma-separated: tools,vision) ",
        };
        (t.to_string(), Color::Yellow)
    } else if app.shell_mode {
        (
            " Shell — type a command · Enter run · Esc exit ".to_string(),
            Color::Green,
        )
    } else if app.busy {
        (" Message (running…) ".to_string(), Color::Yellow)
    } else {
        (" Message ".to_string(), Color::Cyan)
    };
    let is_api_key = matches!(
        app.connect.as_ref().map(|w| w.step),
        Some(ConnectStep::ApiKey)
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(border))
        .title(title);
    let inner = block.inner(area);
    let width = inner.width.max(1) as usize;
    let shell_prefix = app.shell_mode;
    let usable_width = if shell_prefix {
        width.saturating_sub(2).max(1)
    } else {
        width
    };
    let start = if app.cursor >= usable_width {
        app.cursor - usable_width + 1
    } else {
        0
    };
    let end = (start + usable_width).min(app.input.len());
    let raw: String = app.input[start..end].iter().collect();
    let visible: String = if is_api_key {
        raw.chars().map(|_| '•').collect()
    } else {
        raw
    };
    let shown = if shell_prefix {
        format!("! {visible}")
    } else {
        visible
    };
    frame.render_widget(Paragraph::new(shown).block(block), area);
    let picker_step = app
        .model_wizard
        .as_ref()
        .map(|w| matches!(w.step, ModelStep::Role | ModelStep::PickModel))
        .unwrap_or(false);
    if app.permissions.is_empty()
        && app.side.is_none()
        && app.question.is_none()
        && !picker_step
        && inner.width > 0
        && inner.height > 0
    {
        let offset = app.cursor.saturating_sub(start) + if shell_prefix { 2 } else { 0 };
        let x = inner.x + offset as u16;
        let max_x = inner.x + inner.width - 1;
        frame.set_cursor_position((x.min(max_x), inner.y));
    }
}

fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    let busy = if app.busy { "[running] " } else { "" };
    let hints = if app.connect.is_some() || app.model_wizard.is_some() {
        "↑/↓ select · Enter next · Esc cancel · Ctrl+U clear"
    } else {
        "Enter send · @file · ! shell · / cmds · Ctrl+J jobs · Shift+Tab mode · Ctrl+X quit"
    };
    let tok_color = if app.input_tokens + app.output_tokens > 0 {
        Color::Cyan
    } else {
        Color::DarkGray
    };
    let tokens = format!(
        "tok ↑{} ↓{}  ",
        fmt_tokens(app.input_tokens),
        fmt_tokens(app.output_tokens)
    );
    let running = app.running_jobs();
    let jobs = if running > 0 { format!("jobs:{running}  ") } else { String::new() };
    let line = Line::from(vec![
        Span::styled(
            format!(" {busy}{}  ", app.status),
            Style::new().fg(if app.busy { Color::Yellow } else { Color::DarkGray }),
        ),
        Span::styled(jobs, Style::new().fg(Color::Green)),
        Span::styled(tokens, Style::new().fg(tok_color)),
        Span::styled(hints, Style::new().fg(Color::DarkGray)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_session_picker(frame: &mut Frame, area: Rect, app: &App, picker: &SessionPicker) {
    let width = area.width.saturating_sub(8).clamp(44, 96).min(area.width);
    let height = (picker.items.len() as u16 + 2).clamp(5, 16).min(area.height);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let rect = Rect::new(x, y, width, height);
    frame.render_widget(Clear, rect);
    let visible = height.saturating_sub(2) as usize;
    let start = if picker.selected >= visible {
        picker.selected + 1 - visible
    } else {
        0
    };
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
        let prefix = if selected { "▶ " } else { "  " };
        let style = if selected {
            Style::new().fg(Color::Black).bg(Color::Cyan).bold()
        } else {
            Style::new().fg(Color::White)
        };
        let mut spans = vec![
            Span::styled(prefix, Style::new().fg(Color::Cyan)),
            Span::styled(format!("{}. ", i + 1), style),
            Span::styled(item.title.clone(), style),
            Span::styled(format!("  {}", item.short_id()), Style::new().fg(Color::DarkGray)),
        ];
        if current {
            spans.push(Span::styled(
                "  (current)",
                Style::new().fg(Color::Green),
            ));
        }
        lines.push(Line::from(spans));
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::Cyan).bold())
        .title(" Sessions — ↑/↓ select · Enter resume · Esc close ");
    frame.render_widget(Paragraph::new(lines).block(block), rect);
}

fn draw_side(frame: &mut Frame, area: Rect, side: &SideQuestion) {
    let width = area.width.saturating_sub(8).clamp(40, 88);
    let height = area.height.saturating_sub(6).clamp(8, 18).min(area.height);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let rect = Rect::new(x, y, width, height);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::Cyan).bold())
        .title(" Side question — Esc close · c copy · ↑/↓ scroll ");
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        format!("Q: {}", side.question),
        Style::new().fg(Color::White).bold(),
    )));
    lines.push(Line::raw(""));
    if let Some(err) = &side.error {
        lines.push(Line::from(Span::styled(
            format!("Error: {err}"),
            Style::new().fg(Color::Red),
        )));
    } else if side.answer.is_empty() {
        if side.loading {
            lines.push(Line::from(Span::styled(
                "Thinking…",
                Style::new().fg(Color::Yellow),
            )));
        } else {
            lines.push(Line::from(Span::styled(
                "(no answer)",
                Style::new().fg(Color::DarkGray),
            )));
        }
    } else {
        for part in side.answer.split('\n') {
            lines.push(Line::from(part.to_string()));
        }
        if side.loading {
            lines.push(Line::from(Span::styled(
                "…",
                Style::new().fg(Color::Yellow),
            )));
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false })
            .scroll((side.scroll.min(u16::MAX as usize) as u16, 0)),
        rect,
    );
}

fn draw_permission(frame: &mut Frame, area: Rect, tool: &str, detail: &str) {
    let width = area.width.saturating_sub(8).clamp(20, 76);
    let height = 7.min(area.height);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let rect = Rect::new(x, y, width, height);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::Yellow).bold())
        .title(" Permission required ");
    let text = vec![
        Line::from(Span::styled(
            format!("Allow tool: {tool}"),
            Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
        )),
        Line::from(detail.to_string()),
        Line::raw(""),
        Line::from(vec![
            Span::styled("[y] allow", Style::new().fg(Color::Green).bold()),
            Span::raw("   "),
            Span::styled("[n] deny", Style::new().fg(Color::Red).bold()),
        ]),
    ];
    frame.render_widget(
        Paragraph::new(text)
            .block(block)
            .wrap(Wrap { trim: false }),
        rect,
    );
}


fn draw_question(frame: &mut Frame, area: Rect, state: &QuestionState) {
    let req = &state.prompt.request;
    let width = area.width.saturating_sub(10).clamp(40, 84);
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        req.question.clone(),
        Style::new().fg(Color::White).bold(),
    )));
    if req.multiple {
        lines.push(Line::from(Span::styled(
            "Select one or more (Space toggles)",
            Style::new().fg(Color::DarkGray),
        )));
    }
    lines.push(Line::raw(""));
    for (i, opt) in req.options.iter().enumerate() {
        let selected = !state.custom_mode && state.selected == i;
        let prefix = if selected { "▶ " } else { "  " };
        let mark = if req.multiple {
            if state.checked.get(i).copied().unwrap_or(false) {
                "[x]"
            } else {
                "[ ]"
            }
        } else if selected {
            "●"
        } else {
            "○"
        };
        let style = if selected {
            Style::new().fg(Color::Black).bg(Color::Yellow).bold()
        } else {
            Style::new().fg(Color::White)
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::new().fg(Color::Yellow)),
            Span::styled(format!("{mark} "), style),
            Span::styled(opt.label.clone(), style),
        ]));
        if !opt.description.is_empty() {
            lines.push(Line::from(Span::styled(
                format!("    {}", opt.description),
                Style::new().fg(Color::DarkGray),
            )));
        }
    }
    if req.allow_custom {
        let idx = req.options.len();
        let selected = !state.custom_mode && state.selected == idx;
        let prefix = if selected { "▶ " } else { "  " };
        let label = if state.custom_mode {
            let text: String = state.custom_input.iter().collect();
            format!("Other: {text}▌")
        } else {
            "Other (custom answer)".to_string()
        };
        let style = if selected || state.custom_mode {
            Style::new().fg(Color::Black).bg(Color::Yellow).bold()
        } else {
            Style::new().fg(Color::White)
        };
        lines.push(Line::from(vec![
            Span::styled(prefix, Style::new().fg(Color::Yellow)),
            Span::styled("  ", style),
            Span::styled(label, style),
        ]));
    }
    lines.push(Line::raw(""));
    let hint = if state.custom_mode {
        "Enter submit · Esc back · Ctrl+U clear"
    } else if req.multiple {
        "↑/↓ select · Space toggle · Enter confirm · Esc cancel"
    } else {
        "↑/↓ select · Enter confirm · Esc cancel"
    };
    lines.push(Line::from(Span::styled(hint, Style::new().fg(Color::DarkGray))));
    let inner_width = width.saturating_sub(4).max(1) as usize;
    let wrap_extra = req.question.chars().count() / inner_width;
    let height = (lines.len() as u16 + wrap_extra as u16 + 2).min(area.height);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let rect = Rect::new(x, y, width, height);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::new().fg(Color::Yellow).bold())
        .title(format!(" {} ", req.header));
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        rect,
    );
}
