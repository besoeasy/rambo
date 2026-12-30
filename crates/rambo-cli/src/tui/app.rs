//! TUI state, key handling, transcript bookkeeping and slash suggestions.

use crate::tui::commands::{self, CommandItem};
use crate::tui::model_wizard::{ModelSaveInfo, ModelWizard};
use rambo_agent::{QuestionAnswer, QuestionRequest};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::VecDeque;
use tokio::sync::oneshot;

pub struct PermissionPrompt {
    pub tool: String,
    pub detail: String,
    pub respond: oneshot::Sender<bool>,
}

pub struct QuestionPrompt {
    pub request: QuestionRequest,
    pub respond: oneshot::Sender<Option<QuestionAnswer>>,
}

pub struct QuestionState {
    pub prompt: QuestionPrompt,
    pub selected: usize,
    pub checked: Vec<bool>,
    pub custom_mode: bool,
    pub custom_input: Vec<char>,
    pub custom_cursor: usize,
}

#[derive(Clone, Debug)]
pub struct ConnectInfo {
    pub base_url: String,
    pub api_key: Option<String>,
    pub priority: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectStep {
    BaseUrl,
    ApiKey,
    Priority,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentMode {
    Build,
    Plan,
}

impl AgentMode {
    pub fn label(self) -> &'static str {
        match self {
            AgentMode::Build => "BUILD",
            AgentMode::Plan => "PLAN",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            AgentMode::Build => "Implement changes and verify them.",
            AgentMode::Plan => "Read-only planning mode; no file edits.",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConnectWizard {
    pub step: ConnectStep,
    pub base_url: String,
    pub api_key: String,
    pub priority: String,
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
    SubmitQueued(String),
    Connect(ConnectInfo),
    ModelSaved(ModelSaveInfo),
    ToggleMode,
    RefreshJobs,
    KillJob,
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
    pub question: Option<QuestionState>,
    pub question_queue: VecDeque<QuestionPrompt>,
    pub connect: Option<ConnectWizard>,
    pub model_wizard: Option<ModelWizard>,
    pub mode: AgentMode,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub next_actions: Vec<String>,
    pub next_open: bool,
    pub next_selected: Option<usize>,
    pub jobs_open: bool,
    pub jobs_selected: usize,
    pub jobs: Vec<rambo_tools::terminal::TerminalSessionInfo>,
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
            question: None,
            question_queue: VecDeque::new(),
            connect: None,
            model_wizard: None,
            mode: AgentMode::Build,
            input_tokens: 0,
            output_tokens: 0,
            next_actions: Vec::new(),
            next_open: false,
            next_selected: None,
            jobs_open: false,
            jobs_selected: 0,
            jobs: Vec::new(),
            should_quit: false,
        };
        app.push_system("Type a prompt, or / for commands. Tab completes, Ctrl+X exits.".into());
        app
    }

    pub fn clear_next_actions(&mut self) {
        self.next_actions.clear();
        self.next_open = false;
        self.next_selected = None;
    }

    pub fn toggle_jobs(&mut self) {
        self.jobs_open = !self.jobs_open;
        if self.jobs_open {
            self.status = "Jobs: ↑/↓ select · k kill · r refresh · Esc close".into();
        } else {
            self.status = "Ready".into();
        }
    }

    pub fn running_jobs(&self) -> usize {
        self.jobs.iter().filter(|j| j.running).count()
    }

    pub fn focus_next_actions(&mut self) -> bool {
        if self.next_actions.is_empty() {
            self.next_open = false;
            self.next_selected = None;
            return false;
        }
        self.next_open = true;
        self.next_selected = Some(0);
        self.status = "Next actions: ↑/↓ select · Enter run · Esc close".into();
        true
    }

    pub fn set_usage(&mut self, input_tokens: u64, output_tokens: u64) {
        self.input_tokens = input_tokens;
        self.output_tokens = output_tokens;
    }

    pub fn add_usage(&mut self, input_tokens: u64, output_tokens: u64) {
        self.input_tokens = self.input_tokens.saturating_add(input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(output_tokens);
    }

    pub fn start_connect(&mut self, base_url: String, api_key: String, priority: String) {
        self.connect = Some(ConnectWizard {
            step: ConnectStep::BaseUrl,
            base_url: base_url.clone(),
            api_key,
            priority,
        });
        self.set_input_text(base_url);
        self.suggestions.clear();
        self.show_suggestions = false;
        self.selected = 0;
        self.status = "Connect: Base URL".into();
        self.push_system(
            "Connect provider — enter API URL, API key (optional), and priority (1-1000). Esc cancels."
                .into(),
        );
    }

    pub(crate) fn set_input_text(&mut self, text: String) {
        self.input = text.chars().collect();
        self.cursor = self.input.len();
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

    fn submit_text(&mut self, text: String, queued: bool) -> AppAction {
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
        if queued {
            AppAction::SubmitQueued(text)
        } else {
            AppAction::Submit(text)
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> AppAction {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('x') {
            self.should_quit = true;
            return AppAction::Quit;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('j') {
            self.toggle_jobs();
            return AppAction::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('n') {
            if self.connect.is_some()
                || self.model_wizard.is_some()
                || self.question.is_some()
                || self.permissions.front().is_some()
            {
                return AppAction::None;
            }
            if self.busy {
                self.push_system("Wait for the current turn before using next actions.".into());
            } else if !self.focus_next_actions() {
                self.push_system("No next actions available.".into());
            }
            return AppAction::None;
        }
        if self.connect.is_some() {
            return self.handle_connect_key(key);
        }
        if self.model_wizard.is_some() {
            return self.handle_model_key(key);
        }
        if self.question.is_some() {
            return self.handle_question_key(key);
        }
        if self.jobs_open {
            return self.handle_jobs_key(key);
        }
        if self.next_selected.is_some() {
            return self.handle_next_key(key);
        }
        if !self.permissions.is_empty() {
            return self.handle_permission_key(key);
        }
        match key.code {
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::ALT) => {
                if self.show_suggestions && !self.suggestions.is_empty() {
                    self.accept_suggestion(false);
                }
                let text = self.input_string();
                self.submit_text(text, true)
            }
            KeyCode::Enter if self.show_suggestions && !self.suggestions.is_empty() => {
                self.accept_suggestion(false);
                let text = self.input_string();
                self.submit_text(text, false)
            }
            KeyCode::Enter => {
                let text = self.input_string();
                self.submit_text(text, false)
            }
            KeyCode::Tab => {
                if self.show_suggestions {
                    self.accept_suggestion(true);
                } else if self.input.is_empty() {
                    return AppAction::ToggleMode;
                }
                AppAction::None
            }
            KeyCode::BackTab => AppAction::ToggleMode,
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

    pub fn enqueue_question(&mut self, prompt: QuestionPrompt) {
        if self.question.is_none() {
            self.start_question(prompt);
        } else {
            self.question_queue.push_back(prompt);
        }
    }

    fn start_question(&mut self, prompt: QuestionPrompt) {
        let n = prompt.request.options.len();
        self.question = Some(QuestionState {
            prompt,
            selected: 0,
            checked: vec![false; n],
            custom_mode: false,
            custom_input: Vec::new(),
            custom_cursor: 0,
        });
        self.status = "Question waiting for answer".into();
    }

    fn complete_question(&mut self, answer: Option<QuestionAnswer>) {
        if let Some(state) = self.question.take() {
            let _ = state.prompt.respond.send(answer);
        }
        if let Some(next) = self.question_queue.pop_front() {
            self.start_question(next);
        } else {
            self.status = "Thinking…".into();
        }
    }

    fn handle_question_key(&mut self, key: KeyEvent) -> AppAction {
        let Some(state) = self.question.as_mut() else {
            return AppAction::None;
        };
        if state.custom_mode {
            match key.code {
                KeyCode::Esc => {
                    state.custom_mode = false;
                    state.custom_input.clear();
                    state.custom_cursor = 0;
                    AppAction::None
                }
                KeyCode::Enter => {
                    let text: String = state.custom_input.iter().collect();
                    let text = text.trim().to_string();
                    if text.is_empty() {
                        return AppAction::None;
                    }
                    let request = &state.prompt.request;
                    let mut selected = Vec::new();
                    if request.multiple {
                        for (i, opt) in request.options.iter().enumerate() {
                            if state.checked.get(i).copied().unwrap_or(false) {
                                selected.push(opt.label.clone());
                            }
                        }
                    }
                    self.complete_question(Some(QuestionAnswer {
                        selected,
                        custom: Some(text),
                    }));
                    AppAction::None
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    state.custom_input.clear();
                    state.custom_cursor = 0;
                    AppAction::None
                }
                KeyCode::Char(c)
                    if !key.modifiers.contains(KeyModifiers::CONTROL)
                        && !key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    state.custom_input.insert(state.custom_cursor, c);
                    state.custom_cursor += 1;
                    AppAction::None
                }
                KeyCode::Backspace => {
                    if state.custom_cursor > 0 {
                        state.custom_cursor -= 1;
                        state.custom_input.remove(state.custom_cursor);
                    }
                    AppAction::None
                }
                KeyCode::Delete => {
                    if state.custom_cursor < state.custom_input.len() {
                        state.custom_input.remove(state.custom_cursor);
                    }
                    AppAction::None
                }
                KeyCode::Left => {
                    state.custom_cursor = state.custom_cursor.saturating_sub(1);
                    AppAction::None
                }
                KeyCode::Right => {
                    if state.custom_cursor < state.custom_input.len() {
                        state.custom_cursor += 1;
                    }
                    AppAction::None
                }
                KeyCode::Home => {
                    state.custom_cursor = 0;
                    AppAction::None
                }
                KeyCode::End => {
                    state.custom_cursor = state.custom_input.len();
                    AppAction::None
                }
                _ => AppAction::None,
            }
        } else {
            let option_count = state.prompt.request.options.len()
                + if state.prompt.request.allow_custom { 1 } else { 0 };
            match key.code {
                KeyCode::Esc => {
                    self.complete_question(None);
                    AppAction::None
                }
                KeyCode::Up => {
                    if option_count > 0 {
                        state.selected = if state.selected == 0 {
                            option_count - 1
                        } else {
                            state.selected - 1
                        };
                    }
                    AppAction::None
                }
                KeyCode::Down => {
                    if option_count > 0 {
                        state.selected = (state.selected + 1) % option_count;
                    }
                    AppAction::None
                }
                KeyCode::Char(' ') => {
                    if state.prompt.request.multiple {
                        let idx = state.selected;
                        if idx < state.prompt.request.options.len() {
                            if let Some(v) = state.checked.get_mut(idx) {
                                *v = !*v;
                            }
                        }
                    }
                    AppAction::None
                }
                KeyCode::Enter => {
                    let idx = state.selected;
                    let option_count_real = state.prompt.request.options.len();
                    if idx < option_count_real {
                        let label = state.prompt.request.options[idx].label.clone();
                        let answer = if state.prompt.request.multiple {
                            let mut selected = Vec::new();
                            for (i, opt) in state.prompt.request.options.iter().enumerate() {
                                if state.checked.get(i).copied().unwrap_or(false) {
                                    selected.push(opt.label.clone());
                                }
                            }
                            if selected.is_empty() {
                                selected.push(label);
                            }
                            QuestionAnswer {
                                selected,
                                custom: None,
                            }
                        } else {
                            QuestionAnswer {
                                selected: vec![label],
                                custom: None,
                            }
                        };
                        self.complete_question(Some(answer));
                    } else if state.prompt.request.allow_custom {
                        state.custom_mode = true;
                        state.custom_input.clear();
                        state.custom_cursor = 0;
                    }
                    AppAction::None
                }
                _ => AppAction::None,
            }
        }
    }

    fn handle_jobs_key(&mut self, key: KeyEvent) -> AppAction {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.jobs_open = false;
                self.status = "Ready".into();
                AppAction::None
            }
            KeyCode::Up => {
                if !self.jobs.is_empty() {
                    self.jobs_selected = if self.jobs_selected == 0 { self.jobs.len() - 1 } else { self.jobs_selected - 1 };
                }
                AppAction::None
            }
            KeyCode::Down => {
                if !self.jobs.is_empty() {
                    self.jobs_selected = (self.jobs_selected + 1) % self.jobs.len();
                }
                AppAction::None
            }
            KeyCode::Char('r') => AppAction::RefreshJobs,
            KeyCode::Char('k') => AppAction::KillJob,
            _ => AppAction::None,
        }
    }

    fn handle_next_key(&mut self, key: KeyEvent) -> AppAction {
        match key.code {
            KeyCode::Esc => {
                self.next_open = false;
                self.next_selected = None;
                self.status = "Ready".into();
                AppAction::None
            }
            KeyCode::Up => {
                let len = self.next_actions.len();
                if len > 0 {
                    let cur = self.next_selected.unwrap_or(0);
                    self.next_selected = Some(if cur == 0 { len - 1 } else { cur - 1 });
                }
                AppAction::None
            }
            KeyCode::Down => {
                let len = self.next_actions.len();
                if len > 0 {
                    let cur = self.next_selected.unwrap_or(0);
                    self.next_selected = Some((cur + 1) % len);
                }
                AppAction::None
            }
            KeyCode::Enter => {
                let Some(i) = self.next_selected else {
                    return AppAction::None;
                };
                let Some(action) = self.next_actions.get(i).cloned() else {
                    self.next_selected = None;
                    return AppAction::None;
                };
                self.next_open = false;
                self.next_selected = None;
                self.next_actions.clear();
                self.status = "Ready".into();
                AppAction::Submit(action)
            }
            KeyCode::Char(c @ '1'..='2') => {
                let idx = (c as u8 - b'1') as usize;
                if idx < self.next_actions.len() {
                    self.next_selected = Some(idx);
                }
                AppAction::None
            }
            _ => AppAction::None,
        }
    }

    fn handle_connect_key(&mut self, key: KeyEvent) -> AppAction {
        let Some(step) = self.connect.as_ref().map(|w| w.step) else {
            return AppAction::None;
        };
        match key.code {
            KeyCode::Esc => {
                self.connect = None;
                self.set_input_text(String::new());
                self.suggestions.clear();
                self.show_suggestions = false;
                self.selected = 0;
                self.status = "Ready".into();
                self.push_system("Connection cancelled.".into());
                AppAction::None
            }
            KeyCode::Enter => match step {
                ConnectStep::BaseUrl => {
                    let val = self.input_string().trim().to_string();
                    if val.is_empty()
                        || !(val.starts_with("http://") || val.starts_with("https://"))
                    {
                        self.push_error("Base URL must start with http:// or https://".into());
                        return AppAction::None;
                    }
                    let api_key = self
                        .connect
                        .as_mut()
                        .map(|w| {
                            w.base_url = val;
                            w.step = ConnectStep::ApiKey;
                            w.api_key.clone()
                        })
                        .unwrap_or_default();
                    self.set_input_text(api_key);
                    self.status = "Connect: API key".into();
                    AppAction::None
                }
                ConnectStep::ApiKey => {
                    let val = self.input_string().trim().to_string();
                    let priority = self
                        .connect
                        .as_mut()
                        .map(|w| {
                            w.api_key = val;
                            w.step = ConnectStep::Priority;
                            w.priority.clone()
                        })
                        .unwrap_or_default();
                    self.set_input_text(priority);
                    self.status = "Connect: Priority (1-1000)".into();
                    AppAction::None
                }
                ConnectStep::Priority => {
                    let val = self.input_string().trim().to_string();
                    let parsed = match val.parse::<u16>() {
                        Ok(n) if (1..=1000).contains(&n) => n,
                        _ => {
                            self.push_error("Priority must be a number from 1 to 1000.".into());
                            return AppAction::None;
                        }
                    };
                    let Some(wiz) = self.connect.take() else {
                        return AppAction::None;
                    };
                    let info = ConnectInfo {
                        base_url: wiz.base_url,
                        api_key: if wiz.api_key.trim().is_empty() {
                            None
                        } else {
                            Some(wiz.api_key)
                        },
                        priority: parsed,
                    };
                    self.set_input_text(String::new());
                    self.suggestions.clear();
                    self.show_suggestions = false;
                    self.selected = 0;
                    self.status = "Connecting…".into();
                    AppAction::Connect(info)
                }
            },
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.set_input_text(String::new());
                AppAction::None
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.input.insert(self.cursor, c);
                self.cursor += 1;
                AppAction::None
            }
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.input.remove(self.cursor);
                }
                AppAction::None
            }
            KeyCode::Delete => {
                if self.cursor < self.input.len() {
                    self.input.remove(self.cursor);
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
        if let Some(state) = self.question.as_mut() {
            if state.custom_mode {
                for c in cleaned.chars() {
                    state.custom_input.insert(state.custom_cursor, c);
                    state.custom_cursor += 1;
                }
                return;
            }
        }
        for c in cleaned.chars() {
            self.input.insert(self.cursor, c);
            self.cursor += 1;
        }
        if self.connect.is_none() && self.model_wizard.is_none() {
            self.refresh_suggestions();
        }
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
