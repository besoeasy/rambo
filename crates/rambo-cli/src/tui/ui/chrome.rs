//! Header bar, footer status line and composer.

use crate::tui::app::{AgentMode, App, ConnectStep};
use crate::tui::model_wizard::ModelStep;
use crate::tui::ui::theme::{clip, shorten_path, spinner, width, Theme};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

pub fn draw_header(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let mode_color = match app.mode {
        AgentMode::Build => theme.build,
        AgentMode::Plan => theme.plan,
    };
    let badge = " Rambo ";
    let mode_chip = format!(" {} ", app.mode.label());
    let right = if !app.auto_scroll {
        format!(" ↑ scrolled {} ", app.scroll_back)
    } else if area.width >= 96 {
        format!(" v{} ", crate::VERSION)
    } else {
        String::new()
    };
    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(
            badge,
            Style::new()
                .fg(theme.selected_fg)
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            mode_chip.clone(),
            Style::new()
                .fg(theme.selected_fg)
                .bg(mode_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    let fixed = width(badge) + 1 + width(&mode_chip) + 1;
    let right_w = width(&right);
    let total = area.width as usize;
    let available = total.saturating_sub(fixed + right_w + 1);
    if available > 3 {
        let home = std::env::var("HOME").ok();
        let model_txt = format!("◆ {}", app.model);
        let session_txt = format!("#{}", app.session);
        let mut reserve = 0usize;
        let model_shown = available >= 18;
        if model_shown {
            reserve += width(&model_txt) + 2;
        }
        let session_shown = available >= 34;
        if session_shown {
            reserve += width(&session_txt) + 2;
        }
        let proj_budget = available.saturating_sub(reserve).max(4);
        let proj = shorten_path(&app.project, home.as_deref(), proj_budget);
        let mut used = width(&proj);
        spans.push(Span::styled(
            proj,
            Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
        ));
        if model_shown {
            let rem = available.saturating_sub(used + 2);
            if rem >= 6 {
                let m = clip(&model_txt, rem);
                used += 2 + width(&m);
                spans.push(Span::styled(
                    format!("  {m}"),
                    Style::new().fg(theme.muted),
                ));
            }
        }
        if session_shown {
            let rem = available.saturating_sub(used + 2);
            if rem >= 4 {
                let s = clip(&session_txt, rem);
                spans.push(Span::styled(
                    format!("  {s}"),
                    Style::new().fg(theme.dim),
                ));
            }
        }
    }
    let left_w = Line::from(spans.clone()).width();
    if left_w + right_w <= total {
        let gap = total - left_w - right_w;
        if gap > 0 {
            spans.push(Span::raw(" ".repeat(gap)));
        }
        if !right.is_empty() {
            let color = if !app.auto_scroll {
                theme.warn
            } else {
                theme.dim
            };
            spans.push(Span::styled(right, Style::new().fg(color)));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

pub fn draw_footer(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let busy = app.busy || app.side.as_ref().is_some_and(|s| s.loading);
    let warn_state = app.status.starts_with("No ");
    let dot = if busy { spinner(app.tick) } else { "●" };
    let dot_color = if busy || warn_state {
        theme.warn
    } else {
        theme.success
    };
    let status_color = if busy || warn_state {
        theme.warn
    } else {
        theme.muted
    };
    let tokens = format!(
        "↑{} ↓{}",
        fmt_tokens(app.input_tokens),
        fmt_tokens(app.output_tokens)
    );
    let right = format!("{tokens} ");
    let right_w = width(&right);
    let total = area.width as usize;
    let left_budget = total.saturating_sub(right_w + 2).max(1);
    let status = clip(&app.status, left_budget.saturating_sub(2));
    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(
            format!(" {dot} "),
            Style::new()
                .fg(dot_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(status.clone(), Style::new().fg(status_color)),
    ];
    let mut used = width(&format!(" {dot} ")) + width(&status);
    let running = app.running_jobs();
    if running > 0 {
        let jobs = format!("  ▸ {running} job{}", if running == 1 { "" } else { "s" });
        if used + width(&jobs) + right_w + 2 <= total {
            used += width(&jobs);
            spans.push(Span::styled(jobs, Style::new().fg(theme.info)));
        }
    }
    let gap = total.saturating_sub(used + right_w);
    let hints = footer_hints(app, busy);
    let hint = hints
        .iter()
        .find(|h| width(h) <= gap.saturating_sub(3))
        .copied()
        .unwrap_or("");
    if !hint.is_empty() {
        spans.push(Span::styled("  │ ", Style::new().fg(theme.faint)));
        spans.push(Span::styled(hint.to_string(), Style::new().fg(theme.dim)));
        used += 4 + width(hint);
    }
    let pad = total.saturating_sub(used + right_w);
    if pad > 0 {
        spans.push(Span::raw(" ".repeat(pad)));
    }
    if used + pad + right_w <= total {
        let tok_color = if app.input_tokens + app.output_tokens > 0 {
            theme.info
        } else {
            theme.dim
        };
        spans.push(Span::styled(right, Style::new().fg(tok_color)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn footer_hints(app: &App, busy: bool) -> Vec<&'static str> {
    if app.connect.is_some() || app.model_wizard.is_some() {
        vec![
            "↑/↓ select · Enter next · Esc cancel · Ctrl+U clear",
            "↑/↓ select · Enter next · Esc cancel",
        ]
    } else if app.question.is_some() {
        vec!["↑/↓ select · Enter confirm · Esc cancel"]
    } else if !app.permissions.is_empty() {
        vec!["y allow · n deny · Enter allow · Esc deny"]
    } else if app.shell_mode {
        vec!["Enter run · Esc exit · Ctrl+U clear"]
    } else if busy {
        vec![
            "Enter steer · Alt+Enter queue · Ctrl+X quit",
            "Enter steer · Alt+Enter queue",
        ]
    } else {
        vec![
            "Enter send · / commands · @ files · ! shell · Shift+Tab mode · Ctrl+X quit",
            "Enter send · / commands · Shift+Tab mode · Ctrl+X quit",
            "Enter send · / commands",
        ]
    }
}

pub fn draw_composer(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let (title, color, placeholder) = composer_meta(app, theme);
    let block = theme.panel(title, color);
    let inner = block.inner(area);
    let pad = if inner.width >= 3 { 1u16 } else { 0 };
    let content_w = inner.width.saturating_sub(pad * 2).max(1) as usize;
    let shell_prefix = app.shell_mode;
    let usable_width = if shell_prefix {
        content_w.saturating_sub(2).max(1)
    } else {
        content_w
    };
    let start = if app.cursor >= usable_width {
        app.cursor - usable_width + 1
    } else {
        0
    };
    let end = (start + usable_width).min(app.input.len());
    let raw: String = app.input[start..end].iter().collect();
    let is_api_key = matches!(
        app.connect.as_ref().map(|w| w.step),
        Some(ConnectStep::ApiKey)
    );
    let visible: String = if is_api_key {
        raw.chars().map(|_| '•').collect()
    } else {
        raw
    };
    let mut spans: Vec<Span<'static>> = Vec::new();
    if pad > 0 {
        spans.push(Span::raw(" "));
    }
    if shell_prefix {
        spans.push(Span::styled(
            "! ",
            Style::new()
                .fg(theme.success)
                .add_modifier(Modifier::BOLD),
        ));
    }
    if app.input.is_empty() {
        spans.push(Span::styled(
            placeholder.to_string(),
            Style::new().fg(theme.dim),
        ));
    } else {
        spans.push(Span::styled(visible, Style::new().fg(theme.text)));
    }
    if inner.height > 0 {
        frame.render_widget(Paragraph::new(Line::from(spans)).block(block), area);
    } else {
        frame.render_widget(block, area);
    }
    let picker_step = app
        .model_wizard
        .as_ref()
        .map(|w| matches!(w.step, ModelStep::Role | ModelStep::PickModel))
        .unwrap_or(false);
    if app.permissions.is_empty()
        && app.side.is_none()
        && app.question.is_none()
        && app.session_picker.is_none()
        && !picker_step
        && inner.width > 0
        && inner.height > 0
    {
        let offset = app.cursor.saturating_sub(start) + if shell_prefix { 2 } else { 0 };
        let x = inner.x + pad + offset as u16;
        let max_x = inner.x + inner.width.saturating_sub(pad + 1);
        frame.set_cursor_position((x.min(max_x), inner.y));
    }
}

fn composer_meta(app: &App, theme: &Theme) -> (String, Color, &'static str) {
    if let Some(w) = &app.connect {
        let (step, ph) = match w.step {
            ConnectStep::BaseUrl => ("1/3 Base URL", "https://api.openai.com/v1"),
            ConnectStep::ApiKey => ("2/3 API key (optional)", "sk-… leave empty if not required"),
            ConnectStep::Priority => ("3/3 Priority 1–1000", "100"),
        };
        return (format!("/connect · {step}"), theme.warn, ph);
    }
    if let Some(w) = &app.model_wizard {
        let (step, ph) = match w.step {
            ModelStep::Role => ("1/4 Role", "↑/↓ to choose"),
            ModelStep::PickModel => ("2/4 Model", "↑/↓ to choose"),
            ModelStep::CustomModel => ("Model name", "e.g. gpt-4.1-mini"),
            ModelStep::ContextSize => ("Context size", "e.g. 128000 or 128k (optional)"),
            ModelStep::Features => ("Features", "tools,vision (optional)"),
        };
        return (format!("/model · {step}"), theme.warn, ph);
    }
    if app.shell_mode {
        return (
            "Shell".into(),
            theme.success,
            "Enter a shell command…",
        );
    }
    if app.busy {
        return (
            format!("{} Message · running", spinner(app.tick)),
            theme.warn,
            "Steer the current turn · Alt+Enter queues a follow-up…",
        );
    }
    (
        "Message".into(),
        theme.accent,
        "Ask Rambo to build, fix, or explain…",
    )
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
