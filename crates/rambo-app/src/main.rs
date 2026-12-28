mod actions;
mod gates;
mod render;
mod terminal;

use gates::{InstallGateTool, InstallPrompt, PermissionPrompt, PermissionTool};
use gpui::{App, AppContext, Bounds, Context, FocusHandle, Window, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use rambo_agent::{Agent, AgentEvent, Tool};
use rambo_ai::{OpenAiProvider, Provider, Usage};
use rambo_host::{Host, Paths, default_project, ensure_project, snapshots::SnapshotStore};
use rambo_session::{Session, list_sessions, session_dir};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use terminal::{PtySession, spawn_shell};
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

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Files,
    Editor,
    Terminal,
    Changes,
    System,
    Tools,
}

#[derive(Clone, PartialEq)]
pub enum Item {
    User(String),
    Assistant { text: String, streaming: bool },
    Tool { id: String, name: String, args: String, output: String, running: bool, error: bool },
    Info(String),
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
    pub session: Session,
    pub sessions: Vec<PathBuf>,
    pub transcript: Vec<Item>,
    pub chat_input: String,
    pub chat_focus: FocusHandle,
    pub editor_content: String,
    pub editor_path: Option<PathBuf>,
    pub editor_dirty: bool,
    pub editor_focus: FocusHandle,
    pub files: Vec<String>,
    pub panel: Panel,
    pub terminal: Option<PtySession>,
    pub terminal_output: Arc<Mutex<String>>,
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
    pub usage_total: Usage,
}

