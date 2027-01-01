//! Interactive Ratatui chat TUI with streaming transcript, slash-command
//! completion and inline permission prompts.

mod app;
pub mod attachments;
mod btw;
mod commands;
mod model_wizard;
mod next_actions;
mod sessions;
mod shell;
mod subagent;
mod tool_summary;
mod ui;

use app::{
    AgentMode, App, AppAction, ConnectInfo, PermissionDecision, PermissionPrompt, QuestionPrompt,
    SettingSaveInfo,
};
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste, Event, EventStream};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use model_wizard::{ModelRoleExisting, ModelSaveInfo};
use rambo_agent::{
    Agent, AgentEvent, QuestionAnswer, QuestionProvider, QuestionRequest, Tool, ToolContext,
    ToolResult,
};
use rambo_ai::Message;
use rambo_host::Host;
use rambo_host::config::{ModelRole, ProviderConfig, RoleModel};
use rambo_host::permissions::{Decision, PermissionRule, classify_tool, decide};
use rambo_host::snapshots::SnapshotStore;
use rambo_session::{Session, session_dir, title_of};
use rambo_tools::terminal::TerminalManager;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};

struct TuiQuestionProvider {
    tx: mpsc::UnboundedSender<QuestionPrompt>,
}

#[async_trait::async_trait]
impl QuestionProvider for TuiQuestionProvider {
    async fn ask(&self, request: QuestionRequest) -> Option<QuestionAnswer> {
        let (tx, rx) = oneshot::channel();
        if self
            .tx
            .send(QuestionPrompt {
                request,
                respond: tx,
            })
            .is_err()
        {
            return None;
        }
        rx.await.ok().flatten()
    }
}

fn terminal_manager(host: &Host) -> Option<Arc<TerminalManager>> {
    host.ctx
        .terminals
        .as_ref()
        .and_then(|t| t.clone().downcast::<TerminalManager>().ok())
}

fn refresh_jobs(app: &mut App, host: &Host) {
    if let Some(m) = terminal_manager(host) {
        app.jobs = m.list();
        if !app.jobs.is_empty() && app.jobs_selected >= app.jobs.len() {
            app.jobs_selected = app.jobs.len() - 1;
        }
    } else {
        app.jobs.clear();
    }
}

fn notify_job_exits(app: &mut App, host: &Host, seen: &mut HashMap<String, bool>) {
    let Some(m) = terminal_manager(host) else {
        return;
    };
    let jobs = m.list();
    for j in &jobs {
        if let Some(prev_running) = seen.get(&j.id).copied() {
            if prev_running && !j.running {
                let code = j
                    .exit_code
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "?".into());
                app.push_system(format!("Job {} exited (code {code}): {}", j.id, j.command));
            }
        }
        seen.insert(j.id.clone(), j.running);
    }
    // drop removed? keep map small
    seen.retain(|id, _| jobs.iter().any(|j| j.id == *id));
    app.jobs = jobs;
}

struct ActiveTurn {
    steer_tx: mpsc::UnboundedSender<String>,
    followup_tx: mpsc::UnboundedSender<String>,
}

fn model_label(host: &Host) -> String {
    if !host.settings.has_provider() {
        "no provider".into()
    } else if !host.settings.has_model() {
        "no model".into()
    } else {
        host.settings
            .resolved_for_role(ModelRole::Balanced, &host.paths)
            .map(|r| r.model)
            .unwrap_or_else(|| "no model".into())
    }
}

