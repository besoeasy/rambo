mod actions;
mod commands;
mod components;
mod diff;
mod next_steps;
mod files;
mod gates;
mod highlight;
mod icons;
mod model_picker;
mod palette;
mod panes;
mod project;
mod render;
mod terminal;
mod theme;
mod workspace;

use gates::{InstallGateTool, InstallPrompt, PermissionPrompt, PermissionTool, QuestionPrompt, QuestionTool};
use gpui::{App, AppContext, Bounds, Context, FocusHandle, KeyBinding, Window, WindowBounds, WindowOptions, px, rgba, rgb, size};
use palette::{CloseOverlay, OpenFilesPalette, OpenPalette, SwitchChanges, SwitchChat, SwitchFiles, SwitchSettings, SwitchSystem, SwitchTerminal, SwitchTools};
use gpui_platform::application;
use rambo_agent::{Agent, AgentEvent, Tool};
use rambo_ai::{OpenAiProvider, Provider, Usage};
use rambo_host::permissions::PermissionRule;
use rambo_host::config::ProviderConfig;
use rambo_host::{Host, Paths, TrustStore, default_project, ensure_project, snapshots::SnapshotStore};
use project::open_or_create_session;
use rambo_session::{Session, list_sessions, session_dir};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::time::Instant;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use terminal::{PtySession, TermSelection, VtRow, plain_text, snapshot_rows_sel, spawn_shell};
use actions::{list_project_files, transcript_from_session};
use tokio::sync::mpsc;

pub fn rt() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

/// Top-level pages (Variant C shell). One page fills the window at a
/// time; the Chat page additionally carries the Review split pane.
/// Files and the editor share the Files page (tree + editor split).
#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Chat,
    Files,
    Terminal,
    Changes,
    System,
    Tools,
    Settings,
}

/// What Enter does while a run is in flight (composer pill toggles):
/// Steer injects after the current turn; Queue waits until the run
/// finishes, then starts the next turn (follow-up semantics).
#[derive(Clone, Copy, PartialEq)]
pub enum SendMode {
    Steer,
    Queue,
}

/// Single-agent workflow mode (no subagents).
#[derive(Clone, Copy, PartialEq)]
pub enum WorkMode {
    Build,
    Review,
    Debug,
}

impl WorkMode {
    pub fn label(self) -> &'static str {
        match self { WorkMode::Build => "Build", WorkMode::Review => "Review", WorkMode::Debug => "Debug" }
    }
    pub fn instruction(self) -> &'static str {
        match self {
            WorkMode::Build => "Mode: BUILD. Implement changes directly, verify them, and keep edits minimal and correct.",
            WorkMode::Review => "Mode: REVIEW. Prioritize finding bugs, regressions, risks, and missing tests. Do not make code changes unless the user asked; be concrete and evidence-based.",
            WorkMode::Debug => "Mode: DEBUG. Reproduce the issue, isolate root cause, apply the smallest fix, and verify with tests/logs/commands.",
        }
    }
    pub fn next(self) -> Self {
        match self { WorkMode::Build => WorkMode::Review, WorkMode::Review => WorkMode::Debug, WorkMode::Debug => WorkMode::Build }
    }
}

/// Right-hand pane tabs on the Chat page.
#[derive(Clone, Copy, PartialEq)]
pub enum ReviewTab {
    Review,
    Terminal,
    Thinking,
}

#[derive(Clone, Debug)]
pub struct NextStep {
    pub label: String,
    pub prompt: String,
    pub rationale: String,
}

#[derive(Clone, PartialEq)]
pub enum Item {
    User(String),
    Assistant { text: String, streaming: bool },
    /// Reasoning trace, minimised in the transcript; click opens the
    /// Thinking tab in the side pane with the full text.
    Thinking { text: String, done: bool },
    Tool { id: String, name: String, args: String, output: String, running: bool, error: bool },
    Info(String),
}

/// Editable provider row on the Settings page.
#[derive(Clone, Copy, PartialEq)]
pub enum ProviderField {
    Name,
    BaseUrl,
    ApiKey,
    Model,
    Priority,
}

pub struct ProviderDraft {
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub priority: String,
    pub enabled: bool,
    pub name_focus: FocusHandle,
    pub base_focus: FocusHandle,
    pub api_key_focus: FocusHandle,
    pub model_focus: FocusHandle,
    pub priority_focus: FocusHandle,
    pub name_cursor: usize,
    pub base_cursor: usize,
    pub api_key_cursor: usize,
    pub model_cursor: usize,
    pub priority_cursor: usize,
}

impl ProviderDraft {
    pub fn from_config(c: &ProviderConfig, cx: &mut Context<RamboApp>) -> Self {
        let priority = c.effective_priority().to_string();
        let base_url = c.base_url.clone();
        let model = c.model.clone();
        let api_key = c.api_key.clone().unwrap_or_default();
        Self {
            name: c.name.clone(),
            base_url,
            api_key,
            model,
            priority,
            enabled: c.enabled,
            name_focus: cx.focus_handle(),
            base_focus: cx.focus_handle(),
            api_key_focus: cx.focus_handle(),
            model_focus: cx.focus_handle(),
            priority_focus: cx.focus_handle(),
            name_cursor: c.name.len(),
            base_cursor: c.base_url.len(),
            api_key_cursor: c.api_key.as_ref().map(|k| k.len()).unwrap_or(0),
            model_cursor: c.model.len(),
            priority_cursor: priority_len(c.effective_priority()),
        }
    }