impl RamboApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        host: Host,
        project: PathBuf,
    ) -> Self {
        let chat_focus = cx.focus_handle();
        let editor_focus = cx.focus_handle();
        let terminal_focus = cx.focus_handle();
        let project_focus = cx.focus_handle();
        let model_focus = cx.focus_handle();
        let base_focus = cx.focus_handle();
        let key_focus = cx.focus_handle();

        let rules = host.settings.permissions.clone();
        let (perm_tx, mut perm_rx) = mpsc::unbounded_channel::<PermissionPrompt>();
        let (inst_tx, mut inst_rx) = mpsc::unbounded_channel::<InstallPrompt>();
        let tools: Vec<Arc<dyn Tool>> = host
            .tools
            .iter()
            .map(|t| {
                if t.def().name == "install_tool" {
                    Arc::new(InstallGateTool {
                        inner: t.clone(),
                        tx: inst_tx.clone(),
                    }) as Arc<dyn Tool>
                } else {
                    Arc::new(PermissionTool {
                        inner: t.clone(),
                        rules: rules.clone(),
                        tx: perm_tx.clone(),
                    }) as Arc<dyn Tool>
                }
            })
            .collect();

        let session_dir = session_dir(&host.paths.root, &project);
        let session = match list_sessions(&host.paths.root, &project).first() {
            Some(p) => Session::open(p).unwrap_or_else(|_| Session::create_in_memory(project.to_string_lossy().to_string())),
            None => Session::create(&session_dir, &project)
                .unwrap_or_else(|_| Session::create_in_memory(project.to_string_lossy().to_string())),
        };
        let sessions = list_sessions(&host.paths.root, &project);
        let transcript = transcript_from_session(&session);

        let (terminal, terminal_output) = match spawn_shell(&project) {
            Ok(t) => {
                let out = t.output.clone();
                (Some(t), out)
            }
            Err(_) => (None, Arc::new(Mutex::new(String::new()))),
        };
        let files = list_project_files(&project);
        let snapshots = SnapshotStore::new(&host.paths.root, &project);
        let snapshot_count = snapshots.list().len();

        let key_input = host.settings.api_key.clone().unwrap_or_default();
        let model_input = host.settings.model.clone();
        let base_input = host.settings.base_url.clone();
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
            session,
            sessions,
            transcript,
            chat_input: String::new(),
            chat_focus,
            editor_content: String::new(),
            editor_path: None,
            editor_dirty: false,
            editor_focus,
            files,
            panel: Panel::Files,
            terminal,
            terminal_output,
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
            usage_total: Usage::default(),
        };
        window.focus(&app.chat_focus, cx);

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
        // Terminal output poller.
        let out = app.terminal_output.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let text = out.lock().unwrap().clone();
                let _ = this.update(cx, |app, cx| {
                    if app.terminal_text != text {
                        app.terminal_text = text;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        app.refresh_changes();
        app
    }

    fn refresh_changes(&mut self) {
        self.snapshot_count = self.snapshots.list().len();
        let p = &self.project;
        let out = std::process::Command::new("git")
            .args(["-C", &p.to_string_lossy(), "status", "--short"])
            .output();
        let text = match out {
            Ok(o) if o.status.success() => {
                let mut s = String::from_utf8_lossy(&o.stdout).to_string();
                if s.trim().is_empty() {
                    s.push_str("(clean working tree)\n");
                }
                if let Ok(d) = std::process::Command::new("git")
                    .args(["-C", &p.to_string_lossy(), "diff", "--stat"])
                    .output()
                {
                    s.push_str(&String::from_utf8_lossy(&d.stdout));
                }
                s
            }
            _ => "Not a git repository.".into(),
        };
        self.changes_text = text;
    }

    pub fn refresh_inventory(&mut self) {
        self.host.rescan_inventory();
    }

    pub fn refresh_files(&mut self) {
        self.files = list_project_files(&self.project);
    }

    pub fn open_file(&mut self, rel: &str, cx: &mut Context<Self>) {
        let full = self.project.join(rel);
        let content = std::fs::read(&full)
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .unwrap_or_default();
        self.editor_content = content;
        self.editor_path = Some(full);
        self.editor_dirty = false;
        self.panel = Panel::Editor;
        self.status = format!("Opened {rel}");
        cx.notify();
    }

    pub fn save_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = &self.editor_path {
            match std::fs::write(path, &self.editor_content) {
                Ok(_) => {
                    self.editor_dirty = false;
                    self.status = format!("Saved {}", path.display());
                    self.refresh_files();
                    self.refresh_changes();
                }
                Err(e) => self.status = format!("Save failed: {e}"),
            }
        }
        cx.notify();
    }

    pub fn new_session(&mut self, cx: &mut Context<Self>) {
        let dir = session_dir(&self.host.paths.root, &self.project);
        if let Ok(s) = Session::create(&dir, &self.project) {
            self.session = s;
        }
        self.sessions = list_sessions(&self.host.paths.root, &self.project);
        self.transcript.clear();
        self.current_prompt = None;
        self.status = "New session".into();
        cx.notify();
    }

    pub fn open_session(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Ok(s) = Session::open(&path) {
            self.session = s;
            self.transcript = transcript_from_session(&self.session);
            self.status = format!("Opened {}", path.file_name().unwrap_or_default().to_string_lossy());
        }
        cx.notify();
    }

    pub fn open_project(&mut self, cx: &mut Context<Self>) {
        let raw = self.project_input.trim().to_string();
        if raw.is_empty() {
            return;
        }
        match ensure_project(std::path::Path::new(&raw)) {
            Ok(project) => {
                self.project = project.clone();
                self.project_input = project.to_string_lossy().to_string();
                self.host.ctx.cwd = project.clone();
                self.host.ctx.workspace = project.clone();
                self.host.rescan_inventory();
                self.host.skills = rambo_host::skills::load_skills(
                    &self.host.paths.root,
                    &project,
                    self.host.trust.is_trusted(&project),
                );
                let dir = session_dir(&self.host.paths.root, &project);
                self.session = Session::create(&dir, &project)
                    .unwrap_or_else(|_| Session::create_in_memory(project.to_string_lossy().to_string()));
                self.sessions = list_sessions(&self.host.paths.root, &project);
                self.transcript.clear();
                self.files = list_project_files(&project);
                self.snapshots = SnapshotStore::new(&self.host.paths.root, &project);
                self.snapshot_count = self.snapshots.list().len();
                if let Ok(t) = spawn_shell(&project) {
                    self.terminal_output = t.output.clone();
                    self.terminal = Some(t);
                }
                self.status = format!("Opened project {}", project.display());
            }
            Err(e) => self.status = format!("Open project failed: {e}"),
        }
        cx.notify();
    }

    pub fn send_prompt(&mut self, cx: &mut Context<Self>) {
        let text = self.chat_input.trim().to_string();
        if text.is_empty() {
            return;
        }
        if self.running {
            if let Some(tx) = &self.steer_tx {
                let _ = tx.send(text.clone());
                self.chat_input.clear();
                self.transcript.push(Item::Info(format!("Queued steering: {}", text)));
                self.status = "Steering queued…".into();
            } else {
                self.status = "Agent is busy (no steering channel)".into();
            }
            cx.notify();
            return;
        }
        let _ = self.snapshots.snapshot("turn");
        self.snapshot_count = self.snapshots.list().len();
        self.chat_input.clear();
        self.transcript.push(Item::User(text.clone()));
        self.running = true;
        self.edited = false;
        self.current_prompt = Some(text.clone());
        self.status = "Working…".into();

        let provider = Arc::new(OpenAiProvider::new(
            self.host.settings.resolve_base_url(),
            self.host.settings.resolve_api_key(&self.host.paths),
        )) as Arc<dyn Provider>;
        let model = self.host.settings.model.clone();
        let prompt = self.host.system_prompt();
        let tools = self.tools.clone();
        let ctx = self.host.ctx.clone();
        let seed = self.session.context_messages();
        let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
        let (steer_tx, steer_rx) = mpsc::unbounded_channel::<String>();
        self.steer_tx = Some(steer_tx);

        let verify_project = self.project.clone();
        rt().spawn(async move {
            let mut agent = Agent::new(provider, model, prompt).with_tools(tools);
            agent.messages = seed;
            agent.verify = Some(Arc::new(rambo_host::verify::ProjectVerify::new(verify_project)));
            let _ = agent.run_with_steering(&text, &ctx, Some(&tx), Some(steer_rx)).await;
        });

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

    fn on_agent_event(&mut self, ev: AgentEvent, _cx: &mut Context<Self>) {
        match ev {
            AgentEvent::TextDelta(d) => {
                if let Some(Item::Assistant { text, streaming }) = self.transcript.last_mut() {
                    if *streaming {
                        text.push_str(&d);
                        return;
                    }
                }
                self.transcript.push(Item::Assistant { text: d, streaming: true });
            }
            AgentEvent::ThinkingDelta(_) => {}
            AgentEvent::ToolStart { id, name, arguments } => {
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
                self.usage_total.input_tokens += usage.input_tokens;
                self.usage_total.output_tokens += usage.output_tokens;
                self.status = format!(
                    "Working… (tokens in {} / out {})",
                    self.usage_total.input_tokens, self.usage_total.output_tokens
                );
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
            AgentEvent::VerifyFailed(report) => {
                self.transcript.push(Item::Info(format!(
                    "Verify failed — asking agent to fix:
{}",
                    report.chars().take(1200).collect::<String>()
                )));
                self.status = "Verification failed; agent fixing…".into();
            }
            AgentEvent::Done { final_text: _ } => {
                if let Some(Item::Assistant { streaming, .. }) = self.transcript.last_mut() {
                    *streaming = false;
                }
                self.running = false;
                self.steer_tx = None;
                self.current_prompt = None;
                if self.edited {
                    self.transcript.push(Item::Info(
                        "Suggested next: verify with tests/build, split files over 500 lines, commit changes.".into(),
                    ));
                }
                self.refresh_files();
                self.refresh_changes();
                self.status = format!(
                    "Done · tokens in {} / out {}",
                    self.usage_total.input_tokens, self.usage_total.output_tokens
                );
            }
            AgentEvent::Error(e) => {
                self.transcript.push(Item::Info(format!("Error: {e}")));
                self.running = false;
                self.status = "Error".into();
            }
        }
    }
}

fn main() {
    let project_arg = std::env::args().nth(1).filter(|a| !a.starts_with('-'));
    let project = project_arg
        .map(PathBuf::from)
        .unwrap_or_else(default_project);
    let project = ensure_project(&project).unwrap_or_else(|_| {
        let _ = std::fs::create_dir_all(&project);
        project
    });
    let paths = Paths::default();
    let host = rt().block_on(Host::load(paths, &project, false));
    let mut host_slot = Some(host);
    let project_for_closure = project.clone();

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1460.), px(900.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                let host = host_slot.take().expect("host");
                cx.new(|cx| RamboApp::new(window, cx, host, project_for_closure.clone()))
            },
        )
        .detach();
        cx.activate(true);
    });
}
