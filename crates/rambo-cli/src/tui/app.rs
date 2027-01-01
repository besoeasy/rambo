//! TUI state, key handling, transcript bookkeeping and slash suggestions.

use crate::tui::attachments;
use crate::tui::btw::SideEvent;
use crate::tui::commands::{self, CommandItem};
use crate::tui::model_wizard::{ModelSaveInfo, ModelWizard};
use crate::tui::sessions::{self, SessionChoice};
use crate::tui::ui::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rambo_agent::{QuestionAnswer, QuestionRequest};
use rambo_ai::ImageAttachment;
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Instant, SystemTime};
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Deny,
    Always,
}

pub struct PermissionPrompt {
    pub tool: String,
    pub detail: String,
    pub respond: oneshot::Sender<PermissionDecision>,
}

pub struct QuestionPrompt {
    pub request: QuestionRequest,
    pub respond: oneshot::Sender<Option<QuestionAnswer>>,
}

/// Image pasted/attached in the composer and waiting for the next submit.
#[derive(Clone, Debug)]
pub struct PendingImage {
    pub label: String,
    pub image: ImageAttachment,
}

pub struct SearchState {
    pub query: Vec<char>,
    pub cursor: usize,
    pub matches: Vec<usize>,
    pub current: usize,
}

pub struct RenameState {
    pub input: Vec<char>,
    pub cursor: usize,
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
pub enum SettingStep {
    Section,
    SearchProvider,
    SearxngUrl,
    BraveKey,
    SerperKey,
}

#[derive(Clone, Debug)]
pub struct SettingWizard {
    pub step: SettingStep,
    pub section_selected: usize,
    pub provider_selected: usize,
    pub provider: String,
    pub searxng_url: String,
    pub brave_api_key: String,
    pub serper_api_key: String,
}

#[derive(Clone, Debug)]
pub struct SettingSaveInfo {
    pub provider: String,
    pub searxng_url: Option<String>,
    pub brave_api_key: Option<String>,
    pub serper_api_key: Option<String>,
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
    /// Live detail for tool entries (e.g. subagent activity or diff preview).
    pub detail: Option<String>,
    pub created_at: SystemTime,
    pub started_at: Option<Instant>,
    pub duration_ms: Option<u64>,
}

impl Entry {
    pub fn new(kind: EntryKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            tool_id: None,
            status: None,
            detail: None,
            created_at: SystemTime::now(),
            started_at: None,
            duration_ms: None,
        }
    }
}

pub struct SideQuestion {
    pub id: u64,
    pub question: String,
    pub answer: String,
    pub loading: bool,
    pub error: Option<String>,
    pub scroll: usize,
}

pub struct SessionPicker {
    pub items: Vec<SessionChoice>,
    pub selected: usize,
    pub rename: Option<RenameState>,
}

pub enum AppAction {
    None,
    Submit(String),
    SubmitQueued(String),
    Connect(ConnectInfo),
    ModelSaved(ModelSaveInfo),
    SettingSaved(SettingSaveInfo),
    ToggleMode,
    RefreshJobs,
    KillJob,
    Shell(String),
    ResumeSession(PathBuf),
    Quit,
}

pub struct App {
    pub project: String,
    pub project_dir: PathBuf,
    pub model: String,
    pub session: String,
    pub session_file: Option<PathBuf>,
    pub session_picker: Option<SessionPicker>,
    pub commands: Vec<CommandItem>,
    pub entries: Vec<Entry>,
    pub input: Vec<char>,
    pub cursor: usize,
    pub pending_images: Vec<PendingImage>,
    pub suggestions: Vec<CommandItem>,
    pub selected: usize,
    pub show_suggestions: bool,
    pub file_suggestions: Vec<String>,
    pub show_file_suggestions: bool,
    pub shell_mode: bool,
    pub side: Option<SideQuestion>,
    pub side_seq: u64,
    pub busy: bool,
    pub status: String,
    pub scroll_back: usize,
    pub auto_scroll: bool,
    pub permissions: VecDeque<PermissionPrompt>,
    pub question: Option<QuestionState>,
    pub question_queue: VecDeque<QuestionPrompt>,
    pub connect: Option<ConnectWizard>,
    pub model_wizard: Option<ModelWizard>,
    pub setting_wizard: Option<SettingWizard>,
    pub mode: AgentMode,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_tokens: u64,
    pub context_limit: Option<u32>,
    pub next_actions: Vec<String>,
    pub next_open: bool,
    pub next_selected: Option<usize>,
    pub jobs_open: bool,
    pub jobs_selected: usize,
    pub jobs: Vec<rambo_tools::terminal::TerminalSessionInfo>,
    pub should_quit: bool,
    /// Frame counter used for spinners and other lightweight animations.
    pub tick: u64,
    pub theme: Theme,
    pub git: Option<String>,
    pub show_tool_details: bool,
    pub composer_expanded: bool,
    pub composer_scroll: usize,
    pub queued_followups: usize,
    pub steering_count: usize,
    pub recent_commands: Vec<String>,
    pub search: Option<SearchState>,
    pub focus_entry: Option<usize>,
    pub turn_started: Option<Instant>,
    pub last_error: Option<String>,
}

impl App {
    pub fn new(
        project: String,
        project_dir: PathBuf,
        model: String,
        session: String,
        commands: Vec<CommandItem>,
    ) -> Self {
        let git = git_summary(&project_dir);
        let mut app = Self {
            project,
            project_dir,
            model,
            session,
            session_file: None,
            session_picker: None,
            commands,
            entries: Vec::new(),
            input: Vec::new(),
            cursor: 0,
            pending_images: Vec::new(),
            suggestions: Vec::new(),
            selected: 0,
            show_suggestions: false,
            file_suggestions: Vec::new(),
            show_file_suggestions: false,
            shell_mode: false,
            side: None,
            side_seq: 0,
            busy: false,
            status: "Ready".into(),
            scroll_back: 0,
            auto_scroll: true,
            permissions: VecDeque::new(),
            question: None,
            question_queue: VecDeque::new(),
            connect: None,
            model_wizard: None,
            setting_wizard: None,
            mode: AgentMode::Build,
            input_tokens: 0,
            output_tokens: 0,
            context_tokens: 0,
            context_limit: None,
            next_actions: Vec::new(),
            next_open: false,
            next_selected: None,
            jobs_open: false,
            jobs_selected: 0,
            jobs: Vec::new(),
            should_quit: false,
            tick: 0,
            theme: *Theme::cached(),
            git,
            show_tool_details: true,
            composer_expanded: false,
            composer_scroll: 0,
            queued_followups: 0,
            steering_count: 0,
            recent_commands: Vec::new(),
            search: None,
            focus_entry: None,
            turn_started: None,
            last_error: None,
        };
        app.push_system("Type a prompt, / for commands, @ for files, or ! for shell. Ctrl+V pastes images. Tab completes, Ctrl+X exits.".into());
        app
    }

