//! Interactive Ratatui chat TUI with streaming transcript, slash-command
//! completion and inline permission prompts.

mod app;
mod commands;
mod ui;

use app::{App, AppAction, ConnectInfo, PermissionPrompt};
use crossterm::event::{Event, EventStream};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use rambo_agent::{Agent, AgentEvent, Tool, ToolContext, ToolResult};
use rambo_ai::Message;
use rambo_host::Host;
use rambo_host::config::ProviderConfig;
use rambo_host::permissions::{Decision, PermissionRule, classify_tool, decide};
use rambo_session::{Session, list_sessions, session_dir, title_of};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

pub async fn run(project: Option<PathBuf>, session_path: Option<PathBuf>, yes: bool) -> io::Result<()> {
    let project = super::resolve_project(project);
    let mut host = super::load_host(&project).await;
    let mut session = super::open_or_create_session(&project, &host.paths, session_path);
    let catalog = commands::build_commands(&host.prompts);
    let has_provider = host.settings.has_provider();
    let model = if has_provider {
        host.settings
            .provider_chain(&host.paths)
            .first()
            .map(|p| p.model.clone())
            .unwrap_or_else(|| host.settings.model.clone())
    } else {
        "no provider".into()
    };
    let mut app = App::new(
        project.display().to_string(),
        model,
        session_label(&session),
        catalog,
    );
    if !has_provider {
        app.push_system("No provider configured. Run /connect to connect a provider.".into());
        app.status = "No provider — /connect".into();
    }

    let (ask_tx, mut ask_rx) = mpsc::unbounded_channel::<PermissionPrompt>();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<Agent>();

    let mut agent = Some(make_tui_agent(&host, &project, yes, ask_tx.clone()));

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, crossterm::event::EnableMouseCapture)?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    let mut events = EventStream::new();
    let mut result: io::Result<()> = Ok(());

    loop {
        if let Err(e) = terminal.draw(|f| ui::draw(f, &mut app)) {
            result = Err(e);
            break;
        }
        if app.should_quit {
            break;
        }
        tokio::select! {
            maybe = events.next() => {
                match maybe {
                    Some(Ok(Event::Key(key))) => {
                        match app.handle_key(key) {
                            AppAction::Submit(text) => handle_submit(
                                text,
                                &mut app,
                                &mut agent,
                                &mut session,
                                &project,
                                &host,
                                &ask_tx,
                                &ev_tx,
                                &done_tx,
                                yes,
                            ),
                            AppAction::Connect(info) => handle_connect(
                                info,
                                &mut app,
                                &mut agent,
                                &mut host,
                                &project,
                                &ask_tx,
                                yes,
                            ),
                            AppAction::None | AppAction::Quit => {}
                        }
                    }
                    Some(Ok(Event::Paste(text))) => app.handle_paste(&text),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => { result = Err(e); break; }
                    None => break,
                }
            }
            Some(ev) = ev_rx.recv() => apply_agent_event(&mut app, ev),
            Some(req) = ask_rx.recv() => app.enqueue_permission(req),
            Some(done_agent) = done_rx.recv() => {
                while let Ok(ev) = ev_rx.try_recv() {
                    apply_agent_event(&mut app, ev);
                }
                if let Some(Message::Assistant { content, tool_calls }) = done_agent
                    .messages
                    .iter()
                    .rev()
                    .find(|m| matches!(m, Message::Assistant { .. }))
                    .cloned()
                {
                    let _ = session.append_message(Message::Assistant { content, tool_calls });
                }
                agent = Some(done_agent);
                app.busy = false;
                app.status = "Ready".into();
            }
        }
    }

    let _ = disable_raw_mode();
    let _ = execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        crossterm::event::DisableMouseCapture
    );
    let _ = terminal.show_cursor();
    result
}

fn session_label(session: &Session) -> String {
    session
        .path
        .as_ref()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("memory")
        .to_string()
}