    pub fn blank(priority: u8, cx: &mut Context<RamboApp>) -> Self {
        let priority = priority.clamp(1, 100).to_string();
        Self {
            name: String::new(),
            base_url: String::new(),
            api_key: String::new(),
            model: String::new(),
            priority_cursor: priority.len(),
            priority,
            enabled: true,
            name_focus: cx.focus_handle(),
            base_focus: cx.focus_handle(),
            api_key_focus: cx.focus_handle(),
            model_focus: cx.focus_handle(),
            priority_focus: cx.focus_handle(),
            name_cursor: 0,
            base_cursor: 0,
            api_key_cursor: 0,
            model_cursor: 0,
        }
    }

    pub fn focus_handle(&self, field: ProviderField) -> FocusHandle {
        match field {
            ProviderField::Name => self.name_focus.clone(),
            ProviderField::BaseUrl => self.base_focus.clone(),
            ProviderField::ApiKey => self.api_key_focus.clone(),
            ProviderField::Model => self.model_focus.clone(),
            ProviderField::Priority => self.priority_focus.clone(),
        }
    }

    pub fn text_cursor_mut(&mut self, field: ProviderField) -> (&mut String, &mut usize) {
        match field {
            ProviderField::Name => (&mut self.name, &mut self.name_cursor),
            ProviderField::BaseUrl => (&mut self.base_url, &mut self.base_cursor),
            ProviderField::ApiKey => (&mut self.api_key, &mut self.api_key_cursor),
            ProviderField::Model => (&mut self.model, &mut self.model_cursor),
            ProviderField::Priority => (&mut self.priority, &mut self.priority_cursor),
        }
    }

    pub fn text(&self, field: ProviderField) -> &str {
        match field {
            ProviderField::Name => &self.name,
            ProviderField::BaseUrl => &self.base_url,
            ProviderField::ApiKey => &self.api_key,
            ProviderField::Model => &self.model,
            ProviderField::Priority => &self.priority,
        }
    }
}

fn priority_len(p: u8) -> usize {
    p.to_string().len()
}

pub struct RamboApp {
    pub host: Host,
    pub tools: Vec<Arc<dyn Tool>>,
    pub project: PathBuf,
    pub project_input: String,
    pub project_focus: FocusHandle,
    pub model_input: String,
    pub base_input: String,
    pub key_input: String,
    pub model_focus: FocusHandle,
    pub base_focus: FocusHandle,
    pub key_focus: FocusHandle,
    // Byte-offset cursors for each text input (see actions::apply_edit).
    pub project_cursor: usize,
    pub model_cursor: usize,
    pub base_cursor: usize,
    pub key_cursor: usize,
    pub provider_drafts: Vec<ProviderDraft>,
    pub editor_cursor: usize,
    pub session: Session,
    pub sessions: Vec<PathBuf>,
    pub session_titles: std::collections::HashMap<PathBuf, String>,
    pub transcript: Vec<Item>,
    pub chat_state: gpui::Entity<gpui_component::input::TextareaState>,
    pub chat_scroll: gpui::ScrollHandle,
    pub window_handle: gpui::AnyWindowHandle,
    pub editor_content: String,
    pub editor_path: Option<PathBuf>,
    pub editor_dirty: bool,
    pub editor_focus: FocusHandle,
    pub show_new_file: bool,
    pub new_file_input: String,
    pub new_file_cursor: usize,
    pub new_file_focus: FocusHandle,
    pub files: Vec<String>,
    pub page: Page,
    /// Chat-page right split pane (Review/Terminal), collapsible.
    pub review_open: bool,
    pub review_tab: ReviewTab,
    /// Transcript index of the thinking item shown in the Thinking tab.
    pub thinking_selected: Option<usize>,
    /// Sessions-by-project picker visibility (chat header).
    pub show_sessions: bool,
    /// Expanded tool-call card ids in the transcript.
    pub expanded_tools: HashSet<String>,
    pub collapsed_dirs: HashSet<String>,
    pub terminal: Option<PtySession>,
    pub vt_rows: Vec<VtRow>,
    pub term_size: Option<(usize, usize)>,
    /// Measured monospace cell (width, height) and mouse selection.
    pub term_metrics: (f32, f32),
    pub term_sel: Option<TermSelection>,
    pub terminal_text: String,
    pub terminal_input: String,
    pub terminal_focus: FocusHandle,
    pub running: bool,
    pub pending_permissions: VecDeque<PermissionPrompt>,
    pub install_queue: VecDeque<InstallPrompt>,
    pub changes_text: String,
    pub status: String,
    pub current_prompt: Option<String>,
    pub edited: bool,
    pub snapshots: SnapshotStore,
    pub snapshot_count: usize,
    pub steer_tx: Option<mpsc::UnboundedSender<String>>,
    pub follow_tx: Option<mpsc::UnboundedSender<String>>,
    /// Handle of the running agent task so the Stop button can abort it.
    pub run_handle: Option<tokio::task::JoinHandle<()>>,
    pub send_mode: SendMode,
    pub work_mode: WorkMode,
    pub show_prompt: bool,
    pub show_palette: bool,
    pub palette_query: String,
    pub palette_cursor: usize,
    pub palette_sel: usize,
    pub palette_files_only: bool,
    pub palette_focus: FocusHandle,
    pub models: Vec<String>,
    pub models_loading: bool,
    pub models_error: Option<String>,
    pub show_models: bool,
    pub model_query: String,
    pub model_picker_cursor: usize,
    pub model_sel: usize,
    pub model_picker_focus: FocusHandle,
    pub rules: Arc<Mutex<Vec<PermissionRule>>>,
    pub auto_approve: Arc<AtomicBool>,
    pub perm_tx: mpsc::UnboundedSender<PermissionPrompt>,
    pub inst_tx: mpsc::UnboundedSender<InstallPrompt>,
    pub question_tx: mpsc::UnboundedSender<QuestionPrompt>,
    pub question_queue: VecDeque<QuestionPrompt>,
    pub question_input: String,
    pub question_cursor: usize,
    pub question_focus: FocusHandle,
    pub trust_banner_dismissed: bool,
    pub usage_total: Usage,
    /// Prompt tokens of the most recent model request (context size),
    /// as opposed to usage_total which sums billed tokens over all turns.
    pub last_input_tokens: u64,
    pub next_steps: Vec<NextStep>,
    pub completed_next_steps: HashSet<String>,
    pub run_started_at: Option<Instant>,
    pub run_first_token_at: Option<Instant>,
    pub run_output_chars: usize,
    pub run_output_tokens_seen: u64,
    pub last_tok_per_sec: f32,
    pub last_ttft_ms: u64,
    pub provider_speed: std::collections::HashMap<String, (f32, u64)>,
}

