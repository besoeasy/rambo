//! Rendering: header, transcript, command popups, composer, footer and modal
//! overlays.

mod chrome;
mod markdown;
mod overlays;
mod panels;
pub mod theme;
mod transcript;

use crate::tui::app::App;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let theme = app.theme;
    let max_popup = (area.height / 3).clamp(4, 10);
    let suggest_h = if app.show_suggestions && !app.suggestions.is_empty() {
        ((app.suggestions.len().min(8) as u16) + 2).min(max_popup)
    } else {
        0
    };
    let file_h = if app.show_file_suggestions && !app.file_suggestions.is_empty() {
        ((app.file_suggestions.len().min(8) as u16) + 2).min(max_popup)
    } else {
        0
    };
    let wizard_h = app
        .model_wizard
        .as_ref()
        .map(|w| w.popup_height().min(max_popup))
        .unwrap_or(0);
    let setting_h = if app.setting_wizard.is_some() {
        app.setting_popup_height().min(max_popup)
    } else {
        0
    };
    let popup_h = suggest_h.max(file_h).max(wizard_h).max(setting_h);
    let has_next = !app.next_actions.is_empty()
        && app.connect.is_none()
        && app.model_wizard.is_none()
        && app.setting_wizard.is_none()
        && app.question.is_none();
    let next_h = if has_next {
        if area.height >= 10 {
            4.min(area.height)
        } else {
            0
        }
    } else {
        0
    };
    let jobs_h = if app.jobs_open {
        ((app.jobs.len().min(6) as u16 + 2).max(4)).min(max_popup)
    } else {
        0
    };
    let search_h = if app.search.is_some() { 3 } else { 0 };
    let reserved = 2 + popup_h + next_h + jobs_h + search_h;
    let max_composer = area.height.saturating_sub(reserved).max(1);
    let composer_h = chrome::composer_height(app, area.width, area.height).min(max_composer);
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(popup_h),
        Constraint::Length(next_h),
        Constraint::Length(jobs_h),
        Constraint::Length(search_h),
        Constraint::Length(composer_h),
        Constraint::Length(1),
    ])
    .split(area);

    chrome::draw_header(frame, chunks[0], app, &theme);
    transcript::draw(frame, chunks[1], app, &theme);
    if popup_h > 0 {
        if wizard_h > 0 {
            panels::draw_model_picker(frame, chunks[2], app, &theme);
        } else if setting_h > 0 {
            panels::draw_setting_picker(frame, chunks[2], app, &theme);
        } else if file_h > 0 {
            panels::draw_file_suggestions(frame, chunks[2], app, &theme);
        } else {
            panels::draw_suggestions(frame, chunks[2], app, &theme);
        }
    }
    if next_h > 0 {
        panels::draw_next_actions(frame, chunks[3], app, &theme);
    }
    if jobs_h > 0 {
        panels::draw_jobs(frame, chunks[4], app, &theme);
    }
    if search_h > 0 {
        panels::draw_search(frame, chunks[5], app, &theme);
    }
    chrome::draw_composer(frame, chunks[6], app, &theme);
    chrome::draw_footer(frame, chunks[7], app, &theme);
    if let Some(picker) = &app.session_picker {
        overlays::draw_session_picker(frame, area, app, picker, &theme);
    }
    if let Some(side) = &app.side {
        overlays::draw_side(frame, area, side, &theme);
    }
    if let Some(p) = app.permissions.front() {
        let queued = app.permissions.len().saturating_sub(1);
        overlays::draw_permission(frame, area, &p.tool, &p.detail, queued, &theme);
    }
    if let Some(q) = &app.question {
        overlays::draw_question(frame, area, q, &theme);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::App;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn sample_app() -> App {
        let mut app = App::new(
            "/home/tester/projects/rambo".into(),
            "/home/tester/projects/rambo".into(),
            "gpt-4.1-mini".into(),
            "session-a1b2".into(),
            Vec::new(),
        );
        app.tick = 3;
        app.input = "Fix the failing test".chars().collect();
        app.cursor = app.input.len();
        app.set_usage(12_400, 1_230);
        app.push_user("Fix the failing test");
        app.push_tool_start("t1".into(), "read src/lib.rs".into());
        app.push_tool_end("t1", "read src/lib.rs", false);
        app.push_assistant(
            "## Summary\n\n- Updated **parser** with `cargo test`\n- Verified `src/lib.rs`\n\n```rust\nfn main() {}\n```",
        );
        app.push_error("Sample error".into());
        app.push_system("Sample note".into());
        app
    }

    fn screen(terminal: &Terminal<TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "));
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn renders_full_layout_and_content() {
        let mut app = sample_app();
        let backend = TestBackend::new(110, 32);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text = screen(&terminal);
        assert!(text.contains("Rambo"));
        assert!(text.contains("BUILD"));
        assert!(text.contains("Fix the failing test"));
        assert!(text.contains("Summary"));
        assert!(text.contains("parser"));
        assert!(text.contains("fn main()"));
        assert!(text.contains("Sample error"));
        assert!(text.contains("Ask Rambo") || text.contains("Message"));
    }

    #[test]
    fn renders_overlays_and_popups() {
        let mut app = sample_app();
        app.show_suggestions = true;
        app.suggestions = vec![crate::tui::commands::CommandItem {
            name: "help".into(),
            description: "Show available commands".into(),
            template: None,
        }];
        app.next_actions = vec!["Run tests".into(), "Review diff".into()];
        app.next_open = true;
        app.next_selected = Some(0);
        app.jobs_open = true;
        let backend = TestBackend::new(100, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text = screen(&terminal);
        assert!(text.contains("Commands"));
        assert!(text.contains("Next actions"));
        assert!(text.contains("Run tests"));
        assert!(text.contains("Jobs"));
    }

    #[test]
    fn renders_next_actions_and_attachment_chip() {
        let mut app = sample_app();
        app.next_actions = vec!["Run tests".into(), "Review diff".into()];
        app.next_selected = None;
        app.input = "@src/lib.rs fix it".chars().collect();
        app.cursor = app.input.len();
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text = screen(&terminal);
        assert!(text.contains("Next actions"));
        assert!(text.contains("1/2 run"));
        assert!(text.contains("Run tests"));
        assert!(text.contains("Review diff"));
        assert!(text.contains("1 file"));
        assert!(text.contains("BUILD"));
    }

    #[test]
    fn renders_search_bar_and_theme_selector() {
        let mut app = sample_app();
        app.start_search();
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| draw(f, &mut app)).unwrap();
        let text = screen(&terminal);
        assert!(text.contains("Find"));
    }

    #[test]
    fn renders_tiny_and_narrow_terminals_without_panicking() {
        for (w, h) in [(1, 1), (8, 5), (20, 8), (40, 12)] {
            let mut app = sample_app();
            for c in "hello\nworld".chars() {
                app.input.insert(app.cursor, c);
                app.cursor += 1;
            }
            app.side = Some(crate::tui::app::SideQuestion {
                id: 1,
                question: "why?".into(),
                answer: "because".into(),
                loading: false,
                error: None,
                scroll: 0,
            });
            app.question = Some(crate::tui::app::QuestionState {
                prompt: crate::tui::app::QuestionPrompt {
                    request: rambo_agent::QuestionRequest {
                        header: "Pick".into(),
                        question: "Which option?".into(),
                        options: vec![rambo_agent::QuestionOption {
                            label: "A".into(),
                            description: "first".into(),
                        }],
                        multiple: false,
                        allow_custom: true,
                    },
                    respond: tokio::sync::oneshot::channel().0,
                },
                selected: 0,
                checked: vec![false],
                custom_mode: false,
                custom_input: Vec::new(),
                custom_cursor: 0,
            });
            let backend = TestBackend::new(w, h);
            let mut terminal = Terminal::new(backend).unwrap();
            terminal.draw(|f| draw(f, &mut app)).unwrap();
        }
    }
}