#[allow(clippy::too_many_arguments)]
fn handle_submit(
    text: String,
    app: &mut App,
    agent: &mut Option<Agent>,
    session: &mut Session,
    project: &Path,
    host: &Host,
    ask_tx: &mpsc::UnboundedSender<PermissionPrompt>,
    ev_tx: &mpsc::UnboundedSender<AgentEvent>,
    done_tx: &mpsc::UnboundedSender<Agent>,
    yes: bool,
) {
    if let Some((name, args)) = commands::parse_slash(&text) {
        let Some(cmd) = commands::find(&app.commands, name).cloned() else {
            app.push_error(format!("Unknown command /{name} — type / for suggestions"));
            return;
        };
        match name {
            "exit" | "quit" => {
                app.should_quit = true;
                return;
            }
            "help" => {
                push_help(app);
                return;
            }
            "connect" => {
                if app.busy {
                    app.push_system("Wait for the current turn before connecting a provider.".into());
                    return;
                }
                let chain = host.settings.provider_chain(&host.paths);
                let top = chain.first();
                let base = top
                    .map(|p| p.base_url.clone())
                    .unwrap_or_else(|| host.settings.base_url.clone());
                let model = top
                    .map(|p| p.model.clone())
                    .unwrap_or_else(|| host.settings.model.clone());
                let key = top.and_then(|p| p.api_key.clone()).unwrap_or_default();
                app.start_connect(base, model, key);
                return;
            }
            "new" => {
                if app.busy {
                    app.push_system("Wait for the current turn before starting a new session.".into());
                    return;
                }
                let dir = session_dir(&host.paths.root, project);
                *session = Session::create(&dir, project).unwrap_or_else(|_| {
                    Session::create_in_memory(project.to_string_lossy().into_owned())
                });
                *agent = Some(make_tui_agent(host, project, yes, ask_tx.clone()));
                app.session = session_label(session);
                app.clear_transcript();
                app.push_system(format!("New session: {}", app.session));
                return;
            }
            "sessions" => {
                let list = list_sessions(&host.paths.root, project);
                if list.is_empty() {
                    app.push_system(format!("No sessions for {}", project.display()));
                } else {
                    for p in list.into_iter().take(20) {
                        app.push_system(format!("{}  {}", p.display(), title_of(&p)));
                    }
                }
                return;
            }
            "clear" => {
                app.clear_transcript();
                return;
            }
            _ => {
                if let Some(template) = &cmd.template {
                    let prompt = rambo_host::prompts::expand(template, args);
                    start_turn(app, agent, session, host, ev_tx, done_tx, text, prompt);
                }
                return;
            }
        }
    }
    start_turn(app, agent, session, host, ev_tx, done_tx, text.clone(), text);
}

fn handle_connect(
    info: ConnectInfo,
    app: &mut App,
    agent: &mut Option<Agent>,
    host: &mut Host,
    project: &Path,
    ask_tx: &mpsc::UnboundedSender<PermissionPrompt>,
    yes: bool,
) {
    let mut settings = host.settings.clone();
    let existing = settings
        .providers
        .iter()
        .enumerate()
        .filter(|(_, p)| p.enabled)
        .max_by_key(|(_, p)| p.effective_priority())
        .map(|(i, _)| i)
        .or_else(|| if settings.providers.is_empty() { None } else { Some(0) });
    let base_url = info.base_url.clone();
    let has_key = info.api_key.is_some();
    if let Some(i) = existing {
        let p = &mut settings.providers[i];
        p.base_url = info.base_url;
        p.api_key = info.api_key;
        p.model = info.model;
        p.enabled = true;
    } else {
        settings.providers.push(ProviderConfig {
            name: "Default".into(),
            base_url: info.base_url,
            api_key: info.api_key,
            model: info.model,
            priority: 100,
            enabled: true,
        });
    }
    settings.sync_legacy_from_primary();
    if let Err(e) = settings.save(&host.paths) {
        app.push_error(format!("Failed to save provider: {e}"));
        app.status = "Ready".into();
        return;
    }
    host.settings = rambo_host::Settings::load(&host.paths);
    if let Some(a) = agent.as_mut() {
        a.provider = super::provider_from_settings(host);
        a.model = super::model_from_settings(host);
    } else {
        *agent = Some(make_tui_agent(host, project, yes, ask_tx.clone()));
    }
    app.model = super::model_from_settings(host);
    app.status = "Ready".into();
    app.push_system(format!(
        "Connected: model {} at {} ({})",
        app.model,
        base_url,
        if has_key { "API key saved" } else { "no API key" }
    ));
}

fn start_turn(
    app: &mut App,
    agent: &mut Option<Agent>,
    session: &mut Session,
    host: &Host,
    ev_tx: &mpsc::UnboundedSender<AgentEvent>,
    done_tx: &mpsc::UnboundedSender<Agent>,
    display: String,
    prompt: String,
) {
    if !host.settings.has_provider() {
        app.push_system("No provider configured. Run /connect to set one.".into());
        return;
    }
    let Some(mut a) = agent.take() else {
        app.push_system("Still running — wait for the current turn to finish.".into());
        return;
    };
    let _ = session.append_message(Message::User { content: prompt.clone() });
    app.push_user(display);
    app.busy = true;
    app.status = "Thinking…".into();
    let ctx = host.ctx.clone();
    let tx = ev_tx.clone();
    let done = done_tx.clone();
    tokio::spawn(async move {
        let _ = a.run(&prompt, &ctx, Some(&tx)).await;
        let _ = done.send(a);
    });
}