    pub fn refresh_git(&mut self) {
        self.git = git_summary(&self.project_dir);
    }

    pub fn note_command(&mut self, name: &str) {
        self.recent_commands.retain(|c| c != name);
        self.recent_commands.insert(0, name.to_string());
        self.recent_commands.truncate(5);
    }

    pub fn clear_next_actions(&mut self) {
        self.next_actions.clear();
        self.next_open = false;
        self.next_selected = None;
    }

    pub fn toggle_jobs(&mut self) {
        self.jobs_open = !self.jobs_open;
        if self.jobs_open {
            self.status = "Jobs".into();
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
        self.status = "Next action".into();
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

    pub fn prepare_session_switch(&mut self) {
        self.clear_next_actions();
        self.pending_images.clear();
        self.input.clear();
        self.cursor = 0;
        self.clear_suggestions();
        self.shell_mode = false;
        self.side = None;
        self.jobs_open = false;
        self.session_picker = None;
        self.scroll_back = 0;
        self.auto_scroll = true;
        self.search = None;
        self.focus_entry = None;
        self.composer_scroll = 0;
        self.composer_expanded = false;
        self.context_tokens = 0;
        self.context_limit = None;
        self.status = "Ready".into();
    }

    pub fn open_session_picker(&mut self, items: Vec<SessionChoice>) {
        if items.is_empty() {
            return;
        }
        self.clear_next_actions();
        self.jobs_open = false;
        self.session_picker = Some(SessionPicker {
            items,
            selected: 0,
            rename: None,
        });
        self.status = "Sessions".into();
    }

    /// Start the connect wizard. If `prefill_url` is provided (from `/connect <url>`),
    /// the URL step is pre-validated and we jump straight to the API key step.
    pub fn start_connect_with_url(
        &mut self,
        base_url: String,
        api_key: String,
        priority: String,
        prefill_url: Option<String>,
    ) {
        let mut step = ConnectStep::BaseUrl;
        let mut input = base_url.clone();
        let mut status = "Connect: Base URL".to_string();
        let mut msg = "Connect provider — enter API URL, API key (optional), and priority. Enter confirms, Esc cancels.".to_string();
        let mut effective_base = base_url.clone();

        if let Some(url) = prefill_url {
            let url = url.trim().to_string();
            if url.starts_with("http://") || url.starts_with("https://") {
                effective_base = url.clone();
                step = ConnectStep::ApiKey;
                input = api_key.clone();
                status = "Connect: API key".to_string();
                msg = format!(
                    "Connect provider — URL: {url}. Enter API key (optional, Enter to skip), then priority. Esc goes back."
                );
            } else {
                input = url;
                msg = "Connect provider — base URL must start with http:// or https://".to_string();
            }
        }

        self.connect = Some(ConnectWizard {
            step,
            base_url: effective_base,
            api_key,
            priority,
        });
        self.set_input_text(input);
        self.suggestions.clear();
        self.show_suggestions = false;
        self.selected = 0;
        self.status = status;
        self.push_system(msg);
    }

    pub(crate) fn set_input_text(&mut self, text: String) {
        self.input = text.chars().collect();
        self.cursor = self.input.len();
    }

    pub fn input_string(&self) -> String {
        self.input.iter().collect()
    }

    fn clear_suggestions(&mut self) {
        self.suggestions.clear();
        self.show_suggestions = false;
        self.file_suggestions.clear();
        self.show_file_suggestions = false;
        self.selected = 0;
    }

    fn has_active_suggestions(&self) -> bool {
        (self.show_suggestions && !self.suggestions.is_empty())
            || (self.show_file_suggestions && !self.file_suggestions.is_empty())
    }

    fn active_suggestion_len(&self) -> usize {
        if self.show_file_suggestions {
            self.file_suggestions.len()
        } else {
            self.suggestions.len()
        }
    }

    /// Return (start char index, token) for the word under the cursor when it
    /// begins with `@`.
    fn active_at_token(&self) -> Option<(usize, String)> {
        let mut start = self.cursor;
        while start > 0 && !self.input[start - 1].is_whitespace() {
            start -= 1;
        }
        if start >= self.cursor {
            return None;
        }
        let token: String = self.input[start..self.cursor].iter().collect();
        if token.starts_with('@') {
            Some((start, token))
        } else {
            None
        }
    }

    fn refresh_suggestions(&mut self) {
        self.clear_suggestions();
        if self.shell_mode {
            return;
        }
        if let Some((_, token)) = self.active_at_token() {
            if let Some(rest) = token.strip_prefix('@') {
                if rest.contains('#') {
                    return;
                }
                let query = rest;
                let items = attachments::suggest_files(&self.project_dir, query, 12);
                if !items.is_empty() {
                    self.file_suggestions = items;
                    self.show_file_suggestions = true;
                    self.selected = 0;
                    return;
                }
            }
        }
        let input = self.input_string();
        self.suggestions =
            commands::completions_ranked(&self.commands, &input, &self.recent_commands);
        self.show_suggestions = !self.suggestions.is_empty();
        self.selected = 0;
    }

    fn accept_suggestion(&mut self, trailing_space: bool) {
        if self.show_file_suggestions && !self.file_suggestions.is_empty() {
            let Some((start, _)) = self.active_at_token() else {
                return;
            };
            let Some(path) = self.file_suggestions.get(self.selected).cloned() else {
                return;
            };
            let mut insert: Vec<char> = format!("@{path}").chars().collect();
            if trailing_space {
                insert.push(' ');
            }
            let inserted = insert.len();
            self.input.splice(start..self.cursor, insert);
            self.cursor = start + inserted;
            self.clear_suggestions();
            return;
        }
        if let Some(cmd) = self.suggestions.get(self.selected).cloned() {
            let mut text = format!("/{}", cmd.name);
            if trailing_space {
                text.push(' ');
            }
            self.input = text.chars().collect();
            self.cursor = self.input.len();
            self.clear_suggestions();
        }
    }

    fn submit_text(&mut self, text: String, queued: bool) -> AppAction {
        let text = text.trim().to_string();
        if text.is_empty() && self.pending_images.is_empty() {
            return AppAction::None;
        }
        let shell_cmd = if self.shell_mode {
            Some(text.clone())
        } else {
            text.strip_prefix('!').map(|rest| rest.trim().to_string())
        };
        if let Some(cmd) = shell_cmd {
            self.input.clear();
            self.cursor = 0;
            self.clear_suggestions();
            self.shell_mode = false;
            self.auto_scroll = true;
            self.scroll_back = 0;
            if cmd.is_empty() {
                self.shell_mode = true;
                self.status = "Shell".into();
                return AppAction::None;
            }
            return AppAction::Shell(cmd);
        }
        self.input.clear();
        self.cursor = 0;
        self.composer_scroll = 0;
        self.clear_suggestions();
        self.auto_scroll = true;
        self.scroll_back = 0;
        if queued {
            AppAction::SubmitQueued(text)
        } else {
            AppAction::Submit(text)
        }
    }

    fn modal_open(&self) -> bool {
        self.connect.is_some()
            || self.model_wizard.is_some()
            || self.setting_wizard.is_some()
            || self.question.is_some()
            || self.permissions.front().is_some()
            || self.session_picker.is_some()
            || self.side.is_some()
            || self.jobs_open
            || self.next_selected.is_some()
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
            if self.modal_open() || self.search.is_some() {
                return AppAction::None;
            }
            if self.busy {
                self.push_system("Wait for the current turn before using next actions.".into());
            } else if !self.focus_next_actions() {
                self.push_system("No next actions available.".into());
            }
            return AppAction::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('f') {
            if !self.modal_open() && self.search.is_none() {
                self.start_search();
            }
            return AppAction::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('e') {
            if !self.modal_open() && self.search.is_none() {
                self.show_tool_details = !self.show_tool_details;
                if !self.busy {
                    self.status = if self.show_tool_details {
                        "Tool details expanded".into()
                    } else {
                        "Tool details collapsed".into()
                    };
                }
            }
            return AppAction::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('o') {
            if !self.modal_open() && self.search.is_none() {
                self.composer_expanded = !self.composer_expanded;
                self.composer_scroll = 0;
            }
            return AppAction::None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('y') {
            if !self.modal_open() {
                self.copy_selected_or_last(false);
            }
            return AppAction::None;
        }
        if self.search.is_some() {
            return self.handle_search_key(key);
        }
        if self.connect.is_some() {
            return self.handle_connect_key(key);
        }
        if self.model_wizard.is_some() {
            return self.handle_model_key(key);
        }
        if self.setting_wizard.is_some() {
            return self.handle_setting_key(key);
        }
        if self.question.is_some() {
            return self.handle_question_key(key);
        }
        if !self.permissions.is_empty() {
            return self.handle_permission_key(key);
        }
        if self.side.is_some() {
            return self.handle_side_key(key);
        }
        if self.session_picker.is_some() {
            return self.handle_session_picker_key(key);
        }
        if self.jobs_open {
            return self.handle_jobs_key(key);
        }
        if self.next_selected.is_some() {
            return self.handle_next_key(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('v') {
            self.paste_clipboard();
            return AppAction::None;
        }
        if !self.shell_mode
            && self.input.is_empty()
            && self.pending_images.is_empty()
            && self.focus_entry.is_none()
            && !self.has_active_suggestions()
            && !self.next_actions.is_empty()
        {
            if let KeyCode::Char(c @ '1'..='2') = key.code {
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT)
                {
                    let idx = (c as u8 - b'1') as usize;
                    if let Some(action) = self.next_actions.get(idx).cloned() {
                        self.clear_next_actions();
                        return AppAction::Submit(action);
                    }
                }
            }
        }
        match key.code {
            KeyCode::Enter if self.shell_mode => {
                let text = self.input_string();
                self.submit_text(text, false)
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::ALT) => {
                if self.has_active_suggestions() {
                    self.accept_suggestion(false);
                }
                let text = self.input_string();
                self.submit_text(text, true)
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.focus_entry = None;
                self.input.insert(self.cursor, '\n');
                self.cursor += 1;
                self.composer_scroll = 0;
                self.refresh_suggestions();
                AppAction::None
            }
            KeyCode::Enter if self.has_active_suggestions() => {
                self.accept_suggestion(false);
                let text = self.input_string();
                self.submit_text(text, false)
            }
            KeyCode::Enter => {
                let text = self.input_string();
                self.submit_text(text, false)
            }
            KeyCode::Tab => {
                if self.has_active_suggestions() {
                    self.accept_suggestion(true);
                } else if self.input.is_empty() {
                    return AppAction::ToggleMode;
                }
                AppAction::None
            }
            KeyCode::BackTab => AppAction::ToggleMode,
            KeyCode::Up => {
                if self.has_active_suggestions() {
                    let len = self.active_suggestion_len();
                    if len > 0 {
                        self.selected = if self.selected == 0 {
                            len - 1
                        } else {
                            self.selected - 1
                        };
                    }
                } else if !self.move_cursor_vertical(true) {
                    self.scroll_back = self.scroll_back.saturating_add(3);
                    self.auto_scroll = false;
                }
                AppAction::None
            }
            KeyCode::Down => {
                if self.has_active_suggestions() {
                    let len = self.active_suggestion_len();
                    if len > 0 {
                        self.selected = (self.selected + 1) % len;
                    }
                } else if !self.move_cursor_vertical(false) {
                    if self.scroll_back > 0 {
                        self.scroll_back = self.scroll_back.saturating_sub(3);
                        if self.scroll_back == 0 {
                            self.auto_scroll = true;
                        }
                    }
                }
                AppAction::None
            }
            KeyCode::PageUp => {
                self.focus_entry = None;
                self.scroll_back = self.scroll_back.saturating_add(12);
                self.auto_scroll = false;
                AppAction::None
            }
            KeyCode::PageDown => {
                self.focus_entry = None;
                self.scroll_back = self.scroll_back.saturating_sub(12);
                if self.scroll_back == 0 {
                    self.auto_scroll = true;
                }
                AppAction::None
            }
            KeyCode::Esc => {
                if self.focus_entry.take().is_some() {
                    self.status = "Ready".into();
                } else if self.shell_mode {
                    self.shell_mode = false;
                    self.input.clear();
                    self.cursor = 0;
                    self.clear_suggestions();
                    self.status = "Ready".into();
                } else if self.has_active_suggestions() {
                    self.clear_suggestions();
                } else if !self.pending_images.is_empty() {
                    self.pending_images.clear();
                    self.status = "Removed attached images".into();
                } else {
                    self.auto_scroll = true;
                    self.scroll_back = 0;
                }
                AppAction::None
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.input.clear();
                self.cursor = 0;
                self.composer_scroll = 0;
                self.refresh_suggestions();
                AppAction::None
            }
            KeyCode::Char(c @ ('y' | 'c'))
                if self.focus_entry.is_some()
                    && self.input.is_empty()
                    && !self.shell_mode
                    && !self.has_active_suggestions() =>
            {
                self.copy_selected_or_last(c == 'c');
                AppAction::None
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.focus_entry = None;
                if c == '!' && self.input.is_empty() && self.cursor == 0 && !self.shell_mode {
                    self.shell_mode = true;
                    self.clear_suggestions();
                    self.status = "Shell".into();
                    return AppAction::None;
                }
                self.input.insert(self.cursor, c);
                self.cursor += 1;
                self.composer_scroll = 0;
                self.refresh_suggestions();
                AppAction::None
            }
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.input.remove(self.cursor);
                    self.composer_scroll = 0;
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

    pub fn start_search(&mut self) {
        self.focus_entry = None;
        self.search = Some(SearchState {
            query: Vec::new(),
            cursor: 0,
            matches: Vec::new(),
            current: 0,
        });
        self.status = "Find".into();
    }

    fn update_search_matches(&mut self) {
        let Some(state) = self.search.as_ref() else {
            return;
        };
        let q: String = state.query.iter().collect::<String>().to_lowercase();
        if q.trim().is_empty() {
            if let Some(s) = self.search.as_mut() {
                s.matches.clear();
                s.current = 0;
            }
            self.focus_entry = None;
            return;
        }
        let matches: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind != EntryKind::System)
            .filter(|(_, e)| {
                e.text.to_lowercase().contains(&q)
                    || e.detail
                        .as_deref()
                        .map(|d| d.to_lowercase().contains(&q))
                        .unwrap_or(false)
            })
            .map(|(i, _)| i)
            .collect();
        let first = matches.first().copied();
        if let Some(s) = self.search.as_mut() {
            s.matches = matches;
            s.current = 0;
        }
        self.focus_entry = first;
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> AppAction {
        match key.code {
            KeyCode::Esc => {
                self.search = None;
                self.focus_entry = None;
                self.status = "Ready".into();
            }
            KeyCode::Enter => {
                let selected = self.search.as_ref().and_then(|s| {
                    s.matches
                        .get(s.current)
                        .copied()
                        .or_else(|| s.matches.first().copied())
                });
                self.focus_entry = selected;
                self.search = None;
                self.status = if selected.is_some() {
                    "Selected · y copy · c code · Esc clear".into()
                } else {
                    "No matches".into()
                };
            }
            KeyCode::Up | KeyCode::Down => {
                let up = key.code == KeyCode::Up;
                let mut focus = None;
                if let Some(s) = self.search.as_mut() {
                    let len = s.matches.len();
                    if len > 0 {
                        s.current = if up {
                            if s.current == 0 {
                                len - 1
                            } else {
                                s.current - 1
                            }
                        } else {
                            (s.current + 1) % len
                        };
                        focus = s.matches.get(s.current).copied();
                    }
                }
                if focus.is_some() {
                    self.focus_entry = focus;
                }
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(s) = self.search.as_mut() {
                    s.query.clear();
                    s.cursor = 0;
                }
                self.update_search_matches();
            }
            KeyCode::Left => {
                if let Some(s) = self.search.as_mut() {
                    s.cursor = s.cursor.saturating_sub(1);
                }
            }
            KeyCode::Right => {
                if let Some(s) = self.search.as_mut() {
                    if s.cursor < s.query.len() {
                        s.cursor += 1;
                    }
                }
            }
            KeyCode::Home => {
                if let Some(s) = self.search.as_mut() {
                    s.cursor = 0;
                }
            }
            KeyCode::End => {
                if let Some(s) = self.search.as_mut() {
                    s.cursor = s.query.len();
                }
            }
            KeyCode::Backspace => {
                if let Some(s) = self.search.as_mut() {
                    if s.cursor > 0 {
                        s.cursor -= 1;
                        s.query.remove(s.cursor);
                    }
                }
                self.update_search_matches();
            }
            KeyCode::Delete => {
                if let Some(s) = self.search.as_mut() {
                    if s.cursor < s.query.len() {
                        s.query.remove(s.cursor);
                    }
                }
                self.update_search_matches();
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                if let Some(s) = self.search.as_mut() {
                    s.query.insert(s.cursor, c);
                    s.cursor += 1;
                }
                self.update_search_matches();
            }
            _ => {}
        }
        AppAction::None
    }

    fn copy_selected_or_last(&mut self, copy_code: bool) {
        let idx = self.focus_entry.or_else(|| {
            self.entries
                .iter()
                .rposition(|e| matches!(e.kind, EntryKind::Assistant | EntryKind::User))
        });
        let Some(entry) = idx.and_then(|i| self.entries.get(i)) else {
            self.push_system("Nothing to copy.".into());
            return;
        };
        let mut text = entry.text.clone();
        if entry.kind == EntryKind::Tool {
            if let Some(detail) = entry.detail.as_deref() {
                text.push('\n');
                text.push_str(detail);
            }
        }
        let mut label = "message";
        if copy_code {
            if let Some(code) = extract_code_block(&text) {
                text = code;
                label = "code block";
            }
        }
        if copy_to_clipboard(&text) {
            self.status = format!("Copied {label}");
        } else {
            self.push_system("No clipboard tool found (wl-copy, xclip, or xsel).".into());
        }
        self.focus_entry = None;
    }

    fn move_cursor_vertical(&mut self, up: bool) -> bool {
        if !self.input.contains(&'\n') {
            return false;
        }
        let cursor = self.cursor;
        let line_start = self.input[..cursor]
            .iter()
            .rposition(|c| *c == '\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        let col = cursor - line_start;
        if up {
            if line_start == 0 {
                return false;
            }
            let prev_end = line_start - 1;
            let prev_start = self.input[..prev_end]
                .iter()
                .rposition(|c| *c == '\n')
                .map(|i| i + 1)
                .unwrap_or(0);
            let prev_len = prev_end - prev_start;
            self.cursor = prev_start + col.min(prev_len);
        } else {
            let line_end = self.input[cursor..]
                .iter()
                .position(|c| *c == '\n')
                .map(|i| cursor + i)
                .unwrap_or(self.input.len());
            if line_end >= self.input.len() {
                return false;
            }
            let next_start = line_end + 1;
            let next_len = self.input[next_start..]
                .iter()
                .position(|c| *c == '\n')
                .unwrap_or(self.input.len() - next_start);
            self.cursor = next_start + col.min(next_len);
        }
        self.composer_scroll = 0;
        true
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
        self.status = "Question".into();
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
                + if state.prompt.request.allow_custom {
                    1
                } else {
                    0
                };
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

    fn handle_session_picker_key(&mut self, key: KeyEvent) -> AppAction {
        if let Some(picker) = self.session_picker.as_mut() {
            if let Some(rename) = picker.rename.as_mut() {
                match key.code {
                    KeyCode::Esc => {
                        picker.rename = None;
                        self.status = "Sessions".into();
                    }
                    KeyCode::Enter => {
                        let name: String = rename.input.iter().collect();
                        let name = name.trim().to_string();
                        let idx = picker.selected;
                        let path = picker.items.get(idx).map(|i| i.path.clone());
                        if name.is_empty() || path.is_none() {
                            picker.rename = None;
                            self.status = "Sessions".into();
                        } else if let Some(path) = path {
                            match sessions::rename_session(&path, &name) {
                                Ok(()) => {
                                    if let Some(item) = picker.items.get_mut(idx) {
                                        item.title = name.chars().take(80).collect();
                                    }
                                    picker.rename = None;
                                    self.status = "Renamed session".into();
                                }
                                Err(e) => {
                                    self.status = format!("Rename failed: {e}");
                                    picker.rename = None;
                                }
                            }
                        }
                    }
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        rename.input.clear();
                        rename.cursor = 0;
                    }
                    KeyCode::Char(c)
                        if !key.modifiers.contains(KeyModifiers::CONTROL)
                            && !key.modifiers.contains(KeyModifiers::ALT) =>
                    {
                        rename.input.insert(rename.cursor, c);
                        rename.cursor += 1;
                    }
                    KeyCode::Backspace => {
                        if rename.cursor > 0 {
                            rename.cursor -= 1;
                            rename.input.remove(rename.cursor);
                        }
                    }
                    KeyCode::Delete => {
                        if rename.cursor < rename.input.len() {
                            rename.input.remove(rename.cursor);
                        }
                    }
                    KeyCode::Left => rename.cursor = rename.cursor.saturating_sub(1),
                    KeyCode::Right => {
                        if rename.cursor < rename.input.len() {
                            rename.cursor += 1;
                        }
                    }
                    KeyCode::Home => rename.cursor = 0,
                    KeyCode::End => rename.cursor = rename.input.len(),
                    _ => {}
                }
                return AppAction::None;
            }
        }
        let Some(picker) = self.session_picker.as_mut() else {
            return AppAction::None;
        };
        let len = picker.items.len();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.session_picker = None;
                self.status = "Ready".into();
                AppAction::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if len > 0 {
                    picker.selected = if picker.selected == 0 {
                        len - 1
                    } else {
                        picker.selected - 1
                    };
                }
                AppAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if len > 0 {
                    picker.selected = (picker.selected + 1) % len;
                }
                AppAction::None
            }
            KeyCode::Home => {
                picker.selected = 0;
                AppAction::None
            }
            KeyCode::End => {
                if len > 0 {
                    picker.selected = len - 1;
                }
                AppAction::None
            }
            KeyCode::PageUp => {
                picker.selected = picker.selected.saturating_sub(6);
                AppAction::None
            }
            KeyCode::PageDown => {
                if len > 0 {
                    picker.selected = (picker.selected + 6).min(len - 1);
                }
                AppAction::None
            }
            KeyCode::Char('r') => {
                if let Some(item) = picker.items.get(picker.selected) {
                    let initial: Vec<char> = item.title.chars().collect();
                    let cursor = initial.len();
                    picker.rename = Some(RenameState {
                        input: initial,
                        cursor,
                    });
                    self.status = "Rename session".into();
                }
                AppAction::None
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                let Some(item) = picker.items.get(picker.selected).cloned() else {
                    return AppAction::None;
                };
                match sessions::delete_session(&item.path) {
                    Ok(()) => {
                        picker.items.remove(picker.selected);
                        if picker.items.is_empty() {
                            self.session_picker = None;
                            self.status = "Ready".into();
                        } else if picker.selected >= picker.items.len() {
                            picker.selected = picker.items.len() - 1;
                        }
                        self.status = format!("Deleted session: {}", item.title);
                    }
                    Err(e) => {
                        self.push_system(e);
                    }
                }
                AppAction::None
            }
            KeyCode::Char(c @ '1'..='9') => {
                let idx = (c as u8 - b'1') as usize;
                if idx < len {
                    picker.selected = idx;
                }
                AppAction::None
            }
            KeyCode::Enter => {
                let Some(item) = picker.items.get(picker.selected).cloned() else {
                    return AppAction::None;
                };
                self.session_picker = None;
                self.status = "Resuming session…".into();
                AppAction::ResumeSession(item.path)
            }
            _ => AppAction::None,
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
                    self.jobs_selected = if self.jobs_selected == 0 {
                        self.jobs.len() - 1
                    } else {
                        self.jobs_selected - 1
                    };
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

    fn handle_side_key(&mut self, key: KeyEvent) -> AppAction {
        match key.code {
            KeyCode::Esc => {
                self.side = None;
                self.status = if self.busy {
                    "Thinking…".into()
                } else {
                    "Ready".into()
                };
            }
            KeyCode::Up => {
                if let Some(s) = self.side.as_mut() {
                    s.scroll = s.scroll.saturating_sub(1);
                }
            }
            KeyCode::Down => {
                if let Some(s) = self.side.as_mut() {
                    s.scroll = s.scroll.saturating_add(1);
                }
            }
            KeyCode::PageUp => {
                if let Some(s) = self.side.as_mut() {
                    s.scroll = s.scroll.saturating_sub(8);
                }
            }
            KeyCode::PageDown => {
                if let Some(s) = self.side.as_mut() {
                    s.scroll = s.scroll.saturating_add(8);
                }
            }
            KeyCode::Char('c') => {
                let answer = self
                    .side
                    .as_ref()
                    .map(|s| s.answer.clone())
                    .unwrap_or_default();
                if answer.trim().is_empty() {
                    return AppAction::None;
                }
                if copy_to_clipboard(&answer) {
                    self.status = "Copied side answer".into();
                } else {
                    self.push_system("No clipboard tool found (wl-copy, xclip, or xsel).".into());
                }
            }
            _ => {}
        }
        AppAction::None
    }

    pub fn start_side(&mut self, question: String) -> u64 {
        self.side_seq = self.side_seq.wrapping_add(1).max(1);
        let id = self.side_seq;
        self.side = Some(SideQuestion {
            id,
            question,
            answer: String::new(),
            loading: true,
            error: None,
            scroll: 0,
        });
        self.status = "Side question…".into();
        id
    }

    pub fn apply_side_event(&mut self, ev: SideEvent) {
        let Some(side) = self.side.as_mut() else {
            return;
        };
        match ev {
            SideEvent::Delta { id, text } if id == side.id => side.answer.push_str(&text),
            SideEvent::Error { id, message } if id == side.id => {
                side.error = Some(message);
                side.loading = false;
            }
            SideEvent::Done { id } if id == side.id => {
                side.loading = false;
                if !self.busy {
                    self.status = "Side question ready".into();
                }
            }
            _ => {}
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
                if let Some(action) = self.next_actions.get(idx).cloned() {
                    self.clear_next_actions();
                    return AppAction::Submit(action);
                }
                AppAction::None
            }
            _ => AppAction::None,
        }
    }

    pub fn start_setting_wizard(&mut self, provider: String, searxng_url: String, brave_api_key: String, serper_api_key: String) {
        self.setting_wizard = Some(SettingWizard {
            step: SettingStep::Section,
            section_selected: 0,
            provider_selected: match provider.trim().to_ascii_lowercase().as_str() {
                "duckduckgo" | "ddg" => 1,
                "searxng" => 2,
                "brave" => 3,
                "serper" => 4,
                _ => 0,
            },
            provider,
            searxng_url,
            brave_api_key,
            serper_api_key,
        });
        self.set_input_text(String::new());
        self.suggestions.clear();
        self.show_suggestions = false;
        self.selected = 0;
        self.status = "Settings".into();
        self.push_system("Settings — select a section. (Search configures web_search; more sections can be added later.)".into());
    }

    fn setting_sections() -> Vec<&'static str> {
        vec!["Search (web search providers / keys / SearxNG)"]
    }
    fn setting_providers() -> Vec<&'static str> {
        vec!["auto (parallel, free-first)", "duckduckgo (free)", "searxng (self-hosted/free)", "brave (API key)", "serper (API key)"]
    }
    fn setting_provider_value(idx: usize) -> &'static str {
        match idx { 1 => "duckduckgo", 2 => "searxng", 3 => "brave", 4 => "serper", _ => "auto" }
    }

    pub fn setting_popup_options(&self) -> Vec<String> {
        let Some(w) = &self.setting_wizard else { return Vec::new(); };
        match w.step {
            SettingStep::Section => Self::setting_sections().into_iter().map(|s| s.to_string()).collect(),
            SettingStep::SearchProvider => Self::setting_providers().into_iter().map(|s| s.to_string()).collect(),
            _ => Vec::new(),
        }
    }
    pub fn setting_popup_title(&self) -> String {
        let Some(w) = &self.setting_wizard else { return String::new(); };
        match w.step {
            SettingStep::Section => " /setting · Section ".into(),
            SettingStep::SearchProvider => " /setting · Search provider ".into(),
            SettingStep::SearxngUrl => " /setting · SearxNG URL ".into(),
            SettingStep::BraveKey => " /setting · Brave API key ".into(),
            SettingStep::SerperKey => " /setting · Serper API key ".into(),
        }
    }
    pub fn setting_popup_height(&self) -> u16 {
        let Some(w) = &self.setting_wizard else { return 0; };
        match w.step {
            SettingStep::Section => (Self::setting_sections().len() as u16) + 2,
            SettingStep::SearchProvider => (Self::setting_providers().len() as u16) + 2,
            _ => 0,
        }
    }

    fn handle_setting_key(&mut self, key: KeyEvent) -> AppAction {
        let Some(step) = self.setting_wizard.as_ref().map(|w| w.step) else { return AppAction::None; };
        match key.code {
            KeyCode::Esc => {
                match step {
                    SettingStep::Section => {
                        self.setting_wizard = None;
                        self.set_input_text(String::new());
                        self.status = "Ready".into();
                        self.push_system("Settings cancelled.".into());
                    }
                    SettingStep::SearchProvider => {
                        if let Some(w) = self.setting_wizard.as_mut() { w.step = SettingStep::Section; }
                        self.set_input_text(String::new());
                        self.status = "Settings".into();
                    }
                    SettingStep::SearxngUrl => {
                        let v = self.input_string().trim().to_string();
                        if let Some(w) = self.setting_wizard.as_mut() { w.searxng_url = v; w.step = SettingStep::SearchProvider; }
                        self.set_input_text(String::new());
                        self.status = "Settings: provider".into();
                    }
                    SettingStep::BraveKey => {
                        let v = self.input_string().trim().to_string();
                        if let Some(w) = self.setting_wizard.as_mut() { w.brave_api_key = v; w.step = SettingStep::SearxngUrl; w.searxng_url = w.searxng_url.clone(); }
                        let prev = self.setting_wizard.as_ref().map(|w| w.searxng_url.clone()).unwrap_or_default();
                        self.set_input_text(prev);
                        self.status = "Settings: SearxNG URL".into();
                    }
                    SettingStep::SerperKey => {
                        let v = self.input_string().trim().to_string();
                        if let Some(w) = self.setting_wizard.as_mut() { w.serper_api_key = v; w.step = SettingStep::BraveKey; }
                        let prev = self.setting_wizard.as_ref().map(|w| w.brave_api_key.clone()).unwrap_or_default();
                        self.set_input_text(prev);
                        self.status = "Settings: Brave key".into();
                    }
                }
                AppAction::None
            }
            KeyCode::Up if matches!(step, SettingStep::Section | SettingStep::SearchProvider) => {
                if let Some(w) = self.setting_wizard.as_mut() {
                    let len = if matches!(step, SettingStep::Section) { Self::setting_sections().len() } else { Self::setting_providers().len() };
                    let sel = if matches!(step, SettingStep::Section) { &mut w.section_selected } else { &mut w.provider_selected };
                    if len > 0 { *sel = if *sel == 0 { len - 1 } else { *sel - 1 }; }
                }
                AppAction::None
            }
            KeyCode::Down if matches!(step, SettingStep::Section | SettingStep::SearchProvider) => {
                if let Some(w) = self.setting_wizard.as_mut() {
                    let len = if matches!(step, SettingStep::Section) { Self::setting_sections().len() } else { Self::setting_providers().len() };
                    let sel = if matches!(step, SettingStep::Section) { &mut w.section_selected } else { &mut w.provider_selected };
                    if len > 0 { *sel = (*sel + 1) % len; }
                }
                AppAction::None
            }
            KeyCode::Enter => match step {
                SettingStep::Section => {
                    let idx = self.setting_wizard.as_ref().map(|w| w.section_selected).unwrap_or(0);
                    if idx == 0 {
                        if let Some(w) = self.setting_wizard.as_mut() { w.step = SettingStep::SearchProvider; }
                        self.status = "Settings: provider".into();
                        self.push_system("Select web search provider. 'auto' uses free providers in parallel (DDG always, SearxNG if URL set, Brave/Serper if keys set).".into());
                    }
                    AppAction::None
                }
                SettingStep::SearchProvider => {
                    let idx = self.setting_wizard.as_ref().map(|w| w.provider_selected).unwrap_or(0);
                    let value = Self::setting_provider_value(idx).to_string();
                    let url = self.setting_wizard.as_ref().map(|w| w.searxng_url.clone()).unwrap_or_default();
                    if let Some(w) = self.setting_wizard.as_mut() { w.provider = value; w.step = SettingStep::SearxngUrl; }
                    self.set_input_text(url);
                    self.status = "Settings: SearxNG URL".into();
                    self.push_system("SearxNG URL (optional). Example: http://127.0.0.1:8888. Leave empty to skip.".into());
                    AppAction::None
                }
                SettingStep::SearxngUrl => {
                    let v = self.input_string().trim().trim_end_matches('/').to_string();
                    if !v.is_empty() && !(v.starts_with("http://") || v.starts_with("https://")) {
                        self.push_error("SearxNG URL must start with http:// or https:// (or be empty)".into());
                        return AppAction::None;
                    }
                    let prev = self.setting_wizard.as_ref().map(|w| w.brave_api_key.clone()).unwrap_or_default();
                    if let Some(w) = self.setting_wizard.as_mut() { w.searxng_url = v; w.step = SettingStep::BraveKey; }
                    self.set_input_text(prev);
                    self.status = "Settings: Brave key".into();
                    self.push_system("Brave API key (optional). Leave empty to skip.".into());
                    AppAction::None
                }
                SettingStep::BraveKey => {
                    let v = self.input_string().trim().to_string();
                    let prev = self.setting_wizard.as_ref().map(|w| w.serper_api_key.clone()).unwrap_or_default();
                    if let Some(w) = self.setting_wizard.as_mut() { w.brave_api_key = v; w.step = SettingStep::SerperKey; }
                    self.set_input_text(prev);
                    self.status = "Settings: Serper key".into();
                    self.push_system("Serper API key (optional). Enter to save settings.".into());
                    AppAction::None
                }
                SettingStep::SerperKey => {
                    let v = self.input_string().trim().to_string();
                    let Some(mut w) = self.setting_wizard.take() else { return AppAction::None; };
                    w.serper_api_key = v;
                    self.set_input_text(String::new());
                    self.status = "Saving settings…".into();
                    AppAction::SettingSaved(SettingSaveInfo {
                        provider: w.provider,
                        searxng_url: if w.searxng_url.trim().is_empty() { None } else { Some(w.searxng_url) },
                        brave_api_key: if w.brave_api_key.trim().is_empty() { None } else { Some(w.brave_api_key) },
                        serper_api_key: if w.serper_api_key.trim().is_empty() { None } else { Some(w.serper_api_key) },
                    })
                }
            },
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !matches!(step, SettingStep::Section | SettingStep::SearchProvider) {
                    self.set_input_text(String::new());
                }
                AppAction::None
            }
            KeyCode::Char(c)
                if !matches!(step, SettingStep::Section | SettingStep::SearchProvider)
                    && !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.input.insert(self.cursor, c);
                self.cursor += 1;
                AppAction::None
            }
            KeyCode::Backspace if !matches!(step, SettingStep::Section | SettingStep::SearchProvider) => {
                if self.cursor > 0 { self.cursor -= 1; self.input.remove(self.cursor); }
                AppAction::None
            }
            KeyCode::Delete if !matches!(step, SettingStep::Section | SettingStep::SearchProvider) => {
                if self.cursor < self.input.len() { self.input.remove(self.cursor); }
                AppAction::None
            }
            KeyCode::Left if !matches!(step, SettingStep::Section | SettingStep::SearchProvider) => {
                self.cursor = self.cursor.saturating_sub(1);
                AppAction::None
            }
            KeyCode::Right if !matches!(step, SettingStep::Section | SettingStep::SearchProvider) => {
                if self.cursor < self.input.len() { self.cursor += 1; }
                AppAction::None
            }
            KeyCode::Home if !matches!(step, SettingStep::Section | SettingStep::SearchProvider) => { self.cursor = 0; AppAction::None }
            KeyCode::End if !matches!(step, SettingStep::Section | SettingStep::SearchProvider) => { self.cursor = self.input.len(); AppAction::None }
            _ => AppAction::None,
        }
    }

    fn handle_connect_key(&mut self, key: KeyEvent) -> AppAction {
        let Some(step) = self.connect.as_ref().map(|w| w.step) else {
            return AppAction::None;
        };
        match key.code {
            KeyCode::Esc => {
                match step {
                    ConnectStep::BaseUrl => {
                        self.connect = None;
                        self.set_input_text(String::new());
                        self.suggestions.clear();
                        self.show_suggestions = false;
                        self.selected = 0;
                        self.status = "Ready".into();
                        self.push_system("Connection cancelled.".into());
                    }
                    ConnectStep::ApiKey => {
                        let current = self.input_string().trim().to_string();
                        let prev = if let Some(w) = self.connect.as_mut() {
                            w.api_key = current;
                            w.step = ConnectStep::BaseUrl;
                            w.base_url.clone()
                        } else {
                            String::new()
                        };
                        self.set_input_text(prev);
                        self.status = "Connect: Base URL".into();
                        self.push_system("Back to base URL.".into());
                    }
                    ConnectStep::Priority => {
                        let current = self.input_string().trim().to_string();
                        let prev = if let Some(w) = self.connect.as_mut() {
                            w.priority = current;
                            w.step = ConnectStep::ApiKey;
                            w.api_key.clone()
                        } else {
                            String::new()
                        };
                        self.set_input_text(prev);
                        self.status = "Connect: API key".into();
                        self.push_system("Back to API key.".into());
                    }
                }
                AppAction::None
            }
            KeyCode::Enter => match step {
                ConnectStep::BaseUrl => {
                    let val = self.input_string().trim().trim_end_matches('/').to_string();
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
                            w.base_url = val.clone();
                            w.step = ConnectStep::ApiKey;
                            w.api_key.clone()
                        })
                        .unwrap_or_default();
                    self.set_input_text(api_key);
                    self.status = "Connect: API key".into();
                    self.push_system(format!(
                        "URL: {val}. Enter API key (optional, Enter to skip)."
                    ));
                    AppAction::None
                }
                ConnectStep::ApiKey => {
                    let val = self.input_string().trim().to_string();
                    let priority = self
                        .connect
                        .as_mut()
                        .map(|w| {
                            w.api_key = val.clone();
                            w.step = ConnectStep::Priority;
                            w.priority.clone()
                        })
                        .unwrap_or_default();
                    self.set_input_text(if priority.trim().is_empty() {
                        "50".to_string()
                    } else {
                        priority
                    });
                    self.status = "Connect: Priority".into();
                    if val.is_empty() {
                        self.push_system(
                            "API key: (none). Enter priority 1-1000 (Enter for default).".into(),
                        );
                    } else {
                        self.push_system(
                            "API key saved. Enter priority 1-1000 (Enter for default).".into(),
                        );
                    }
                    AppAction::None
                }
                ConnectStep::Priority => {
                    let val = self.input_string().trim().to_string();
                    let parsed = if val.is_empty() {
                        50u16
                    } else {
                        match val.parse::<u16>() {
                            Ok(n) if (1..=1000).contains(&n) => n,
                            _ => {
                                self.push_error("Priority must be a number from 1 to 1000.".into());
                                return AppAction::None;
                            }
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
        let decision = match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                Some(PermissionDecision::Allow)
            }
            KeyCode::Char('a') | KeyCode::Char('A') => Some(PermissionDecision::Always),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                Some(PermissionDecision::Deny)
            }
            _ => None,
        };
        if let Some(decision) = decision {
            if let Some(p) = self.permissions.pop_front() {
                let _ = p.respond.send(decision);
            }
        }
        AppAction::None
    }

    pub fn take_pending_images(&mut self) -> Vec<ImageAttachment> {
        self.pending_images.drain(..).map(|p| p.image).collect()
    }

    pub fn add_pending_image(&mut self, label: String, image: ImageAttachment) {
        self.pending_images.push(PendingImage { label, image });
        let n = self.pending_images.len();
        self.status = format!("{n} image{} attached", if n == 1 { "" } else { "s" });
    }

    fn paste_clipboard(&mut self) {
        if let Some((image, label)) = attachments::clipboard_image() {
            self.add_pending_image(label, image);
            return;
        }
        if let Some(text) = attachments::clipboard_text() {
            self.handle_paste(&text);
            return;
        }
        self.push_system("Clipboard is empty or unavailable.".into());
    }

    pub fn handle_paste(&mut self, text: &str) {
        if self.side.is_some() {
            return;
        }
        let plain = self.search.is_none()
            && self.session_picker.is_none()
            && self.connect.is_none()
            && self.model_wizard.is_none()
            && self.question.is_none()
            && !self.jobs_open
            && self.next_selected.is_none();
        if plain {
            if let Some(path) = attachments::resolve_image_path(&self.project_dir, text.trim()) {
                let label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "image".into());
                match attachments::read_image_file(&path) {
                    Ok(image) => self.add_pending_image(label, image),
                    Err(e) => self.push_error(format!("Cannot attach image: {e}")),
                }
                return;
            }
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        if let Some(search) = self.search.as_mut() {
            let flat: String = normalized
                .chars()
                .map(|c| if c == '\n' { ' ' } else { c })
                .collect();
            for c in flat.chars() {
                search.query.insert(search.cursor, c);
                search.cursor += 1;
            }
            self.update_search_matches();
            return;
        }
        if let Some(picker) = self.session_picker.as_mut() {
            if let Some(rename) = picker.rename.as_mut() {
                let flat: String = normalized
                    .chars()
                    .map(|c| if c == '\n' { ' ' } else { c })
                    .collect();
                for c in flat.chars() {
                    rename.input.insert(rename.cursor, c);
                    rename.cursor += 1;
                }
            }
            return;
        }
        let single_line = self.connect.is_some() || self.model_wizard.is_some() || self.setting_wizard.is_some();
        let cleaned = if single_line {
            normalized.replace('\n', " ")
        } else {
            normalized
        };
        if let Some(state) = self.question.as_mut() {
            if state.custom_mode {
                for c in cleaned.chars() {
                    state.custom_input.insert(state.custom_cursor, c);
                    state.custom_cursor += 1;
                }
                return;
            }
        }
        self.focus_entry = None;
        for c in cleaned.chars() {
            self.input.insert(self.cursor, c);
            self.cursor += 1;
        }
        self.composer_scroll = 0;
        if self.connect.is_none() && self.model_wizard.is_none() {
            self.refresh_suggestions();
        }
    }

    pub fn push_user(&mut self, text: impl Into<String>) {
        self.entries.push(Entry::new(EntryKind::User, text));
    }

    pub fn push_assistant(&mut self, text: impl Into<String>) {
        self.entries.push(Entry::new(EntryKind::Assistant, text));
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

    #[allow(dead_code)]
    pub fn push_tool_start(&mut self, id: String, name: String) {
        self.push_tool_call(id, name, None);
    }

    pub fn push_tool_call(&mut self, id: String, name: String, detail: Option<String>) {
        let mut entry = Entry::new(EntryKind::Tool, name);
        entry.tool_id = Some(id);
        entry.status = Some("running".into());
        entry.detail = detail;
        entry.started_at = Some(Instant::now());
        self.entries.push(entry);
    }

    #[allow(dead_code)]
    pub fn push_tool_end(&mut self, id: &str, name: &str, is_error: bool) {
        self.push_tool_end_with_content(id, name, is_error, None);
    }

    pub fn push_tool_end_with_content(
        &mut self,
        id: &str,
        name: &str,
        is_error: bool,
        content: Option<&str>,
    ) {
        let status = if is_error { "error" } else { "ok" };
        if is_error {
            let detail = content
                .and_then(|c| crate::tui::tool_summary::result_detail(name, c, true))
                .or_else(|| content.map(|c| c.to_string()))
                .unwrap_or_else(|| "tool failed".to_string());
            self.last_error = Some(crate::tui::redact_error_tail(
                &format!("tool {name} failed: {detail}"),
                1200,
            ));
        }
        if let Some(e) = self
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.kind == EntryKind::Tool && e.tool_id.as_deref() == Some(id))
        {
            e.status = Some(status.into());
            if let Some(started) = e.started_at {
                e.duration_ms = Some(started.elapsed().as_millis() as u64);
            }
            if is_error {
                if let Some(detail) =
                    content.and_then(|c| crate::tui::tool_summary::result_detail(name, c, true))
                {
                    e.detail = Some(detail);
                }
            }
            return;
        }
        let mut entry = Entry::new(EntryKind::Tool, name);
        entry.tool_id = Some(id.into());
        entry.status = Some(status.into());
        entry.detail =
            content.and_then(|c| crate::tui::tool_summary::result_detail(name, c, is_error));
        entry.started_at = Some(Instant::now());
        entry.duration_ms = Some(0);
        self.entries.push(entry);
    }

    pub fn push_system(&mut self, text: String) {
        self.entries.push(Entry::new(EntryKind::System, text));
    }

    pub fn push_error(&mut self, text: String) {
        self.last_error = Some(crate::tui::redact_error_tail(&text, 1200));
        self.entries.push(Entry::new(EntryKind::Error, text));
    }

    pub fn clear_transcript(&mut self) {
        self.entries.clear();
        self.scroll_back = 0;
        self.auto_scroll = true;
        self.search = None;
        self.focus_entry = None;
    }

    pub fn enqueue_permission(&mut self, p: PermissionPrompt) {
        self.permissions.push_back(p);
    }
}

fn git_summary(project: &std::path::Path) -> Option<String> {
    let branch = Command::new("git")
        .arg("-C")
        .arg(project)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !branch.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&branch.stdout).trim().to_string();
    if name.is_empty() || name == "HEAD" {
        return None;
    }
    let dirty = Command::new("git")
        .arg("-C")
        .arg(project)
        .args(["status", "--porcelain"])
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().count())
        .unwrap_or(0);
    Some(if dirty > 0 {
        format!("{name} ●{dirty}")
    } else {
        name
    })
}

/// First fenced code block in markdown, without the fence lines.
fn extract_code_block(text: &str) -> Option<String> {
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim_start().starts_with("```") {
            let mut body = Vec::new();
            for inner in lines.by_ref() {
                if inner.trim_start().starts_with("```") {
                    if !body.is_empty() {
                        return Some(body.join("\n"));
                    }
                    break;
                }
                body.push(inner);
            }
        }
    }
    None
}

fn copy_to_clipboard(text: &str) -> bool {
    let tools: [(&str, &[&str]); 3] = [
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for (cmd, args) in tools {
        if let Ok(mut child) = Command::new(cmd)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}