impl RamboApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        host: Host,
        project: PathBuf,
    ) -> Self {
        let editor_focus = cx.focus_handle();
        let terminal_focus = cx.focus_handle();
        let project_focus = cx.focus_handle();
        let model_focus = cx.focus_handle();
        let base_focus = cx.focus_handle();
        let key_focus = cx.focus_handle();
        let new_file_focus = cx.focus_handle();
        let palette_focus = cx.focus_handle();
        let model_picker_focus = cx.focus_handle();
        let question_focus = cx.focus_handle();

        let rules = Arc::new(Mutex::new(host.settings.permissions.clone()));
        let auto_approve = Arc::new(AtomicBool::new(host.settings.auto_approve));
        let (perm_tx, mut perm_rx) = mpsc::unbounded_channel::<PermissionPrompt>();
        let (inst_tx, mut inst_rx) = mpsc::unbounded_channel::<InstallPrompt>();
        let (question_tx, mut question_rx) = mpsc::unbounded_channel::<QuestionPrompt>();
        let tools: Vec<Arc<dyn Tool>> = build_tools(
            &host,
            rules.clone(),
            auto_approve.clone(),
            perm_tx.clone(),
            inst_tx.clone(),
            question_tx.clone(),
        );

        // Session always lives under this project (see project.rs).
        let session = open_or_create_session(&project, &host.paths.root);
        // Auto-clean old sessions on launch too (bucket kept <= SESSION_KEEP).
        let bucket = session_dir(&host.paths.root, &project);
        let _ = rambo_session::prune_sessions_in_dir(
            &bucket,
            rambo_session::SESSION_KEEP,
            session.path.as_deref(),
        );
        let sessions = list_sessions(&host.paths.root, &project);
        let transcript = transcript_from_session(&session);
        let (usage_total, last_input_tokens) = actions::usage_totals(&session);

        let terminal = match spawn_shell(&project) {
            Ok(t) => Some(t),
            Err(_) => None,
        };
        let files = list_project_files(&project);
        let snapshots = SnapshotStore::new(&host.paths.root, &project);
        let snapshot_count = snapshots.list().len();

        let key_input = host.settings.api_key.clone().unwrap_or_default();
        let model_input = host.settings.model.clone();
        let base_input = host.settings.base_url.clone();
        let project_cursor = project.to_string_lossy().len();
        let page = match std::env::var("RAMBO_START_PAGE").ok().as_deref() {
            Some("files") => Page::Files,
            Some("terminal") => Page::Terminal,
            Some("changes") => Page::Changes,
            Some("system") => Page::System,
            Some("tools") => Page::Tools,
            Some("settings") => Page::Settings,
            _ => Page::Chat,
        };
        let chat_state = cx.new(|cx| {
            gpui_component::input::TextareaState::new(window, cx)
                .placeholder("Ask Rambo to do anything…")
                .submit_on_enter(true)
                .auto_grow(1, 6)
        });
        let window_handle = window.window_handle();
        let model_cursor = model_input.len();
        let base_cursor = base_input.len();
        let key_cursor = key_input.len();
        let provider_drafts: Vec<ProviderDraft> = host
            .settings
            .providers
            .iter()
            .map(|p| ProviderDraft::from_config(p, cx))
            .collect();
        let mut app = Self {
            host,
            tools,
            project: project.clone(),
            project_input: project.to_string_lossy().to_string(),
            project_focus,
            model_input,
            base_input,
            key_input,
            model_focus,
            base_focus,
            key_focus,
            project_cursor,
            model_cursor,
            base_cursor,
            key_cursor,
            provider_drafts,
            editor_cursor: 0,
            session,
            sessions,
            session_titles: std::collections::HashMap::new(),
            transcript,
            chat_state,
            chat_scroll: gpui::ScrollHandle::new(),
            window_handle,
            editor_content: String::new(),
            editor_path: None,
            editor_dirty: false,
            editor_focus,
            show_new_file: false,
            new_file_input: String::new(),
            new_file_cursor: 0,
            new_file_focus,
            files,
            page,
            review_open: true,
            review_tab: ReviewTab::Review,
            thinking_selected: None,
            show_sessions: false,
            expanded_tools: HashSet::new(),
            collapsed_dirs: HashSet::new(),
            terminal,
            vt_rows: Vec::new(),
            term_size: None,
            term_metrics: (7.8, 18.),
            term_sel: None,
            terminal_text: String::new(),
            terminal_input: String::new(),
            terminal_focus,
            running: false,
            pending_permissions: VecDeque::new(),
            install_queue: VecDeque::new(),
            changes_text: String::new(),
            status: "Ready".into(),
            current_prompt: None,
            edited: false,
            snapshots,
            snapshot_count,
            steer_tx: None,
            follow_tx: None,
            run_handle: None,
            send_mode: SendMode::Steer,
            work_mode: WorkMode::Build,
            show_prompt: false,
            show_palette: false,
            palette_query: String::new(),
            palette_cursor: 0,
            palette_sel: 0,
            palette_files_only: false,
            palette_focus,
            models: Vec::new(),
            models_loading: false,
            models_error: None,
            show_models: false,
            model_query: String::new(),
            model_picker_cursor: 0,
            model_sel: 0,
            model_picker_focus,
            rules,
            auto_approve,
            perm_tx,
            inst_tx,
            question_tx,
            question_queue: VecDeque::new(),
            question_input: String::new(),
            question_cursor: 0,
            question_focus,
            trust_banner_dismissed: false,
            usage_total,
            last_input_tokens,
            next_steps: Vec::new(),
            completed_next_steps: HashSet::new(),
            run_started_at: None,
            run_first_token_at: None,
            run_output_chars: 0,
            run_output_tokens_seen: 0,
            last_tok_per_sec: 0.0,
            last_ttft_ms: 0,
            provider_speed: std::collections::HashMap::new(),
        };
        if let Ok(rel) = std::env::var("RAMBO_OPEN_FILE") {
            if !rel.trim().is_empty() {
                app.open_file(rel.trim(), cx);
            }
        }
        app.chat_scroll.scroll_to_bottom();
        app.load_cached_models();
        match app.page {
            Page::Terminal => window.focus(&app.terminal_focus, cx),
            Page::Files => window.focus(&app.editor_focus, cx),
            _ => {
                use gpui::Focusable as _;
                let h = app.chat_state.read(cx).focus_handle(cx).clone();
                window.focus(&h, cx);
            }
        }
        cx.subscribe(
            &app.chat_state,
            |this, _state, ev: &gpui_component::input::InputEvent, cx| {
                if let gpui_component::input::InputEvent::PressEnter { shift: false, .. } = ev {
                    this.send_prompt(cx);
                }
            },
        )
        .detach();

        // Permission prompt watcher.
        cx.spawn(async move |this, cx| {
            while let Some(p) = perm_rx.recv().await {
                let _ = this.update(cx, |app, cx| {
                    app.pending_permissions.push_back(p);
                    cx.notify();
                });
            }
        })
        .detach();
        // Install prompt watcher.
        cx.spawn(async move |this, cx| {
            while let Some(p) = inst_rx.recv().await {
                let _ = this.update(cx, |app, cx| {
                    app.install_queue.push_back(p);
                    app.status = "Waiting for you to run the install command…".into();
                    cx.notify();
                });
            }
        })
        .detach();
        // Question tool watcher: show dialog, focus its input.
        cx.spawn(async move |this, cx| {
            while let Some(p) = question_rx.recv().await {
                let _ = this.update(cx, |app, cx| {
                    app.question_queue.push_back(p);
                    app.question_input.clear();
                    app.question_cursor = 0;
                    let fh = app.question_focus.clone();
                    let win = app.window_handle;
                    let _ = win.update(cx, |_view, window, app| {
                        window.focus(&fh, app);
                    });
                    cx.notify();
                });
            }
        })
        .detach();
        // Terminal grid poller: snapshots the VT grid of the *current*
        // shell each tick (reads through `app`, so project switches to a
        // fresh shell are picked up automatically).
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let _ = this.update(cx, |app, cx| {
                    if let Some(t) = &app.terminal {
                        let rows = snapshot_rows_sel(&t.vt, app.term_sel);
                        if app.vt_rows != rows {
                            app.terminal_text = plain_text(&rows);
                            app.vt_rows = rows;
                            cx.notify();
                        }
                    }
                });
            }
        })
        .detach();
        app.refresh_changes();
        app.refresh_session_titles();
        app
    }

    fn chat_at_bottom(&self) -> bool {
        let off = self.chat_scroll.offset().y;
        let max = self.chat_scroll.max_offset().y;
        // offset.y is 0 at top and -max at bottom.
        max + off <= gpui::px(48.)
    }

    fn update_live_speed(&mut self) {
        let Some(start) = self.run_first_token_at.or(self.run_started_at) else { return; };
        let secs = start.elapsed().as_secs_f32().max(0.2);
        let toks = (self.run_output_chars as f32 / 4.0).max(self.run_output_tokens_seen as f32);
        if toks > 0.0 {
            self.last_tok_per_sec = toks / secs;
        }
    }

    fn tick_stream_status(&mut self) {
        let speed = self.current_speed_label();
        self.status = if speed.is_empty() {
            format!("Working… · ctx {} · Σ{} in / {} out", self.last_input_tokens, self.usage_total.input_tokens, self.usage_total.output_tokens)
        } else {
            format!("Working… · {speed} · ctx {} · Σ{} in / {} out", self.last_input_tokens, self.usage_total.input_tokens, self.usage_total.output_tokens)
        };
    }

    fn finalize_speed(&mut self) {
        self.update_live_speed();
        let key = format!("{}|{}", self.host.settings.resolve_base_url(), self.host.settings.model);
        if self.last_tok_per_sec > 0.0 {
            self.provider_speed.insert(key, (self.last_tok_per_sec, self.last_ttft_ms));
        }
    }

    fn current_speed_label(&self) -> String {
        if self.last_tok_per_sec <= 0.0 {
            return String::new();
        }
        format!("{:.1} tok/s", self.last_tok_per_sec)
    }

    fn speed_rating_label(&self) -> String {
        let t = self.last_tok_per_sec;
        if t <= 0.0 {
            return String::new();
        }
        let rating = if t >= 60.0 {
            "fast"
        } else if t >= 25.0 {
            "good"
        } else if t >= 10.0 {
            "ok"
        } else {
            "slow"
        };
        format!(" ({rating})")
    }

    fn speed_rating_for(&self, tps: f32) -> &'static str {
        if tps >= 60.0 { "fast" } else if tps >= 25.0 { "good" } else if tps >= 10.0 { "ok" } else { "slow" }
    }

    fn clear_chat(&mut self, cx: &mut Context<Self>) {
        let state = self.chat_state.clone();
        let handle = self.window_handle;
        let _ = handle.update(cx, |_view, window, app| {
            state.update(app, |state, cx| state.set_value("", window, cx));
        });
    }

    pub fn send_prompt(&mut self, cx: &mut Context<Self>) {
        let raw = self.chat_state.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let mut prompt_text = raw.clone();
        if raw.starts_with('/') && !raw.contains('\n') {
            match self.handle_slash(&raw, cx) {
                commands::SlashOutcome::Handled => {
                    self.clear_chat(cx);
                    cx.notify();
                    return;
                }
                commands::SlashOutcome::Prompt(expanded) => {
                    prompt_text = expanded;
                }
            }
        }
        let agent_text = commands::expand_mentions(&self.project, &self.files, &prompt_text);
        if self.running {
            match self.send_mode {
                SendMode::Steer => {
                    if let Some(tx) = &self.steer_tx {
                        let _ = tx.send(agent_text.clone());
                        self.clear_chat(cx);
                        self.transcript.push(Item::Info(format!("Queued steering: {}", raw)));
                        self.chat_scroll.scroll_to_bottom();
                        self.status = "Steering queued…".into();
                    } else {
                        self.status = "Agent is busy (no steering channel)".into();
                    }
                }
                SendMode::Queue => {
                    if let Some(tx) = &self.follow_tx {
                        let _ = tx.send(agent_text.clone());
                        self.clear_chat(cx);
                        self.transcript.push(Item::Info(format!("Queued follow-up: {}", raw)));
                        self.chat_scroll.scroll_to_bottom();
                        self.status = "Follow-up queued…".into();
                    } else {
                        self.status = "Agent is busy (no follow-up channel)".into();
                    }
                }
            }
            cx.notify();
            return;
        }
        self.clear_chat(cx);
        self.start_agent_run(raw, agent_text, cx);
    }

    /// Send an explicit prompt (used by next-step buttons).
    pub(crate) fn send_prompt_text(&mut self, text: String, cx: &mut Context<Self>) {
        let raw = text.trim().to_string();
        if raw.is_empty() || self.running {
            if self.running {
                self.status = "Agent is busy — wait or stop the run first".into();
                cx.notify();
            }
            return;
        }
        let agent_text = commands::expand_mentions(&self.project, &self.files, &raw);
        self.start_agent_run(raw, agent_text, cx);
    }

    fn start_agent_run(&mut self, display_text: String, agent_text: String, cx: &mut Context<Self>) {
        let _ = self.snapshots.snapshot("turn");
        self.snapshot_count = self.snapshots.list().len();
        self.clear_next_steps();
        self.transcript.push(Item::User(display_text.clone()));
        if let Some(p) = self.session.path.clone() {
            let title = display_text.trim().lines().next().unwrap_or("").trim().chars().take(64).collect::<String>();
            if !title.is_empty() && title != "/new" && title != "/clear" {
                self.session_titles.entry(p).or_insert(title);
            }
        }
        self.chat_scroll.scroll_to_bottom();
        self.running = true;
        self.edited = false;
        self.current_prompt = Some(agent_text.clone());
        self.run_started_at = Some(Instant::now());
        self.run_first_token_at = None;
        self.run_output_chars = 0;
        self.run_output_tokens_seen = 0;
        self.status = "Working…".into();

        let chain = self.host.settings.provider_chain(&self.host.paths);
        let entries: Vec<rambo_ai::ChainEntry> = chain
            .into_iter()
            .map(|p| rambo_ai::ChainEntry {
                name: p.name,
                model: p.model,
                provider: Arc::new(OpenAiProvider::new(p.base_url, p.api_key)) as Arc<dyn Provider>,
            })
            .collect();
        let model = entries
            .first()
            .map(|e| e.model.clone())
            .unwrap_or_else(|| self.host.settings.model.clone());
        let provider = Arc::new(rambo_ai::FallbackProvider::new(entries)) as Arc<dyn Provider>;
        let prompt = format!("{}\n\n## Active mode\n{}\n", self.host.system_prompt(), self.work_mode.instruction());
        let tools = self.tools.clone();
        let ctx = self.host.ctx.clone();
        let seed = self.session.context_messages();
        let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
        let (steer_tx, steer_rx) = mpsc::unbounded_channel::<String>();
        self.steer_tx = Some(steer_tx);
        let (follow_tx, follow_rx) = mpsc::unbounded_channel::<String>();
        self.follow_tx = Some(follow_tx);

        let verify_project = self.project.clone();
        let handle = rt().spawn(async move {
            let mut agent = Agent::new(provider, model, prompt).with_tools(tools);
            agent.messages = seed;
            agent.verify = Some(Arc::new(rambo_host::verify::ProjectVerify::new(verify_project)));
            let _ = agent.run_with_steering_and_followup(&agent_text, &ctx, Some(&tx), Some(steer_rx), Some(follow_rx)).await;
        });
        self.run_handle = Some(handle);

        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                let _ = this.update(cx, |app, cx| {
                    app.on_agent_event(ev, cx);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Stop the running agent: abort its task, settle the transcript
    /// (partial reply persisted, spinner/tool rows closed), clear queues.
    pub fn stop_run(&mut self, cx: &mut Context<Self>) {
        if !self.running {
            return;
        }
        if let Some(h) = self.run_handle.take() {
            h.abort();
        }
        self.running = false;
        self.steer_tx = None;
        self.follow_tx = None;
        self.current_prompt = None;
        self.finish_thinking();
        let mut partial: Option<String> = None;
        for item in self.transcript.iter_mut() {
            match item {
                Item::Assistant { text, streaming } => {
                    if *streaming {
                        *streaming = false;
                        if !text.trim().is_empty() {
                            partial = Some(text.clone());
                        }
                    }
                }
                Item::Tool { running, .. } => *running = false,
                _ => {}
            }
        }
        // Persist the in-flight assistant text (the normal Message event
        // only arrives at turn end, which the abort skipped).
        if let Some(text) = partial {
            let _ = self.session.append_message(rambo_ai::Message::Assistant {
                content: text,
                tool_calls: vec![],
            });
        }
        self.finalize_speed();
        let speed = self.current_speed_label();
        self.status = if speed.is_empty() { "Stopped".into() } else { format!("Stopped · {speed}") };
        cx.notify();
    }

    /// Close the currently-streaming thinking item (if any) and persist
    /// its trace as a Custom session entry (replayed in the transcript,
    /// ignored by model context building).
    fn finish_thinking(&mut self) {
        let finished = match self.transcript.last_mut() {
            Some(Item::Thinking { text, done }) if !*done => {
                *done = true;
                Some(text.clone())
            }
            _ => None,
        };
        if let Some(text) = finished {
            let _ = self.session.append(rambo_session::EntryKind::Custom {
                custom_type: "thinking".into(),
                data: serde_json::json!({ "text": text }),
            });
        }
    }

    fn on_agent_event(&mut self, ev: AgentEvent, _cx: &mut Context<Self>) {
        let stick_to_bottom = self.chat_at_bottom();
        match ev {
            AgentEvent::TextDelta(d) => {
                self.finish_thinking();
                if self.run_first_token_at.is_none() {
                    self.run_first_token_at = Some(Instant::now());
                    if let Some(start) = self.run_started_at {
                        self.last_ttft_ms = start.elapsed().as_millis() as u64;
                    }
                }
                self.run_output_chars += d.len();
                self.update_live_speed();
                self.tick_stream_status();
                if let Some(Item::Assistant { text, streaming }) = self.transcript.last_mut() {
                    if *streaming {
                        text.push_str(&d);
                        return;
                    }
                }
                self.transcript.push(Item::Assistant { text: d, streaming: true });
            }
            AgentEvent::ThinkingDelta(d) => {
                let continues = matches!(self.transcript.last(), Some(Item::Thinking { done: false, .. }));
                if continues {
                    if let Some(Item::Thinking { text, .. }) = self.transcript.last_mut() {
                        text.push_str(&d);
                    }
                } else {
                    self.transcript.push(Item::Thinking { text: d, done: false });
                }
                if self.review_tab == ReviewTab::Thinking && self.thinking_selected.is_none() {
                    self.thinking_selected = Some(self.transcript.len() - 1);
                }
            }
            AgentEvent::ToolStart { id, name, arguments } => {
                self.finish_thinking();
                if let Some(Item::Assistant { streaming, .. }) = self.transcript.last_mut() {
                    *streaming = false;
                }
                if matches!(name.as_str(), "write" | "edit") {
                    self.edited = true;
                }
                self.transcript.push(Item::Tool {
                    id,
                    name,
                    args: arguments.to_string(),
                    output: String::new(),
                    running: true,
                    error: false,
                });
            }
            AgentEvent::ToolEnd { id, content, is_error, .. } => {
                for item in self.transcript.iter_mut().rev() {
                    if let Item::Tool { id: tid, output, running, error, .. } = item {
                        if *tid == id {
                            *output = content;
                            *running = false;
                            *error = is_error;
                            break;
                        }
                    }
                }
                self.refresh_files();
                self.refresh_changes();
            }
            AgentEvent::InstallRequested { .. } => {}
            AgentEvent::TurnEnd { usage } => {
                self.last_input_tokens = usage.input_tokens;
                self.usage_total.input_tokens += usage.input_tokens;
                self.usage_total.output_tokens += usage.output_tokens;
                self.run_output_tokens_seen += usage.output_tokens;
                // Persist per-turn usage so totals survive restarts and
                // project/session switches (replayed by usage_totals).
                let _ = self.session.append(rambo_session::EntryKind::Usage {
                    kind: "turn".into(),
                    provider: String::new(),
                    model: self.host.settings.model.clone(),
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                });
                let speed = self.current_speed_label();
                self.status = if speed.is_empty() {
                    format!(
                        "Working… · ctx {} · Σ{} in / {} out",
                        self.last_input_tokens,
                        self.usage_total.input_tokens, self.usage_total.output_tokens
                    )
                } else {
                    format!(
                        "Working… · {} · ctx {} · Σ{} in / {} out",
                        speed,
                        self.last_input_tokens,
                        self.usage_total.input_tokens, self.usage_total.output_tokens
                    )
                };
            }
            AgentEvent::Message(msg) => {
                match &msg {
                    rambo_ai::Message::User { content } => {
                        // Initial prompt already shown/persisted by send; steered prompts come here.
                        if self.current_prompt.as_deref() != Some(content.as_str()) {
                            self.transcript.push(Item::User(content.clone()));
                        }
                    }
                    _ => {}
                }
                let _ = self.session.append_message(msg);
            }
            AgentEvent::Compacted { before_tokens, after_tokens } => {
                self.transcript.push(Item::Info(format!(
                    "Context compacted: ~{before_tokens} → ~{after_tokens} tokens (old tool output elided)."
                )));
            }
            AgentEvent::ProviderFallback { from, to, error } => {
                self.transcript.push(Item::Info(format!(
                    "Provider fallback: {from} failed ({}) → {to}",
                    crate::theme::truncate(&error, 120)
                )));
            }
            AgentEvent::VerifyFailed(report) => {
                self.transcript.push(Item::Info(format!(
                    "Verify failed — asking agent to fix:
{}",
                    report.chars().take(1200).collect::<String>()
                )));
                self.status = "Verification failed; agent fixing…".into();
            }
            AgentEvent::Done { final_text: _ } => {
                self.finish_thinking();
                if let Some(Item::Assistant { streaming, .. }) = self.transcript.last_mut() {
                    *streaming = false;
                }
                self.running = false;
                self.steer_tx = None;
                self.follow_tx = None;
                self.run_handle = None;
                self.current_prompt = None;
                self.refresh_files();
                self.refresh_changes();
                self.finalize_speed();
                let speed = self.current_speed_label();
                let rating = self.speed_rating_label();
                self.status = if speed.is_empty() {
                    format!(
                        "Done · ctx {} · Σ{} in / {} out",
                        self.last_input_tokens,
                        self.usage_total.input_tokens, self.usage_total.output_tokens
                    )
                } else {
                    format!(
                        "Done · {speed}{rating} · ctx {} · Σ{} in / {} out",
                        self.last_input_tokens,
                        self.usage_total.input_tokens, self.usage_total.output_tokens
                    )
                };
                self.generate_next_steps();
            }
            AgentEvent::Error(e) => {
                self.finish_thinking();
                self.transcript.push(Item::Info(format!("Error: {e}")));
                self.running = false;
                self.steer_tx = None;
                self.follow_tx = None;
                self.run_handle = None;
                self.status = "Error".into();
            }
        }
        if stick_to_bottom {
            self.chat_scroll.scroll_to_bottom();
        }
    }
}

/// Wrap host tools with permission/install gates and append the
/// `question` dialog tool. Re-run when host tools change (trust/project).
pub(crate) fn build_tools(
    host: &Host,
    rules: Arc<Mutex<Vec<PermissionRule>>>,
    auto_approve: Arc<AtomicBool>,
    perm_tx: mpsc::UnboundedSender<PermissionPrompt>,
    inst_tx: mpsc::UnboundedSender<InstallPrompt>,
    question_tx: mpsc::UnboundedSender<QuestionPrompt>,
) -> Vec<Arc<dyn Tool>> {
    let mut out: Vec<Arc<dyn Tool>> = host
        .tools
        .iter()
        .map(|t| {
            if t.def().name == "install_tool" {
                Arc::new(InstallGateTool { inner: t.clone(), tx: inst_tx.clone() }) as Arc<dyn Tool>
            } else {
                Arc::new(PermissionTool {
                    inner: t.clone(),
                    rules: rules.clone(),
                    auto_approve: auto_approve.clone(),
                    tx: perm_tx.clone(),
                }) as Arc<dyn Tool>
            }
        })
        .collect();
    out.push(Arc::new(QuestionTool { tx: question_tx }));
    out
}

fn main() {
    let project_arg = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    let paths = Paths::default();
    // Default project: CLI arg wins, then settings (default /tmp/rambo).
    let project = project_arg.map(PathBuf::from).unwrap_or_else(|| {
        let saved = rambo_host::Settings::load(&paths).default_project;
        if saved.trim().is_empty() {
            default_project()
        } else {
            PathBuf::from(saved)
        }
    });
    // Created if missing, so a first session always has its project.
    let project = ensure_project(&project).unwrap_or_else(|_| {
        let _ = std::fs::create_dir_all(&project);
        project
    });
    // Project .rambo resources load only when the project is trusted;
    // an untrusted project shows the trust banner in Chat instead.
    let trusted = TrustStore::load(&paths).is_trusted(&project);
    let host = rt().block_on(Host::load(paths, &project, trusted));
    let mut host_slot = Some(host);
    let project_for_closure = project.clone();

    application().run(move |cx: &mut App| {
        let _ = cx.text_system().add_fonts(vec![
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Geist.ttf")),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono.ttf")),
        ]);
        gpui_component::init(cx);
        // Match our dark palette and density so component inputs, menus and
        // markdown render inside the app rather than a stock light theme.
        gpui_component::theme::Theme::change(gpui_component::theme::ThemeMode::Dark, None, cx);
        gpui_component::theme::Theme::update(cx, |t| {
            t.font_family = theme::SANS.into();
            t.mono_font_family = theme::MONO.into();
            t.font_size = px(14.);
            t.mono_font_size = px(13.);
            t.radius = px(9.);
            t.radius_lg = px(12.);
            let c = &mut t.colors;
            c.background = rgb(theme::BG).into();
            c.foreground = rgb(theme::TEXT).into();
            c.border = rgb(theme::BORDER).into();
            c.input = rgb(theme::BORDER).into();
            c.muted = rgb(theme::PANEL2).into();
            c.muted_foreground = rgb(theme::MUTED).into();
            c.accent = rgb(theme::HOVER).into();
            c.accent_foreground = rgb(theme::TEXT).into();
            c.primary = rgb(theme::ACCENT).into();
            c.primary_foreground = rgb(theme::DARK).into();
            c.primary_hover = rgb(theme::ACCENT_HI).into();
            c.primary_active = rgb(theme::ACCENT).into();
            c.secondary = rgb(theme::PANEL2).into();
            c.secondary_foreground = rgb(theme::TEXT).into();
            c.secondary_hover = rgb(theme::HOVER).into();
            c.secondary_active = rgb(theme::HOVER).into();
            c.danger = rgb(theme::RED).into();
            c.danger_foreground = rgb(theme::DARK).into();
            c.success = rgb(theme::GREEN).into();
            c.warning = rgb(theme::YELLOW).into();
            c.info = rgb(theme::ACCENT).into();
            c.caret = rgb(theme::ACCENT).into();
            c.ring = rgba(0xda7c4799).into();
            c.link = rgb(theme::INFO).into();
            c.link_hover = rgb(0x6ba7b8).into();
            c.link_active = rgb(0x6ba7b8).into();
            c.selection = rgba(0xc8c6c52b).into();
            c.list = rgb(theme::PANEL).into();
            c.list_hover = rgb(theme::PANEL2).into();
            c.list_active = rgb(theme::PANEL2).into();
            c.list_active_border = rgb(theme::ACCENT).into();
            c.list_highlight_foreground = rgb(theme::ACCENT).into();
            c.popover = rgb(theme::PANEL).into();
            c.popover_foreground = rgb(theme::TEXT).into();
            c.scrollbar_thumb = rgb(theme::BORDER_HI).into();
            c.scrollbar_thumb_hover = rgb(theme::MUTED).into();
            c.table = rgb(theme::PANEL).into();
            c.table_head = rgb(theme::PANEL2).into();
            c.table_head_foreground = rgb(theme::TEXT).into();
            c.table_hover = rgb(theme::PANEL2).into();
        });
        cx.bind_keys([
            KeyBinding::new("ctrl-1", SwitchChat, None),
            KeyBinding::new("ctrl-2", SwitchFiles, None),
            KeyBinding::new("ctrl-3", SwitchTerminal, None),
            KeyBinding::new("ctrl-4", SwitchChanges, None),
            KeyBinding::new("ctrl-5", SwitchSystem, None),
            KeyBinding::new("ctrl-6", SwitchTools, None),
            KeyBinding::new("ctrl-7", SwitchSettings, None),
            KeyBinding::new("ctrl-k", OpenPalette, None),
            KeyBinding::new("ctrl-p", OpenFilesPalette, None),
            KeyBinding::new("escape", CloseOverlay, None),
        ]);
        let bounds = Bounds::centered(None, size(px(1460.), px(900.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                let host = host_slot.take().expect("host");
                let view = cx.new(|cx| RamboApp::new(window, cx, host, project_for_closure.clone()));
                cx.new(|cx| gpui_component::Root::new(view, window, cx))
            },
        )
        .detach();
        cx.activate(true);
    });
}