fn push_help(app: &mut App) {
    app.push_system(format!(
        "Commands: {}. Type / to autocomplete; Tab inserts, Enter runs.",
        app.commands
            .iter()
            .map(|c| format!("/{}", c.name))
            .collect::<Vec<_>>()
            .join(" ")
    ));
}

fn apply_agent_event(app: &mut App, ev: AgentEvent) {
    match ev {
        AgentEvent::TextDelta(d) => app.assistant_delta(&d),
        AgentEvent::ThinkingDelta(_) => app.status = "Thinking…".into(),
        AgentEvent::ToolStart { id, name, .. } => {
            app.status = format!("Tool {name}");
            app.push_tool_start(id, name);
        }
        AgentEvent::ToolEnd { id, name, is_error, .. } => {
            app.push_tool_end(&id, &name, is_error);
            app.status = if is_error {
                format!("{name} error")
            } else {
                format!("{name} ok")
            };
        }
        AgentEvent::ProviderFallback { from, to, error } => {
            app.push_system(format!("Fallback {from} → {to}: {error}"));
        }
        AgentEvent::VerifyFailed(msg) => app.push_system(format!("Verify failed: {msg}")),
        AgentEvent::Compacted { before_tokens, after_tokens } => {
            app.push_system(format!("Context compacted {before_tokens} → {after_tokens}"));
        }
        AgentEvent::Error(e) => app.push_error(e),
        AgentEvent::InstallRequested { tool, command } => {
            app.push_system(format!("Install {tool}: {command}"));
        }
        AgentEvent::Done { final_text } => {
            if !final_text.is_empty()
                && !matches!(app.entries.last(), Some(e) if e.kind == app::EntryKind::Assistant)
            {
                app.push_assistant(final_text);
            }
        }
        _ => {}
    }
}

fn make_tui_agent(
    host: &Host,
    project: &Path,
    yes: bool,
    ask_tx: mpsc::UnboundedSender<PermissionPrompt>,
) -> Agent {
    let provider = super::provider_from_settings(host);
    let model = super::model_from_settings(host);
    let prompt = format!(
        "{}\n\n## Active mode\nMode: BUILD. Implement changes directly, verify them, and keep edits minimal and correct.\n",
        host.system_prompt()
    );
    let tools = tui_tools(
        host.tools.clone(),
        host.settings.permissions.clone(),
        yes || host.settings.auto_approve,
        ask_tx,
    );
    let mut agent = Agent::new(provider, model, prompt).with_tools(tools);
    agent.verify = Some(Arc::new(rambo_host::verify::ProjectVerify::new(project.to_path_buf())));
    agent
}

fn tui_tools(
    tools: Vec<Arc<dyn Tool>>,
    rules: Vec<PermissionRule>,
    yes: bool,
    ask_tx: mpsc::UnboundedSender<PermissionPrompt>,
) -> Vec<Arc<dyn Tool>> {
    tools
        .into_iter()
        .map(|inner| {
            Arc::new(TuiPermTool {
                inner,
                rules: rules.clone(),
                yes,
                ask_tx: ask_tx.clone(),
            }) as Arc<dyn Tool>
        })
        .collect()
}

struct TuiPermTool {
    inner: Arc<dyn Tool>,
    rules: Vec<PermissionRule>,
    yes: bool,
    ask_tx: mpsc::UnboundedSender<PermissionPrompt>,
}

#[async_trait::async_trait]
impl Tool for TuiPermTool {
    fn def(&self) -> rambo_ai::ToolDef {
        self.inner.def()
    }

    fn sequential(&self) -> bool {
        self.inner.sequential()
    }

    async fn execute(&self, args: &serde_json::Value, ctx: &ToolContext) -> ToolResult {
        let name = self.inner.def().name;
        let (action, resource) = classify_tool(&name, args);
        match decide(&self.rules, &action, &resource) {
            Decision::Allow => self.inner.execute(args, ctx).await,
            Decision::Deny => ToolResult::err(format!("permission denied: {name}")),
            Decision::Ask => {
                if self.yes {
                    return self.inner.execute(args, ctx).await;
                }
                let (tx, rx) = oneshot::channel();
                let prompt = PermissionPrompt {
                    tool: name.clone(),
                    detail: format!("{action}: {resource}"),
                    respond: tx,
                };
                if self.ask_tx.send(prompt).is_err() {
                    return ToolResult::err(format!("permission dialog unavailable: {name}"));
                }
                match rx.await {
                    Ok(true) => self.inner.execute(args, ctx).await,
                    _ => ToolResult::err(format!("permission denied: {name}")),
                }
            }
        }
    }
}
