//! Interactive Ratatui chat TUI with streaming transcript, slash-command
//! completion and inline permission prompts.

mod app;
mod commands;
mod ui;

use app::{AgentMode, App, AppAction, ConnectInfo, PermissionPrompt};
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, Event, EventStream};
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

struct ActiveTurn {
    steer_tx: mpsc::UnboundedSender<String>,
    followup_tx: mpsc::UnboundedSender<String>,
}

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
    let (tokens_in, tokens_out) = session.usage_totals();
    app.set_usage(tokens_in, tokens_out);
    if !has_provider {
        app.push_system("No provider configured. Run /connect to connect a provider.".into());
        app.status = "No provider — /connect".into();
    }

    let (ask_tx, mut ask_rx) = mpsc::unbounded_channel::<PermissionPrompt>();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<Agent>();

    let mut agent = Some(make_tui_agent(&host, &project, yes, ask_tx.clone(), app.mode));
    let mut active_turn: Option<ActiveTurn> = None;

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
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
                                false,
                                &mut app,
                                &mut agent,
                                &mut session,
                                &project,
                                &host,
                                &ask_tx,
                                &ev_tx,
                                &done_tx,
                                &mut active_turn,
                                yes,
                            ),
                            AppAction::SubmitQueued(text) => handle_submit(
                                text,
                                true,
                                &mut app,
                                &mut agent,
                                &mut session,
                                &project,
                                &host,
                                &ask_tx,
                                &ev_tx,
                                &done_tx,
                                &mut active_turn,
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
                            AppAction::ToggleMode => {
                                let next = if app.mode == AgentMode::Build {
                                    AgentMode::Plan
                                } else {
                                    AgentMode::Build
                                };
                                switch_mode(next, &mut app, &mut agent, &host, &project, yes, &ask_tx);
                            }
                            AppAction::None | AppAction::Quit => {}
                        }
                    }
                    Some(Ok(Event::Paste(text))) => app.handle_paste(&text),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => { result = Err(e); break; }
                    None => break,
                }
            }
            Some(ev) = ev_rx.recv() => apply_agent_event(&mut app, &mut session, ev),
            Some(req) = ask_rx.recv() => app.enqueue_permission(req),
            Some(done_agent) = done_rx.recv() => {
                while let Ok(ev) = ev_rx.try_recv() {
                    apply_agent_event(&mut app, &mut session, ev);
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
                active_turn = None;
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
        DisableBracketedPaste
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
    queued: bool,
    app: &mut App,
    agent: &mut Option<Agent>,
    session: &mut Session,
    project: &Path,
    host: &Host,
    ask_tx: &mpsc::UnboundedSender<PermissionPrompt>,
    ev_tx: &mpsc::UnboundedSender<AgentEvent>,
    done_tx: &mpsc::UnboundedSender<Agent>,
    active_turn: &mut Option<ActiveTurn>,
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
            "build" | "plan" => {
                let mode = if name == "plan" {
                    AgentMode::Plan
                } else {
                    AgentMode::Build
                };
                if !switch_mode(mode, app, agent, host, project, yes, ask_tx) {
                    return;
                }
                if args.trim().is_empty() {
                    return;
                }
                let task = args.trim().to_string();
                start_turn(
                    app, agent, session, host, ev_tx, done_tx, active_turn, task.clone(), task,
                );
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
                *agent = Some(make_tui_agent(host, project, yes, ask_tx.clone(), app.mode));
                app.session = session_label(session);
                app.set_usage(0, 0);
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
                    if app.busy {
                        send_busy(text, prompt, queued, app, session, active_turn);
                    } else {
                        start_turn(
                            app, agent, session, host, ev_tx, done_tx, active_turn, text, prompt,
                        );
                    }
                }
                return;
            }
        }
    }
    if app.busy {
        send_busy(text.clone(), text, queued, app, session, active_turn);
    } else {
        start_turn(
            app, agent, session, host, ev_tx, done_tx, active_turn, text.clone(), text,
        );
    }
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
        *agent = Some(make_tui_agent(host, project, yes, ask_tx.clone(), app.mode));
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

fn send_busy(
    display: String,
    prompt: String,
    queued: bool,
    app: &mut App,
    session: &mut Session,
    active_turn: &Option<ActiveTurn>,
) -> bool {
    let Some(turn) = active_turn else {
        app.push_system("No active turn is accepting messages.".into());
        return false;
    };
    let sent = if queued {
        turn.followup_tx.send(prompt.clone())
    } else {
        turn.steer_tx.send(prompt.clone())
    };
    if sent.is_err() {
        app.push_system("Active turn is no longer accepting messages.".into());
        return false;
    }
    let _ = session.append_message(Message::User { content: prompt });
    app.push_user(display);
    app.auto_scroll = true;
    app.scroll_back = 0;
    app.status = if queued {
        "Queued follow-up".into()
    } else {
        "Steering current turn".into()
    };
    true
}