fn role_summary(host: &Host) -> String {
    ModelRole::all()
        .iter()
        .filter_map(|r| {
            host.settings
                .roles
                .get(*r)
                .filter(|m| !m.model.trim().is_empty())
                .map(|m| format!("{}={}", r.label(), m.model))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn provider_name_from_url(base_url: &str, existing: &[ProviderConfig]) -> String {
    let host = base_url
        .split("://")
        .nth(1)
        .unwrap_or(base_url)
        .split('/')
        .next()
        .unwrap_or("provider");
    let base = if host.trim().is_empty() {
        "Provider".to_string()
    } else {
        host.trim().to_string()
    };
    if !existing.iter().any(|p| p.name == base) {
        return base;
    }
    let mut i = 2usize;
    loop {
        let name = format!("{base} #{i}");
        if !existing.iter().any(|p| p.name == name) {
            return name;
        }
        i += 1;
    }
}

pub async fn run(
    project: Option<PathBuf>,
    session_path: Option<PathBuf>,
    yes: bool,
) -> io::Result<()> {
    let project = super::resolve_project(project);
    let mut host = super::load_host(&project).await;
    let mut session = super::open_or_create_session(&project, &host.paths, session_path);
    let catalog = commands::build_commands(&host.prompts);
    let has_provider = host.settings.has_provider();
    let has_model = host.settings.has_model();
    let model = model_label(&host);
    let mut app = App::new(
        project.display().to_string(),
        project.clone(),
        model,
        session_label(&session),
        catalog,
    );
    app.theme = crate::tui::ui::theme::Theme::load(&host.paths.root);
    app.session_file = session.path.clone();
    let (tokens_in, tokens_out) = session.usage_totals();
    app.set_usage(tokens_in, tokens_out);
    if !has_provider {
        app.push_system("No provider configured. Run /connect to connect a provider.".into());
        app.status = "No provider — /connect".into();
    } else if !has_model {
        app.push_system("No model selected. Run /model to choose one.".into());
        app.status = "No model — /model".into();
    }

    let (ask_tx, mut ask_rx) = mpsc::unbounded_channel::<PermissionPrompt>();
    let (question_tx, mut question_rx) = mpsc::unbounded_channel::<QuestionPrompt>();
    let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
    host.ctx.question = Some(Arc::new(TuiQuestionProvider { tx: question_tx }));
    host.ctx.subagent = Some(host.subagent_runner_with_progress(yes, Some(ev_tx.clone())));
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<Agent>();
    let (shell_tx, mut shell_rx) = mpsc::unbounded_channel::<shell::ShellResult>();
    let (side_tx, mut side_rx) = mpsc::unbounded_channel::<btw::SideEvent>();

    let mut agent = Some(make_tui_agent(
        &host,
        &project,
        yes,
        ask_tx.clone(),
        app.mode,
    ));
    let existing_messages = session.context_messages();
    if !existing_messages.is_empty() {
        app.clear_transcript();
        let title = session
            .path
            .as_deref()
            .map(title_of)
            .unwrap_or_else(|| "New session".into());
        app.push_system(format!(
            "Resumed session {} — {} ({} messages)",
            app.session,
            title,
            existing_messages.len()
        ));
        load_transcript(&mut app, &session);
        if let Some(a) = agent.as_mut() {
            a.messages = existing_messages;
        }
    }
    let mut active_turn: Option<ActiveTurn> = None;
    let mut seen_jobs: HashMap<String, bool> = HashMap::new();
    refresh_jobs(&mut app, &host);
    for j in &app.jobs {
        seen_jobs.insert(j.id.clone(), j.running);
    }

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    let mut events = EventStream::new();
    let mut result: io::Result<()> = Ok(());
    let mut last_job_check = std::time::Instant::now();

    loop {
        app.tick = app.tick.wrapping_add(1);
        if let Err(e) = terminal.draw(|f| ui::draw(f, &mut app)) {
            result = Err(e);
            break;
        }
        if app.should_quit {
            break;
        }
        let animating = app.busy || app.side.as_ref().is_some_and(|s| s.loading);
        let wait_ms = if animating { 110 } else { 900 };
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(wait_ms)) => {
                if last_job_check.elapsed() >= std::time::Duration::from_millis(900) {
                    notify_job_exits(&mut app, &host, &mut seen_jobs);
                    last_job_check = std::time::Instant::now();
                }
            }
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
                                &side_tx,
                                yes,
                            ).await,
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
                                &side_tx,
                                yes,
                            ).await,
                            AppAction::ModelSaved(info) => handle_model_save(
                                info,
                                &mut app,
                                &mut agent,
                                &mut host,
                                &ev_tx,
                                yes,
                            ),
                            AppAction::SettingSaved(info) => handle_setting_save(info, &mut app, &mut host),
                            AppAction::Connect(info) => handle_connect(
                                info,
                                &mut app,
                                &mut agent,
                                &mut host,
                                &project,
                                &ask_tx,
                                &ev_tx,
                                yes,
                            ).await,
                            AppAction::ToggleMode => {
                                let next = if app.mode == AgentMode::Build {
                                    AgentMode::Plan
                                } else {
                                    AgentMode::Build
                                };
                                switch_mode(next, &mut app, &mut agent, &host, &project, yes, &ask_tx);
                            }
                            AppAction::RefreshJobs => {
                                refresh_jobs(&mut app, &host);
                                app.push_system(format!("Jobs refreshed ({} total).", app.jobs.len()));
                            }
                            AppAction::KillJob => {
                                if let Some(job) = app.jobs.get(app.jobs_selected).cloned() {
                                    if let Some(m) = terminal_manager(&host) {
                                        match m.kill(&job.id) {
                                            Ok(info) => app.push_system(format!("Killed {} ({}) running={}", info.id, info.command, info.running)),
                                            Err(e) => app.push_error(format!("Kill failed: {e}")),
                                        }
                                        refresh_jobs(&mut app, &host);
                                    }
                                }
                            }
                            AppAction::Shell(cmd) => {
                                app.push_user(format!("! {cmd}"));
                                app.status = format!("Running !{cmd}");
                                let tx = shell_tx.clone();
                                let dir = project.clone();
                                tokio::spawn(async move {
                                    let res = shell::run(dir, cmd).await;
                                    let _ = tx.send(res);
                                });
                            }
                            AppAction::ResumeSession(path) => {
                                if app.busy {
                                    app.push_system("Wait for the current turn before resuming a session.".into());
                                } else if let Err(e) = resume_session(
                                    &path,
                                    &mut app,
                                    &mut agent,
                                    &mut session,
                                    &host,
                                    &project,
                                    &ask_tx,
                                    yes,
                                ) {
                                    app.push_error(e);
                                }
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
            Some(res) = shell_rx.recv() => apply_shell_result(&mut app, &mut session, res),
            Some(ev) = side_rx.recv() => app.apply_side_event(ev),
            Some(ev) = ev_rx.recv() => apply_agent_event(&mut app, &mut session, ev),
            Some(req) = ask_rx.recv() => app.enqueue_permission(req),
            Some(q) = question_rx.recv() => app.enqueue_question(q),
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
                app.queued_followups = 0;
                app.steering_count = 0;
                app.turn_started = None;
                app.refresh_git();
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
    let stem = session
        .path
        .as_ref()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("memory");
    if let Some((_, tail)) = stem.rsplit_once('_') {
        if tail.len() >= 4 {
            return tail.to_string();
        }
    }
    stem.to_string()
}

pub(crate) fn redact_error_tail(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if !out.is_empty() {
            out.push('\n');
        }
        let mut redacted = redact_secrets_in_line(line);
        // Re-run key redaction to catch multiple assignments on one line.
        for _ in 0..4 {
            let next = redact_secrets_in_line(&redacted);
            if next == redacted {
                break;
            }
            redacted = next;
        }
        out.push_str(&redacted);
        if out.chars().count() >= max_chars {
            break;
        }
    }
    let truncated: String = out.chars().take(max_chars).collect();
    if out.chars().count() > max_chars {
        format!("{truncated}...[truncated]")
    } else {
        truncated
    }
}

fn redact_secrets_in_line(line: &str) -> String {
    let lower = line.to_lowercase();
    if let Some(idx) = lower.find("authorization:") {
        return format!("{} [REDACTED]", &line[..idx + "authorization:".len()]);
    }
    let mut s = line.to_string();
    for key in [
        "api_key",
        "api-key",
        "apikey",
        "token",
        "secret",
        "password",
        "passwd",
        "bearer",
    ] {
        s = redact_key_assignment(&s, key);
    }
    for prefix in ["sk-", "ghp_", "github_pat_", "AIza"] {
        s = redact_prefixed_secret(&s, prefix);
    }
    s = redact_bearer_token(&s);
    s
}

fn redact_bearer_token(s: &str) -> String {
    let lower = s.to_lowercase();
    let Some(pos) = lower.find("bearer ") else {
        return s.to_string();
    };
    // Skip if this looks like an assignment already handled (e.g. bearer=...)
    if pos > 0 {
        let prev = s.as_bytes()[pos - 1];
        if prev == b'=' || prev == b':' {
            return s.to_string();
        }
    }
    let start = pos + "bearer ".len();
    let rest = &s[start..];
    let token_len = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ',')
        .map(|c| c.len_utf8())
        .sum::<usize>();
    if token_len < 6 {
        return s.to_string();
    }
    format!("{}[REDACTED]{}", &s[..start], &s[start + token_len..])
}

