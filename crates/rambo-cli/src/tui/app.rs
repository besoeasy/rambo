//! TUI state, key handling, transcript bookkeeping and slash suggestions.

use crate::tui::commands::{self, CommandItem};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::VecDeque;
use tokio::sync::oneshot;

pub struct PermissionPrompt {
    pub tool: String,
    pub detail: String,
    pub respond: oneshot::Sender<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    User,
    Assistant,
    Tool,
    System,
    Error,
}

pub struct Entry {
    pub kind: EntryKind,
    pub text: String,
    pub tool_id: Option<String>,
    pub status: Option<String>,
}

pub enum AppAction {
    None,
    Submit(String),
    Quit,
}

pub struct App {
    pub project: String,
    pub model: String,
    pub session: String,
    pub commands: Vec<CommandItem>,
    pub entries: Vec<Entry>,
    pub input: Vec<char>,
    pub cursor: usize,
    pub suggestions: Vec<CommandItem>,
    pub selected: usize,
    pub show_suggestions: bool,
    pub busy: bool,
    pub status: String,
    pub scroll_back: usize,
    pub auto_scroll: bool,
    pub permissions: VecDeque<PermissionPrompt>,
    pub should_quit: bool,
}

impl App {
    pub fn new(project: String, model: String, session: String, commands: Vec<CommandItem>) -> Self {
        let mut app = Self {
            project,
            model,
            session,
            commands,
            entries: Vec::new(),
            input: Vec::new(),
            cursor: 0,
            suggestions: Vec::new(),
            selected: 0,
            show_suggestions: false,
            busy: false,
            status: "Ready".into(),
            scroll_back: 0,
            auto_scroll: true,
            permissions: VecDeque::new(),
            should_quit: false,
        };
        app.push_system("Type a prompt, or / for commands. Tab completes, Ctrl+C exits.".into());
        app
    }

    pub fn input_string(&self) -> String {
        self.input.iter().collect()
    }

    fn refresh_suggestions(&mut self) {
        let input = self.input_string();
        self.suggestions = commands::completions(&self.commands, &input);
        self.show_suggestions = !self.suggestions.is_empty();
        self.selected = 0;
    }

    fn accept_suggestion(&mut self, trailing_space: bool) {
        if let Some(cmd) = self.suggestions.get(self.selected).cloned() {
            let mut text = format!("/{}", cmd.name);
            if trailing_space {
                text.push(' ');
            }
            self.input = text.chars().collect();
            self.cursor = self.input.len();
            self.suggestions.clear();
            self.show_suggestions = false;
            self.selected = 0;
        }
    }