fn switch_mode(
    mode: AgentMode,
    app: &mut App,
    agent: &mut Option<Agent>,
    host: &Host,
    project: &Path,
    yes: bool,
    ask_tx: &mpsc::UnboundedSender<PermissionPrompt>,
) -> bool {
    if app.busy {
        app.push_system("Wait for the current turn before switching mode.".into());
        return false;
    }
    if app.mode == mode {
        app.push_system(format!("Mode: {} — {}", mode.label(), mode.description()));
        return true;
    }
    let mut next_agent = make_tui_agent(host, project, yes, ask_tx.clone(), mode);
    if let Some(old) = agent.take() {
        next_agent.messages = old.messages;
    }
    *agent = Some(next_agent);
    app.mode = mode;
    app.status = "Ready".into();
    app.push_system(format!("Mode: {} — {}", mode.label(), mode.description()));
    true
}

fn start_turn(
    app: &mut App,
    agent: &mut Option<Agent>,
    session: &mut Session,
    host: &Host,
    ev_tx: &mpsc::UnboundedSender<AgentEvent>,
    done_tx: &mpsc::UnboundedSender<Agent>,
    active_turn: &mut Option<ActiveTurn>,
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
    let (steer_tx, steer_rx) = mpsc::unbounded_channel::<String>();
    let (followup_tx, followup_rx) = mpsc::unbounded_channel::<String>();
    *active_turn = Some(ActiveTurn { steer_tx, followup_tx });
    tokio::spawn(async move {
        let _ = a
            .run_with_steering_and_followup(
                &prompt,
                &ctx,
                Some(&tx),
                Some(steer_rx),
                Some(followup_rx),
            )
            .await;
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

fn apply_agent_event(app: &mut App, session: &mut Session, ev: AgentEvent) {
    match ev {
        AgentEvent::TextDelta(d) => app.assistant_delta(&d),
        AgentEvent::TurnEnd { usage } => {
            app.add_usage(usage.input_tokens, usage.output_tokens);
            let _ = session.append_usage(
                "turn",
                "default",
                &app.model,
                usage.input_tokens,
                usage.output_tokens,
            );
        }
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
    mode: AgentMode,
) -> Agent {
    let provider = super::provider_from_settings(host);
    let model = super::model_from_settings(host);
    let mode_text = match mode {
        AgentMode::Build => {
            "Mode: BUILD. Implement changes directly, verify them, and keep edits minimal and correct."
        }
        AgentMode::Plan => {
            "Mode: PLAN. Explore the codebase, analyze trade-offs, and produce a concrete implementation plan. Do not edit files; use read-only tools. Bash commands may ask permission. Switch to BUILD to implement."
        }
    };
    let prompt = format!("{}\n\n## Active mode\n{mode_text}\n", host.system_prompt());
    let tools = tui_tools(
        host.tools.clone(),
        host.settings.permissions.clone(),
        yes || host.settings.auto_approve,
        ask_tx,
        mode,
    );
    let mut agent = Agent::new(provider, model, prompt).with_tools(tools);
    if mode == AgentMode::Build {
        agent.verify =
            Some(Arc::new(rambo_host::verify::ProjectVerify::new(project.to_path_buf())));
    }
    agent
}

fn tui_tools(
    tools: Vec<Arc<dyn Tool>>,
    rules: Vec<PermissionRule>,
    yes: bool,
    ask_tx: mpsc::UnboundedSender<PermissionPrompt>,
    mode: AgentMode,
) -> Vec<Arc<dyn Tool>> {
    let mut out: Vec<Arc<dyn Tool>> = Vec::new();
    for inner in tools {
        if mode == AgentMode::Plan && matches!(inner.def().name.as_str(), "write" | "edit") {
            continue;
        }
        out.push(Arc::new(TuiPermTool {
            inner,
            rules: rules.clone(),
            yes,
            ask_tx: ask_tx.clone(),
            mode,
        }) as Arc<dyn Tool>);
    }
    out
}

struct TuiPermTool {
    inner: Arc<dyn Tool>,
    rules: Vec<PermissionRule>,
    yes: bool,
    ask_tx: mpsc::UnboundedSender<PermissionPrompt>,
    mode: AgentMode,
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
        let mut decision = decide(&self.rules, &action, &resource);
        if self.mode == AgentMode::Plan && action == "shell" && decision == Decision::Allow {
            decision = Decision::Ask;
        }
        match decision {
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
