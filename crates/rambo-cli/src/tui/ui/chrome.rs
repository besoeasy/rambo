//! Header bar, footer status line and adaptive multiline composer.

use crate::tui::app::{AgentMode, App, ConnectStep};
use crate::tui::model_wizard::ModelStep;
use crate::tui::ui::theme::{Theme, clip, shorten_path, spinner, width};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthChar;

pub fn draw_header(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let mode_color = mode_color(app.mode, theme);
    let badge = " Rambo ";
    let mode_chip = format!(" {} ", app.mode.label());
    let right = if !app.auto_scroll {
        format!(" ↑{} ", app.scroll_back)
    } else if area.width >= 96 {
        format!(" v{} ", crate::VERSION)
    } else {
        String::new()
    };
    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(
            badge,
            Style::new()
                .fg(theme.chip_fg)
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            mode_chip.clone(),
            Style::new()
                .fg(theme.chip_fg)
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
        let git_txt = app.git.as_ref().map(|g| format!("⎇ {g}"));
        let session_txt = if app.session.is_empty() {
            String::new()
        } else {
            format!("#{}", app.session)
        };
        let mut reserve = 0usize;
        let model_shown = available >= 18;
        if model_shown {
            reserve += width(&model_txt) + 2;
        }
        let git_shown = available >= 44 && git_txt.is_some();
        if git_shown {
            reserve += width(git_txt.as_deref().unwrap_or("")) + 2;
        }
        let session_shown = available >= 54 && !session_txt.is_empty();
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
                spans.push(Span::styled(format!("  {m}"), Style::new().fg(theme.muted)));
            }
        }
        if git_shown {
            let rem = available.saturating_sub(used + 2);
            if rem >= 4 {
                let g = clip(git_txt.as_deref().unwrap_or(""), rem);
                used += 2 + width(&g);
                spans.push(Span::styled(format!("  {g}"), Style::new().fg(theme.info)));
            }
        }
        if session_shown {
            let rem = available.saturating_sub(used + 2);
            if rem >= 4 {
                let s = clip(&session_txt, rem);
                spans.push(Span::styled(format!("  {s}"), Style::new().fg(theme.dim)));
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

pub fn mode_color(mode: AgentMode, theme: &Theme) -> Color {
    match mode {
        AgentMode::Build => theme.build,
        AgentMode::Plan => theme.plan,
    }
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
    let mut right = format!(
        "↑{} ↓{}",
        fmt_tokens(app.input_tokens),
        fmt_tokens(app.output_tokens)
    );
    if let Some(limit) = app.context_limit.filter(|l| *l > 0) {
        if app.context_tokens > 0 {
            let pct = ((app.context_tokens as f64 / limit as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0);
            right.push_str(&format!(" · ctx {pct:.0}%"));
        }
    }
    right.push(' ');
    let right_w = width(&right);
    let total = area.width as usize;
    let left_budget = total.saturating_sub(right_w + 2).max(1);
    let status = clip(&app.status, left_budget.saturating_sub(2));
    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(
            format!(" {dot} "),
            Style::new().fg(dot_color).add_modifier(Modifier::BOLD),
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
        .find(|h| width(h) <= gap.saturating_sub(5))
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
    if app.connect.is_some()
        || app.model_wizard.is_some()
        || app.question.is_some()
        || !app.permissions.is_empty()
        || app.session_picker.is_some()
        || app.side.is_some()
        || app.jobs_open
        || app.next_selected.is_some()
        || app.shell_mode
        || app.search.is_some()
    {
        return Vec::new();
    }
    if busy {
        vec![
            "Enter steer · Alt+Enter queue · Shift+Enter newline · Ctrl+X quit",
            "Enter steer · Alt+Enter queue",
            "Enter steer",
        ]
    } else if app.focus_entry.is_some() {
        vec!["y copy · c code · Esc deselect", "y copy · Esc deselect"]
    } else {
        vec![
            "Enter send · / commands · @ files · Shift+Enter newline · Ctrl+F find · Ctrl+E details · Ctrl+O expand · Ctrl+X quit",
            "Enter send · / commands · @ files · Shift+Enter newline · Ctrl+X quit",
            "Enter send · / commands",
        ]
    }
}

pub fn composer_height(app: &App, terminal_width: u16, terminal_height: u16) -> u16 {
    if terminal_height <= 1 {
        return 1;
    }
    if app.connect.is_some() || app.model_wizard.is_some() || app.shell_mode {
        return 3
            .min(terminal_height)
            .min(terminal_height.saturating_sub(4).max(1));
    }
    if app.input.is_empty() && !app.composer_expanded {
        return 1;
    }
    let usable = composer_usable_width(terminal_width, false).max(1);
    let wrapped = wrap_input(&app.input, app.input.len(), usable as usize);
    let rows = wrapped.rows.len().max(1) as u16;
    let desired = if app.composer_expanded {
        (rows + 2).max(8)
    } else {
        (rows + 2).max(3)
    };
    let cap = if app.composer_expanded { 14 } else { 8 };
    let max_h = terminal_height.saturating_sub(4).max(1);
    desired.min(cap).min(max_h).max(1)
}

fn composer_usable_width(width: u16, shell: bool) -> u16 {
    let inner = width.saturating_sub(4);
    if shell {
        inner.saturating_sub(2).max(1)
    } else {
        inner.max(1)
    }
}

struct WrappedInput {
    rows: Vec<Vec<char>>,
    cursor_row: usize,
    cursor_col: usize,
}

fn wrap_input(input: &[char], cursor: usize, width: usize) -> WrappedInput {
    let width = width.max(1);
    let mut rows: Vec<Vec<char>> = Vec::new();
    let mut current: Vec<char> = Vec::new();
    let mut cur_w = 0usize;
    let mut cursor_pos: Option<(usize, usize)> = None;
    for (i, ch) in input.iter().enumerate() {
        if i == cursor {
            cursor_pos = Some((rows.len(), cur_w));
        }
        if *ch == '\n' {
            rows.push(std::mem::take(&mut current));
            cur_w = 0;
            continue;
        }
        let cw = UnicodeWidthChar::width(*ch).unwrap_or(0).max(1);
        if cur_w + cw > width && cur_w > 0 {
            rows.push(std::mem::take(&mut current));
            cur_w = 0;
        }
        current.push(*ch);
        cur_w += cw;
    }
    if cursor >= input.len() {
        cursor_pos = Some((rows.len(), cur_w));
    }
    if !current.is_empty() {
        rows.push(current);
    } else if rows.is_empty() || input.last() == Some(&'\n') {
        rows.push(Vec::new());
    }
    let (cursor_row, cursor_col) =
        cursor_pos.unwrap_or_else(|| (rows.len().saturating_sub(1), cur_w));
    WrappedInput {
        rows,
        cursor_row,
        cursor_col,
    }
}

pub fn draw_composer(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if area.height <= 2 {
        draw_compact_composer(frame, area, app, theme);
        return;
    }
    let (title, color, placeholder) = composer_meta(app, theme);
    let block = theme.panel(title, color);
    let inner = block.inner(area);
    let pad = if inner.width >= 3 { 1u16 } else { 0 };
    let shell_prefix = app.shell_mode;
    let usable_w = composer_usable_width(area.width, shell_prefix).max(1);
    let wrapped = wrap_input(&app.input, app.cursor, usable_w as usize);
    let max_rows = inner.height.max(1) as usize;
    let max_scroll = wrapped.rows.len().saturating_sub(max_rows);
    if wrapped.cursor_row < app.composer_scroll {
        app.composer_scroll = wrapped.cursor_row;
    }
    if wrapped.cursor_row >= app.composer_scroll + max_rows {
        app.composer_scroll = wrapped.cursor_row + 1 - max_rows;
    }
    app.composer_scroll = app.composer_scroll.min(max_scroll);

    let mut lines: Vec<Line<'static>> = Vec::new();
    for row_idx in app.composer_scroll..app.composer_scroll + max_rows {
        let Some(row) = wrapped.rows.get(row_idx) else {
            break;
        };
        let mut spans: Vec<Span<'static>> = Vec::new();
        if pad > 0 {
            spans.push(Span::raw(" "));
        }
        if shell_prefix && row_idx == 0 {
            spans.push(Span::styled(
                "! ",
                Style::new().fg(theme.success).add_modifier(Modifier::BOLD),
            ));
        }
        if app.input.is_empty() && row_idx == 0 {
            spans.push(Span::styled(
                placeholder.to_string(),
                Style::new().fg(theme.dim),
            ));
        } else {
            spans.extend(styled_input_spans(row, theme));
        }
        lines.push(Line::from(spans));
    }
    if lines.is_empty() {
        lines.push(Line::raw(""));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);

    let picker_step = app
        .model_wizard
        .as_ref()
        .map(|w| matches!(w.step, ModelStep::Role | ModelStep::PickModel))
        .unwrap_or(false);
    if app.permissions.is_empty()
        && app.side.is_none()
        && app.question.is_none()
        && app.session_picker.is_none()
        && app.search.is_none()
        && !picker_step
        && inner.width > 0
        && inner.height > 0
    {
        let prefix = if shell_prefix && wrapped.cursor_row == 0 {
            2
        } else {
            0
        };
        let x = inner.x + pad + prefix as u16 + wrapped.cursor_col as u16;
        let max_x = inner.x + inner.width.saturating_sub(pad + 1);
        let y = inner.y + (wrapped.cursor_row.saturating_sub(app.composer_scroll)) as u16;
        let max_y = inner.y + inner.height.saturating_sub(1);
        frame.set_cursor_position((x.min(max_x), y.min(max_y)));
    }
}

fn draw_compact_composer(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let color = if app.busy {
        theme.warn
    } else {
        mode_color(app.mode, theme)
    };
    let label = " Message ";
    let label_w = width(label);
    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(label, Style::new().fg(color).add_modifier(Modifier::BOLD)),
        Span::styled("› ", Style::new().fg(color)),
    ];
    let avail = (area.width as usize).saturating_sub(label_w + 2).max(1);
    let chars: Vec<char> = app
        .input
        .iter()
        .map(|c| if *c == '\n' { ' ' } else { *c })
        .collect();
    let cursor_screen = if chars.is_empty() {
        let ph: String = if app.busy {
            "Steer current turn · Alt+Enter queues a follow-up…".into()
        } else {
            "Ask Rambo to build, fix, or explain… (Ctrl+O expands)".into()
        };
        spans.push(Span::styled(ph, Style::new().fg(theme.dim)));
        0usize
    } else {
        let cursor = app.cursor.min(chars.len());
        let start = if cursor >= avail {
            cursor - avail + 1
        } else {
            0
        };
        let end = (start + avail).min(chars.len());
        spans.extend(styled_input_spans(&chars[start..end], theme));
        cursor.saturating_sub(start)
    };
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    if app.permissions.is_empty()
        && app.question.is_none()
        && app.session_picker.is_none()
        && app.search.is_none()
    {
        let x = area.x
            + (label_w + 2 + cursor_screen).min(area.width.saturating_sub(1) as usize) as u16;
        frame.set_cursor_position((x, area.y));
    }
}

fn styled_input_spans(chars: &[char], theme: &Theme) -> Vec<Span<'static>> {
    let base = Style::new().fg(theme.text);
    let chip = Style::new()
        .fg(theme.chip_fg)
        .bg(theme.accent_dim)
        .add_modifier(Modifier::BOLD);
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut token = String::new();
    let mut token_is_chip = false;
    let flush = |token: &mut String, is_chip: bool, spans: &mut Vec<Span<'static>>| {
        if token.is_empty() {
            return;
        }
        let text = std::mem::take(token);
        spans.push(Span::styled(text, if is_chip { chip } else { base }));
    };
    for ch in chars {
        if ch.is_whitespace() {
            flush(&mut token, token_is_chip, &mut spans);
            spans.push(Span::styled(ch.to_string(), base));
            continue;
        }
        if token.is_empty() {
            token_is_chip = *ch == '@';
        }
        token.push(*ch);
    }
    flush(&mut token, token_is_chip, &mut spans);
    spans
}

fn attachment_count(app: &App) -> usize {
    app.input_string()
        .split_whitespace()
        .filter(|t| t.starts_with('@') && t.len() > 1 && !t.starts_with("@@"))
        .count()
}

fn composer_meta(app: &App, theme: &Theme) -> (String, Color, &'static str) {
    if let Some(w) = &app.connect {
        let (step, ph) = match w.step {
            ConnectStep::BaseUrl => ("1/3 Base URL · Esc cancel", "https://api.openai.com/v1"),
            ConnectStep::ApiKey => ("2/3 API key (optional) · Esc back", "sk-… (Enter to skip)"),
            ConnectStep::Priority => ("3/3 Priority 1–1000 · Esc back", "50"),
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
    if let Some(w) = &app.setting_wizard {
        let (step, ph) = match w.step {
            crate::tui::app::SettingStep::Section => ("Section", "↑/↓ to choose, Enter to open"),
            crate::tui::app::SettingStep::SearchProvider => ("Search provider", "↑/↓ to choose"),
            crate::tui::app::SettingStep::SearxngUrl => ("SearxNG URL (optional)", "http://127.0.0.1:8888"),
            crate::tui::app::SettingStep::BraveKey => ("Brave API key (optional)", "BSA... (Enter to skip)"),
            crate::tui::app::SettingStep::SerperKey => ("Serper API key (optional)", "key... (Enter to save)"),
        };
        return (format!("/setting · {step}"), theme.warn, ph);
    }
    if app.shell_mode {
        return (
            "Shell · Enter run · Esc exit".into(),
            theme.success,
            "Enter a shell command…",
        );
    }
    if app.busy {
        let mut title = format!(
            "{} Message · running · {}",
            spinner(app.tick),
            app.mode.label()
        );
        if app.steering_count > 0 {
            title.push_str(" · steering");
        }
        if app.queued_followups > 0 {
            title.push_str(&format!(" · {} queued", app.queued_followups));
        }
        return (
            title,
            theme.warn,
            "Steer the current turn · Alt+Enter queues a follow-up…",
        );
    }
    let color = mode_color(app.mode, theme);
    let mut title = format!("Message · {}", app.mode.label());
    let files = attachment_count(app);
    if files > 0 {
        title.push_str(&format!(
            " · {files} file{}",
            if files == 1 { "" } else { "s" }
        ));
    }
    let images = app.pending_images.len();
    if images > 0 {
        title.push_str(&format!(
            " · {images} image{}",
            if images == 1 { "" } else { "s" }
        ));
    }
    if app.composer_expanded {
        title.push_str(" · expanded");
    }
    (title, color, "Ask Rambo… Ctrl+V pastes an image")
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