    fn submit_text(&mut self, text: String) -> AppAction {
        let text = text.trim().to_string();
        if text.is_empty() {
            return AppAction::None;
        }
        self.input.clear();
        self.cursor = 0;
        self.suggestions.clear();
        self.show_suggestions = false;
        self.selected = 0;
        self.auto_scroll = true;
        self.scroll_back = 0;
        AppAction::Submit(text)
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> AppAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return AppAction::Quit;
        }
        if !self.permissions.is_empty() {
            return self.handle_permission_key(key);
        }
        match key.code {
            KeyCode::Enter if self.show_suggestions && !self.suggestions.is_empty() => {
                self.accept_suggestion(false);
                let text = self.input_string();
                self.submit_text(text)
            }
            KeyCode::Enter => {
                if self.busy {
                    self.push_system("Still running — wait for the current turn to finish.".into());
                    return AppAction::None;
                }
                let text = self.input_string();
                self.submit_text(text)
            }
            KeyCode::Tab => {
                if self.show_suggestions {
                    self.accept_suggestion(true);
                }
                AppAction::None
            }
            KeyCode::Up => {
                if self.show_suggestions && !self.suggestions.is_empty() {
                    if self.selected == 0 {
                        self.selected = self.suggestions.len() - 1;
                    } else {
                        self.selected -= 1;
                    }
                } else {
                    self.scroll_back = self.scroll_back.saturating_add(3);
                    self.auto_scroll = false;
                }
                AppAction::None
            }
            KeyCode::Down => {
                if self.show_suggestions && !self.suggestions.is_empty() {
                    self.selected = (self.selected + 1) % self.suggestions.len();
                } else if self.scroll_back > 0 {
                    self.scroll_back = self.scroll_back.saturating_sub(3);
                    if self.scroll_back == 0 {
                        self.auto_scroll = true;
                    }
                }
                AppAction::None
            }
            KeyCode::PageUp => {
                self.scroll_back = self.scroll_back.saturating_add(12);
                self.auto_scroll = false;
                AppAction::None
            }
            KeyCode::PageDown => {
                self.scroll_back = self.scroll_back.saturating_sub(12);
                if self.scroll_back == 0 {
                    self.auto_scroll = true;
                }
                AppAction::None
            }
            KeyCode::Esc => {
                if self.show_suggestions {
                    self.show_suggestions = false;
                } else {
                    self.auto_scroll = true;
                    self.scroll_back = 0;
                }
                AppAction::None
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.clear();
                self.cursor = 0;
                self.refresh_suggestions();
                AppAction::None
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.input.insert(self.cursor, c);
                self.cursor += 1;
                self.refresh_suggestions();
                AppAction::None
            }
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.input.remove(self.cursor);
                    self.refresh_suggestions();
                }
                AppAction::None
            }
            KeyCode::Delete => {
                if self.cursor < self.input.len() {
                    self.input.remove(self.cursor);
                    self.refresh_suggestions();
                }
                AppAction::None
            }
            KeyCode::Left => {
                self.cursor = self.cursor.saturating_sub(1);
                AppAction::None
            }
            KeyCode::Right => {
                if self.cursor < self.input.len() {
                    self.cursor += 1;
                }
                AppAction::None
            }
            KeyCode::Home => {
                self.cursor = 0;
                AppAction::None
            }
            KeyCode::End => {
                self.cursor = self.input.len();
                AppAction::None
            }
            _ => AppAction::None,
        }
    }

    fn handle_permission_key(&mut self, key: KeyEvent) -> AppAction {
        let approve = match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => Some(true),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => Some(false),
            _ => None,
        };
        if let Some(yes) = approve {
            if let Some(p) = self.permissions.pop_front() {
                let _ = p.respond.send(yes);
            }
        }
        AppAction::None
    }

    pub fn handle_paste(&mut self, text: &str) {
        let cleaned = text.replace(['\r', '\n'], " ");
        for c in cleaned.chars() {
            self.input.insert(self.cursor, c);
            self.cursor += 1;
        }
        self.refresh_suggestions();
    }

    pub fn push_user(&mut self, text: impl Into<String>) {
        self.entries.push(Entry {
            kind: EntryKind::User,
            text: text.into(),
            tool_id: None,
            status: None,
        });
    }

    pub fn push_assistant(&mut self, text: impl Into<String>) {
        self.entries.push(Entry {
            kind: EntryKind::Assistant,
            text: text.into(),
            tool_id: None,
            status: None,
        });
    }

    pub fn assistant_delta(&mut self, delta: &str) {
        let append = matches!(self.entries.last(), Some(e) if e.kind == EntryKind::Assistant);
        if append {
            if let Some(e) = self.entries.last_mut() {
                e.text.push_str(delta);
            }
        } else {
            self.push_assistant(delta);
        }
    }

    pub fn push_tool_start(&mut self, id: String, name: String) {
        self.entries.push(Entry {
            kind: EntryKind::Tool,
            text: name,
            tool_id: Some(id),
            status: Some("running".into()),
        });
    }

    pub fn push_tool_end(&mut self, id: &str, name: &str, is_error: bool) {
        let status = if is_error { "error" } else { "ok" };
        if let Some(e) = self
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.kind == EntryKind::Tool && e.tool_id.as_deref() == Some(id))
        {
            e.status = Some(status.into());
            return;
        }
        self.entries.push(Entry {
            kind: EntryKind::Tool,
            text: name.into(),
            tool_id: Some(id.into()),
            status: Some(status.into()),
        });
    }

    pub fn push_system(&mut self, text: String) {
        self.entries.push(Entry {
            kind: EntryKind::System,
            text,
            tool_id: None,
            status: None,
        });
    }

    pub fn push_error(&mut self, text: String) {
        self.entries.push(Entry {
            kind: EntryKind::Error,
            text,
            tool_id: None,
            status: None,
        });
    }

    pub fn clear_transcript(&mut self) {
        self.entries.clear();
        self.scroll_back = 0;
        self.auto_scroll = true;
    }

    pub fn enqueue_permission(&mut self, p: PermissionPrompt) {
        self.permissions.push_back(p);
    }
}