fn redact_key_assignment(s: &str, key: &str) -> String {
    let lower = s.to_lowercase();
    let Some(pos) = lower.find(key) else {
        return s.to_string();
    };
    let after_key = &s[pos + key.len()..];
    let after_trim = after_key.trim_start();
    let sep_len = after_key.len() - after_trim.len();
    if !after_trim.starts_with('=') && !after_trim.starts_with(':') {
        return s.to_string();
    }
    let value_start = pos + key.len() + sep_len + 1;
    let rest = &s[value_start..];
    let rest_trim = rest.trim_start();
    let ws = rest.len() - rest_trim.len();
    let token_len = rest_trim
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ',' && *c != ';')
        .map(|c| c.len_utf8())
        .sum::<usize>();
    if token_len == 0 {
        return s.to_string();
    }
    let mut out = String::new();
    out.push_str(&s[..value_start + ws]);
    out.push_str("[REDACTED]");
    out.push_str(&s[value_start + ws + token_len..]);
    out
}

fn redact_prefixed_secret(s: &str, prefix: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with(prefix) {
            let token_len = s[i..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .map(|c| c.len_utf8())
                .sum::<usize>();
            if token_len > prefix.len() + 4 {
                out.push_str(prefix);
                out.push_str("[REDACTED]");
                i += token_len;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn build_feedback_url(
    summary: &str,
    version: &str,
    mode: &str,
    model: &str,
    provider: &str,
    last_error: Option<&str>,
) -> String {
    let title = if summary.trim().is_empty() {
        "Feedback: ".to_string()
    } else {
        let s = summary.trim();
        if s.chars().count() > 120 {
            let truncated: String = s.chars().take(117).collect();
            format!("{truncated}...")
        } else {
            s.to_string()
        }
    };
    let summary_line = if summary.trim().is_empty() {
        "_Describe what happened._".to_string()
    } else {
        summary.trim().to_string()
    };
    let error_block = match last_error {
        Some(err) if !err.trim().is_empty() => {
            let redacted = redact_error_tail(err, 1200);
            format!("## Last error / tool failure (redacted)\n```text\n{redacted}\n```\n\n")
        }
        _ => String::new(),
    };
    let body = format!(
        "## What happened\n{summary_line}\n\n## What I expected\n\n\n## Steps to reproduce\n1. \n\n{error_block}## Context\n- Rambo: {version}\n- OS: {} ({})\n- Mode: {mode}\n- Model: {model}\n- Provider: {provider}\n\n> Sent from Rambo `/feedback`. Please review and remove anything you don't want to share.",
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    let mut body = body;
    if body.chars().count() > 6000 {
        body = body.chars().take(6000).collect();
        body.push_str("\n\n...[truncated]");
    }
    format!(
        "https://github.com/besoeasy/rambo/issues/new?title={}&body={}",
        percent_encode_component(&title),
        percent_encode_component(&body),
    )
}

fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = url;
        return Err("unsupported platform for browser open".to_string());
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_submit(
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
    side_tx: &mpsc::UnboundedSender<btw::SideEvent>,
    yes: bool,
) {
    if let Some((name, args)) = commands::parse_slash(&text) {
        let Some(cmd) = commands::find(&app.commands, name).cloned() else {
            app.push_error(format!("Unknown command /{name} — type / for suggestions"));
            return;
        };
        app.note_command(name);
        match name {
            "exit" | "quit" => {
                app.should_quit = true;
                return;
            }
            "help" => {
                push_help(app);
                return;
            }
            "version" => {
                app.push_system(format!("Rambo {}", crate::VERSION));
                return;
            }
            "feedback" => {
                let summary = args.trim().to_string();
                let provider = host.settings.active_provider();
                let provider_name = if provider.name.trim().is_empty() {
                    "default".to_string()
                } else {
                    provider.name.clone()
                };
                let mode = match app.mode {
                    crate::tui::app::AgentMode::Build => "build",
                    crate::tui::app::AgentMode::Plan => "plan",
                };
                let url = build_feedback_url(
                    &summary,
                    crate::VERSION,
                    mode,
                    &app.model,
                    &provider_name,
                    app.last_error.as_deref(),
                );
                match open_in_browser(&url) {
                    Ok(()) => app.push_system(format!(
                        "Opened GitHub feedback form in your browser.
{url}"
                    )),
                    Err(e) => app.push_system(format!(
                        "Could not open browser ({e}). Open this link to send feedback:
{url}"
                    )),
                }
                return;
            }
            "connect" => {
                if app.busy {
                    app.push_system(
                        "Wait for the current turn before connecting a provider.".into(),
                    );
                    return;
                }
                let top = host.settings.active_provider();
                let prefill = {
                    let a = args.trim();
                    if a.is_empty() {
                        None
                    } else {
                        Some(a.split_whitespace().next().unwrap_or(a).to_string())
                    }
                };
                app.start_connect_with_url(
                    top.base_url.clone(),
                    top.api_key.clone().unwrap_or_default(),
                    top.effective_priority().to_string(),
                    prefill,
                );
                return;
            }
            "setting" | "settings" => {
                if app.busy {
                    app.push_system("Wait for the current turn before changing settings.".into());
                    return;
                }
                let ws = &host.settings.web_search;
                app.start_setting_wizard(
                    ws.provider.clone(),
                    ws.searxng_url.clone().unwrap_or_default(),
                    ws.brave_api_key.clone().unwrap_or_default(),
                    ws.serper_api_key.clone().unwrap_or_default(),
                );
                return;
            }
            "model" => {
                if app.busy {
                    app.push_system("Wait for the current turn before choosing models.".into());
                    return;
                }
                if !host.settings.has_provider() {
                    app.push_system("No provider configured. Run /connect first.".into());
                    return;
                }
                let provider = host.settings.active_provider();
                let models = rambo_host::models::discover_models(
                    &host.paths.root,
                    &provider.base_url,
                    provider.api_key.as_deref(),
                )
                .await;
                let existing = ModelRole::all().map(|role| {
                    host.settings
                        .roles
                        .get(role)
                        .filter(|rm| !rm.model.trim().is_empty())
                        .map(|rm| ModelRoleExisting {
                            model: rm.model.clone(),
                            context_size: rm.context_size,
                            features: rm.features.clone(),
                        })
                });
                app.start_model_wizard(provider.name, models, existing);
                return;
            }
            "btw" | "side" => {
                let question = args.trim();
                if question.is_empty() {
                    app.push_system(
                        "Usage: /btw <question> — ask a side question about this conversation"
                            .into(),
                    );
                    return;
                }
                if !host.settings.has_provider() {
                    app.push_system("No provider configured. Run /connect first.".into());
                    return;
                }
                if !host.settings.has_model() {
                    app.push_system("No model selected. Run /model to choose one.".into());
                    return;
                }
                let expanded = match attachments::expand(project, question) {
                    Ok(v) => v,
                    Err(e) => {
                        app.push_error(e);
                        return;
                    }
                };
                let id = app.start_side(question.to_string());
                if let Err(e) = btw::spawn_side_question(
                    host,
                    session,
                    agent.as_ref(),
                    expanded,
                    id,
                    side_tx.clone(),
                ) {
                    app.side = None;
                    app.status = if app.busy {
                        "Thinking…".into()
                    } else {
                        "Ready".into()
                    };
                    app.push_error(e);
                }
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
                let expanded = match attachments::expand_with_images(project, &task) {
                    Ok(v) => v,
                    Err(e) => {
                        app.push_error(e);
                        return;
                    }
                };
                let mut images = app.take_pending_images();
                images.extend(expanded.images);
                start_turn(
                    app,
                    agent,
                    session,
                    host,
                    ev_tx,
                    done_tx,
                    active_turn,
                    task,
                    expanded.text,
                    images,
                );
                return;
            }
            "undo" => {
                snapshot_step(app, host, project, true);
                return;
            }
            "redo" => {
                snapshot_step(app, host, project, false);
                return;
            }
            "new" => {
                if app.busy {
                    app.push_system(
                        "Wait for the current turn before starting a new session.".into(),
                    );
                    return;
                }
                let dir = session_dir(&host.paths.root, project);
                *session = Session::create(&dir, project).unwrap_or_else(|_| {
                    Session::create_in_memory(project.to_string_lossy().into_owned())
                });
                *agent = Some(make_tui_agent(host, project, yes, ask_tx.clone(), app.mode));
                app.session = session_label(session);
                app.session_file = session.path.clone();
                app.set_usage(0, 0);
                app.prepare_session_switch();
                app.clear_transcript();
                app.push_system(format!("New session: {}", app.session));
                return;
            }
            "sessions" => {
                let items = sessions::choices(&host.paths.root, project);
                if items.is_empty() {
                    app.push_system(format!("No sessions for {}", project.display()));
                } else {
                    app.open_session_picker(items);
                }
                return;
            }
            "resume" => {
                if app.busy {
                    app.push_system("Wait for the current turn before resuming a session.".into());
                    return;
                }
                let items = sessions::choices(&host.paths.root, project);
                if items.is_empty() {
                    app.push_system(format!("No sessions for {}", project.display()));
                    return;
                }
                let query = args.trim();
                if query.is_empty() {
                    app.open_session_picker(items);
                    return;
                }
                let Some(choice) = sessions::find_choice(&items, query) else {
                    app.push_error(format!(
                        "No session matches '{query}'. Run /sessions to pick one."
                    ));
                    return;
                };
                let path = choice.path.clone();
                if let Err(e) =
                    resume_session(&path, app, agent, session, host, project, ask_tx, yes)
                {
                    app.push_error(e);
                }
                return;
            }
            "jobs" => {
                refresh_jobs(app, host);
                app.toggle_jobs();
                if app.jobs.is_empty() {
                    app.push_system("No terminal jobs.".into());
                }
                return;
            }
            "clear" => {
                app.clear_next_actions();
                app.clear_transcript();
                return;
            }
            _ => {
                if let Some(template) = &cmd.template {
                    let prompt = rambo_host::prompts::expand(template, args);
                    let expanded = match attachments::expand_with_images(project, &prompt) {
                        Ok(v) => v,
                        Err(e) => {
                            app.push_error(e);
                            return;
                        }
                    };
                    let mut images = app.take_pending_images();
                    images.extend(expanded.images);
                    if app.busy {
                        send_busy(text, expanded.text, queued, app, session, active_turn, images);
                    } else {
                        start_turn(
                            app,
                            agent,
                            session,
                            host,
                            ev_tx,
                            done_tx,
                            active_turn,
                            text,
                            expanded.text,
                            images,
                        );
                    }
                }
                return;
            }
        }
    }
    let expanded = match attachments::expand_with_images(project, &text) {
        Ok(v) => v,
        Err(e) => {
            app.push_error(e);
            return;
        }
    };
    let mut images = app.take_pending_images();
    images.extend(expanded.images);
    if app.busy {
        send_busy(text.clone(), expanded.text, queued, app, session, active_turn, images);
    } else {
        start_turn(
            app,
            agent,
            session,
            host,
            ev_tx,
            done_tx,
            active_turn,
            text.clone(),
            expanded.text,
            images,
        );
    }
}

async fn handle_connect(
    info: ConnectInfo,
    app: &mut App,
    agent: &mut Option<Agent>,
    host: &mut Host,
    project: &Path,
    ask_tx: &mpsc::UnboundedSender<PermissionPrompt>,
    ev_tx: &mpsc::UnboundedSender<AgentEvent>,
    yes: bool,
) {
    let mut settings = host.settings.clone();
    let base_url = info.base_url.clone();
    let priority = info.priority;
    let existing = settings
        .providers
        .iter()
        .position(|p| p.base_url.trim_end_matches('/') == base_url.trim_end_matches('/'));
    let provider_name = if let Some(i) = existing {
        let old_name = settings.providers[i].name.clone();
        let new_name = if old_name.trim().is_empty() {
            provider_name_from_url(&base_url, &settings.providers)
        } else {
            old_name
        };
        let p = &mut settings.providers[i];
        p.base_url = base_url.clone();
        p.api_key = info.api_key.clone();
        p.priority = priority;
        p.enabled = true;
        p.name = new_name.clone();
        new_name
    } else {
        let name = provider_name_from_url(&base_url, &settings.providers);
        settings.providers.push(ProviderConfig {
            name: name.clone(),
            base_url: base_url.clone(),
            api_key: info.api_key.clone(),
            model: String::new(),
            priority,
            enabled: true,
        });
        name
    };
    settings.base_url = base_url.clone();
    settings.api_key = info.api_key.clone();
    if let Err(e) = settings.save(&host.paths) {
        app.push_error(format!("Failed to save provider: {e}"));
        app.status = "Ready".into();
        return;
    }
    host.settings = rambo_host::Settings::load(&host.paths);
    host.ctx.subagent = Some(host.subagent_runner_with_progress(yes, Some(ev_tx.clone())));
    if agent.is_none() {
        *agent = Some(make_tui_agent(host, project, yes, ask_tx.clone(), app.mode));
    }
    if host.settings.has_model() {
        if let Some(a) = agent.as_mut() {
            let _ = super::configure_agent_for_role(host, ModelRole::Balanced, a);
        }
    }
    app.model = model_label(host);
    app.status = "Ready".into();
    if host.settings.has_model() {
        app.push_system(format!(
            "Connected provider {provider_name} at {base_url} (priority {priority})."
        ));
    } else {
        app.push_system(format!(
            "Connected provider {provider_name} at {base_url} (priority {priority}). Picking a model next…"
        ));
        let provider = host.settings.active_provider();
        let models = rambo_host::models::discover_models(
            &host.paths.root,
            &provider.base_url,
            provider.api_key.as_deref(),
        )
        .await;
        let existing = ModelRole::all().map(|role| {
            host.settings
                .roles
                .get(role)
                .filter(|rm| !rm.model.trim().is_empty())
                .map(|rm| ModelRoleExisting {
                    model: rm.model.clone(),
                    context_size: rm.context_size,
                    features: rm.features.clone(),
                })
        });
        app.start_model_wizard(provider.name, models, existing);
    }
}

fn handle_setting_save(info: SettingSaveInfo, app: &mut App, host: &mut Host) {
    let mut settings = host.settings.clone();
    settings.web_search.provider = info.provider.clone();
    settings.web_search.searxng_url = info.searxng_url.clone();
    settings.web_search.brave_api_key = info.brave_api_key.clone();
    settings.web_search.serper_api_key = info.serper_api_key.clone();
    if let Err(e) = settings.save(&host.paths) {
        app.push_error(format!("Failed to save settings: {e}"));
        app.status = "Ready".into();
        return;
    }
    host.settings = rambo_host::Settings::load(&host.paths);
    app.status = "Ready".into();
    let mut parts = vec![format!("provider={}", info.provider)];
    if let Some(u) = &info.searxng_url { parts.push(format!("searxng_url={u}")); }
    parts.push(format!("brave_api_key={}", if info.brave_api_key.is_some() { "set" } else { "not set" }));
    parts.push(format!("serper_api_key={}", if info.serper_api_key.is_some() { "set" } else { "not set" }));
    app.push_system(format!("Saved web search settings: {}", parts.join(", ")));
}

fn handle_model_save(
    info: ModelSaveInfo,
    app: &mut App,
    agent: &mut Option<Agent>,
    host: &mut Host,
    ev_tx: &mpsc::UnboundedSender<AgentEvent>,
    yes: bool,
) {
    let mut settings = host.settings.clone();
    let mut provider_name = info.provider.clone();
    if !settings
        .providers
        .iter()
        .any(|p| p.name == provider_name && p.enabled && !p.base_url.trim().is_empty())
    {
        provider_name = settings.active_provider().name;
    }
    settings.roles.set(
        info.role,
        Some(RoleModel {
            provider: Some(provider_name.clone()),
            model: info.model.clone(),
            context_size: info.context_size,
            features: info.features.clone(),
        }),
    );
    if let Some(p) = settings
        .providers
        .iter_mut()
        .find(|p| p.name == provider_name)
    {
        if p.model.trim().is_empty() || info.role == ModelRole::Balanced {
            p.model = info.model.clone();
        }
    }
    settings.model = info.model.clone();
    if let Err(e) = settings.save(&host.paths) {
        app.push_error(format!("Failed to save model: {e}"));
        app.status = "Ready".into();
        return;
    }
    host.settings = rambo_host::Settings::load(&host.paths);
    host.ctx.subagent = Some(host.subagent_runner_with_progress(yes, Some(ev_tx.clone())));
    if let Some(a) = agent.as_mut() {
        let _ = super::configure_agent_for_role(host, ModelRole::Balanced, a);
    }
    app.model = model_label(host);
    app.status = "Ready".into();
    let mut msg = format!(
        "Model {} set to {} via {}",
        info.role.label(),
        info.model,
        provider_name
    );
    if let Some(c) = info.context_size {
        msg.push_str(&format!(" (context {c})"));
    }
    if !info.features.is_empty() {
        msg.push_str(&format!(" (features: {})", info.features.join(", ")));
    }
    app.push_system(msg);
    let summary = role_summary(host);
    if !summary.is_empty() {
        app.push_system(format!("Active models: {summary}"));
    }
}

#[allow(clippy::too_many_arguments)]
fn send_busy(
    display: String,
    prompt: String,
    queued: bool,
    app: &mut App,
    session: &mut Session,
    active_turn: &Option<ActiveTurn>,
    images: Vec<rambo_ai::ImageAttachment>,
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
    let _ = session.append_message(Message::user_with_images(prompt, images));
    app.push_user(display);
    app.auto_scroll = true;
    app.scroll_back = 0;
    app.status = if queued {
        app.queued_followups = app.queued_followups.saturating_add(1);
        "Queued follow-up".into()
    } else {
        app.steering_count = app.steering_count.saturating_add(1);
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

fn snapshot_step(app: &mut App, host: &Host, project: &Path, undo: bool) {
    if app.busy {
        app.push_system(format!(
            "Wait for the current turn before {}.",
            if undo { "undoing" } else { "redoing" }
        ));
        return;
    }
    let store = SnapshotStore::new(&host.paths.root, project);
    let result = if undo {
        store.undo_last()
    } else {
        store.redo_last()
    };
    match result {
        Ok(id) => {
            app.clear_next_actions();
            app.status = "Ready".into();
            if undo {
                app.push_system(format!(
                    "Undid snapshot {id}. Files restored; use /redo to reapply."
                ));
            } else {
                app.push_system(format!(
                    "Redid snapshot {id}. Files reapplied; use /undo to revert."
                ));
            }
        }
        Err(e) => {
            let what = if undo { "Undo" } else { "Redo" };
            app.push_error(format!("{what} failed: {e}"));
        }
    }
}

fn display_attached_prompt(content: &str, images: usize) -> String {
    let mut out = if let Some((before, _)) = content.split_once("\n\n<attached_files>") {
        let trimmed = before.trim_end();
        if trimmed.is_empty() {
            "[attached files]".into()
        } else {
            format!("{trimmed} [attached files]")
        }
    } else {
        content.to_string()
    };
    if images > 0 {
        let tag = format!("[{} image{}]", images, if images == 1 { "" } else { "s" });
        if out.trim().is_empty() {
            out = tag;
        } else {
            out.push(' ');
            out.push_str(&tag);
        }
    }
    out
}

fn load_transcript(app: &mut App, session: &Session) {
    for message in session.context_messages() {
        match message {
            Message::User { content, images } => {
                if content.starts_with("Shell command:") {
                    app.push_system(content);
                } else if content.starts_with("[Compacted earlier conversation]") {
                    app.push_system("Earlier conversation was compacted.".into());
                } else {
                    app.push_user(display_attached_prompt(&content, images.len()));
                }
            }
            Message::Assistant { content, .. } => {
                if !content.trim().is_empty() {
                    app.push_assistant(content);
                }
            }
            Message::Tool { .. } => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resume_session(
    path: &Path,
    app: &mut App,
    agent: &mut Option<Agent>,
    session: &mut Session,
    host: &Host,
    project: &Path,
    ask_tx: &mpsc::UnboundedSender<PermissionPrompt>,
    yes: bool,
) -> Result<(), String> {
    if app.busy {
        return Err("Wait for the current turn before resuming a session.".into());
    }
    let loaded = Session::open(path).map_err(|e| format!("Could not open session: {e}"))?;
    let messages = loaded.context_messages();
    let mut next_agent = make_tui_agent(host, project, yes, ask_tx.clone(), app.mode);
    next_agent.messages = messages.clone();
    let label = session_label(&loaded);
    let title = title_of(path);
    let (tokens_in, tokens_out) = loaded.usage_totals();
    *session = loaded;
    *agent = Some(next_agent);
    app.prepare_session_switch();
    app.session = label;
    app.session_file = session.path.clone();
    app.set_usage(tokens_in, tokens_out);
    app.clear_transcript();
    app.push_system(format!(
        "Resumed session {} — {} ({} messages)",
        app.session,
        title,
        messages.len()
    ));
    load_transcript(app, session);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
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
    images: Vec<rambo_ai::ImageAttachment>,
) {
    if !host.settings.has_provider() {
        app.push_system("No provider configured. Run /connect to set one.".into());
        return;
    }
    if !host.settings.has_model() {
        app.push_system("No model selected. Run /model to choose one.".into());
        return;
    }
    let snapshots = SnapshotStore::new(&host.paths.root, &host.ctx.cwd);
    if let Err(e) = snapshots.snapshot("turn") {
        app.push_error(format!("Could not snapshot project before turn: {e}"));
        return;
    }
    let Some(mut a) = agent.take() else {
        app.push_system("Still running — wait for the current turn to finish.".into());
        return;
    };
    let mode_str = match app.mode {
        AgentMode::Build => "build",
        AgentMode::Plan => "plan",
    };
    let Some((role, resolved)) =
        super::configure_agent_for_prompt(host, &prompt, Some(mode_str), &mut a)
    else {
        *agent = Some(a);
        app.push_system("No model selected. Run /model to choose one.".into());
        return;
    };
    app.model = resolved.model.clone();
    app.context_limit = resolved.context_size;
    app.context_tokens = 0;
    app.clear_next_actions();
    app.focus_entry = None;
    app.search = None;
    app.composer_scroll = 0;
    app.queued_followups = 0;
    app.steering_count = 0;
    app.turn_started = Some(Instant::now());
    let _ = session.append_message(Message::user_with_images(prompt.clone(), images.clone()));
    let display = if display.trim().is_empty() && !images.is_empty() {
        format!("[{} image{}]", images.len(), if images.len() == 1 { "" } else { "s" })
    } else {
        display
    };
    app.push_user(display);
    app.busy = true;
    app.status = format!("Thinking… ({})", role.label());
    let ctx = host.ctx.clone();
    let tx = ev_tx.clone();
    let done = done_tx.clone();
    let (steer_tx, steer_rx) = mpsc::unbounded_channel::<String>();
    let (followup_tx, followup_rx) = mpsc::unbounded_channel::<String>();
    *active_turn = Some(ActiveTurn {
        steer_tx,
        followup_tx,
    });
    tokio::spawn(async move {
        let _ = a
            .run_with_steering_and_followup_images(
                &prompt,
                images,
                &ctx,
                Some(&tx),
                Some(steer_rx),
                Some(followup_rx),
            )
            .await;
        let _ = done.send(a);
    });
}

fn apply_shell_result(app: &mut App, session: &mut Session, res: shell::ShellResult) {
    let output = res.output.trim_end().to_string();
    if res.success {
        if output.is_empty() {
            app.push_system("(no output)".into());
        } else {
            app.push_system(output.clone());
        }
    } else if output.is_empty() {
        app.push_error(format!("exit code {}", res.exit_code));
    } else {
        app.push_error(format!("exit code {}: {output}", res.exit_code));
    }
    let stored = if output.is_empty() {
        format!(
            "Shell command: `{}`\nExit code: {}\nOutput: (no output)",
            res.command, res.exit_code
        )
    } else {
        format!(
            "Shell command: `{}`\nExit code: {}\nOutput:\n{output}",
            res.command, res.exit_code
        )
    };
    let _ = session.append_message(Message::user(stored));
    app.refresh_git();
    if !app.busy {
        app.status = "Ready".into();
    }
}

fn push_help(app: &mut App) {
    app.push_system(
        "Shortcuts: Enter send · Shift+Enter newline · Alt+Enter queue · Ctrl+V paste image · @file attach · Ctrl+F find · Ctrl+Y copy · Ctrl+E details · Ctrl+O expand · 1/2 next action · Ctrl+J jobs · Shift+Tab mode · Ctrl+X quit."
            .into(),
    );
    app.push_system(format!(
        "Commands: {}. Type / to autocomplete; Tab inserts, Enter runs.",
        app.commands
            .iter()
            .map(|c| format!("/{}", c.name))
            .collect::<Vec<_>>()
            .join(" ")
    ));
}

fn finalize_assistant_message(app: &mut App, final_text: String) {
    let idx = app
        .entries
        .iter()
        .rposition(|e| e.kind == app::EntryKind::Assistant);
    let had_final = !final_text.is_empty();
    let source = if had_final {
        final_text.clone()
    } else if let Some(i) = idx {
        app.entries[i].text.clone()
    } else {
        return;
    };
    if source.trim().is_empty() {
        return;
    }
    let (body, actions) = next_actions::extract_next_actions(&source);
    if !actions.is_empty() {
        app.next_actions = actions;
        app.next_open = false;
        app.next_selected = None;
        if let Some(i) = idx {
            if app.entries[i].text == source {
                app.entries[i].text = body;
            } else if app.entries[i].text.trim_end().ends_with(source.trim_end()) {
                app.entries[i].text = body;
            }
        } else if !body.trim().is_empty() {
            app.push_assistant(body);
        }
        return;
    }
    if had_final && !matches!(app.entries.last(), Some(e) if e.kind == app::EntryKind::Assistant) {
        app.push_assistant(final_text);
    }
}

fn apply_agent_event(app: &mut App, session: &mut Session, ev: AgentEvent) {
    match ev {
        AgentEvent::TextDelta(d) => app.assistant_delta(&d),
        AgentEvent::TurnEnd { usage } => {
            app.add_usage(usage.input_tokens, usage.output_tokens);
            app.context_tokens = usage.input_tokens;
            let _ = session.append_usage(
                "turn",
                "default",
                &app.model,
                usage.input_tokens,
                usage.output_tokens,
            );
        }
        AgentEvent::ThinkingDelta(_) => app.status = "Thinking…".into(),
        AgentEvent::ToolStart {
            id,
            name,
            arguments,
            ..
        } => {
            app.status = format!("Tool {name}");
            let summary = tool_summary::format_call(&name, &arguments);
            let detail = tool_summary::preview(&name, &arguments);
            app.push_tool_call(id, summary, detail);
        }
        AgentEvent::ToolEnd {
            id,
            name,
            is_error,
            content,
            ..
        } => {
            app.push_tool_end_with_content(&id, &name, is_error, Some(&content));
            app.status = if is_error {
                format!("{name} error")
            } else {
                format!("{name} ok")
            };
        }
        AgentEvent::Subagent { call_id, progress } => {
            if let Some(status) = subagent::apply(app, call_id.as_deref(), progress) {
                app.status = status;
            }
        }
        AgentEvent::ProviderFallback { from, to, error } => {
            app.push_system(format!("Fallback {from} → {to}: {error}"));
        }
        AgentEvent::VerifyFailed(msg) => app.push_system(format!("Verify failed: {msg}")),
        AgentEvent::Compacted {
            before_tokens,
            after_tokens,
        } => {
            app.push_system(format!(
                "Context compacted {before_tokens} → {after_tokens}"
            ));
        }
        AgentEvent::Error(e) => app.push_error(e),
        AgentEvent::InstallRequested { tool, command } => {
            app.push_system(format!("Install {tool}: {command}"));
        }
        AgentEvent::Done { final_text } => finalize_assistant_message(app, final_text),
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
    let always = Arc::new(Mutex::new(HashSet::new()));
    let tools = tui_tools(
        host.tools.clone(),
        host.settings.permissions.clone(),
        yes || host.settings.auto_approve,
        ask_tx,
        mode,
        always,
    );
    let mut agent = Agent::new(provider, model, prompt).with_tools(tools);
    if mode == AgentMode::Build {
        agent.verify = Some(Arc::new(rambo_host::verify::ProjectVerify::new(
            project.to_path_buf(),
        )));
    }
    agent
}

fn tui_tools(
    tools: Vec<Arc<dyn Tool>>,
    rules: Vec<PermissionRule>,
    yes: bool,
    ask_tx: mpsc::UnboundedSender<PermissionPrompt>,
    mode: AgentMode,
    always: Arc<Mutex<HashSet<String>>>,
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
            always: always.clone(),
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
    always: Arc<Mutex<HashSet<String>>>,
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
        if self.mode == AgentMode::Plan
            && name == "task"
            && args
                .get("mode")
                .and_then(|v| v.as_str())
                .map(|m| m.trim().eq_ignore_ascii_case("build"))
                .unwrap_or(false)
        {
            return ToolResult::err("permission denied: task build is unavailable in PLAN mode");
        }
        let (action, resource) = classify_tool(&name, args);
        let mut decision = decide(&self.rules, &action, &resource);
        if self.mode == AgentMode::Plan && action == "shell" && decision == Decision::Allow {
            decision = Decision::Ask;
        }
        if decision == Decision::Allow && self.always.lock().unwrap().contains(&name) {
            return self.inner.execute(args, ctx).await;
        }
        match decision {
            Decision::Allow => self.inner.execute(args, ctx).await,
            Decision::Deny => ToolResult::err(format!("permission denied: {name}")),
            Decision::Ask => {
                if self.yes || self.always.lock().unwrap().contains(&name) {
                    return self.inner.execute(args, ctx).await;
                }
                let (tx, rx) = oneshot::channel();
                let prompt = PermissionPrompt {
                    tool: name.clone(),
                    detail: tool_summary::permission_detail(&name, &action, &resource, args),
                    respond: tx,
                };
                if self.ask_tx.send(prompt).is_err() {
                    return ToolResult::err(format!("permission dialog unavailable: {name}"));
                }
                match rx.await {
                    Ok(PermissionDecision::Allow) => self.inner.execute(args, ctx).await,
                    Ok(PermissionDecision::Always) => {
                        self.always.lock().unwrap().insert(name.clone());
                        self.inner.execute(args, ctx).await
                    }
                    _ => ToolResult::err(format!("permission denied: {name}")),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{build_feedback_url, redact_error_tail};

    #[test]
    fn redacts_secrets_and_truncates() {
        let input = "api_key=sk-abcdef1234567890 token=hunter2 Bearer abc.def.ghi\nok";
        let out = redact_error_tail(input, 200);
        assert!(!out.contains("sk-abcdef1234567890"));
        assert!(!out.contains("hunter2"));
        assert!(!out.contains("abc.def.ghi"));
        assert!(out.contains("[REDACTED]"));
        assert!(out.contains("ok"));

        let long = "x".repeat(50);
        let truncated = redact_error_tail(&long, 10);
        assert!(truncated.contains("...[truncated]"));
    }

    #[test]
    fn feedback_url_includes_redacted_error() {
        let url = build_feedback_url(
            "crash on save",
            "0.2603.0",
            "build",
            "gpt-test",
            "default",
            Some("tool shell failed: token=secret123"),
        );
        assert!(url.starts_with("https://github.com/besoeasy/rambo/issues/new?"));
        assert!(url.contains("crash%20on%20save"));
        assert!(!url.contains("secret123"));
        assert!(url.contains("Last%20error"));
    }
}
