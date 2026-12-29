use clap::{Parser, Subcommand};
use rambo_agent::{Agent, AgentEvent, Tool};
use rambo_ai::{FallbackProvider, OpenAiProvider, Provider};
use rambo_host::permissions::{classify_tool, decide, Decision};
use rambo_host::{Host, Paths, Settings, TrustStore, default_project, ensure_project};
use rambo_session::{Session, list_sessions, session_dir, title_of};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Parser)]
#[command(name = "rambo", version, about = "Rambo: Linux AI agent CLI + local API")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run one prompt and print the final answer
    Run {
        prompt: String,
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long)]
        session: Option<PathBuf>,
        #[arg(long)]
        yes: bool,
    },
    /// Interactive terminal chat
    Chat {
        #[arg(long)]
        project: Option<PathBuf>,
        #[arg(long)]
        session: Option<PathBuf>,
        #[arg(long)]
        yes: bool,
    },
    /// List sessions for a project
    Sessions {
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Show or set config values
    Config {
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        base_url: Option<String>,
        #[arg(long)]
        api_key: Option<String>,
        #[arg(long)]
        auto_approve: Option<bool>,
    },
    /// Start local HTTP API server (SSE events)
    Serve {
        #[arg(long, default_value = "127.0.0.1:7337")]
        addr: String,
    },
}

fn resolve_project(project: Option<PathBuf>) -> PathBuf {
    let p = project.unwrap_or_else(|| {
        let settings = Settings::load(&Paths::default());
        let p = settings.default_project.trim();
        if p.is_empty() { default_project() } else { PathBuf::from(p) }
    });
    ensure_project(&p).unwrap_or_else(|_| {
        let _ = std::fs::create_dir_all(&p);
        p
    })
}

fn provider_from_settings(host: &Host) -> Arc<dyn Provider> {
    let chain = host.settings.provider_chain(&host.paths);
    let entries: Vec<rambo_ai::ChainEntry> = chain
        .into_iter()
        .map(|p| rambo_ai::ChainEntry {
            name: p.name,
            model: p.model,
            provider: Arc::new(OpenAiProvider::new(p.base_url, p.api_key)) as Arc<dyn Provider>,
        })
        .collect();
    Arc::new(FallbackProvider::new(entries)) as Arc<dyn Provider>
}

fn model_from_settings(host: &Host) -> String {
    host.settings
        .provider_chain(&host.paths)
        .first()
        .map(|p| p.model.clone())
        .unwrap_or_else(|| host.settings.model.clone())
}

fn open_or_create_session(project: &Path, paths: &Paths, session: Option<PathBuf>) -> Session {
    if let Some(p) = session {
        if let Ok(s) = Session::open(&p) { return s; }
    }
    let dir = session_dir(&paths.root, project);
    if let Some(p) = list_sessions(&paths.root, project).into_iter().next() {
        if let Ok(s) = Session::open(&p) { return s; }
    }
    Session::create(&dir, project).unwrap_or_else(|_| Session::create_in_memory(project.to_string_lossy().into_owned()))
}

fn print_event(ev: &AgentEvent) {
    match ev {
        AgentEvent::TextDelta(d) => { print!("{d}"); let _ = io::stdout().flush(); }
        AgentEvent::ToolStart { name, .. } => eprintln!("\n[tool] {name} ..."),
        AgentEvent::ToolEnd { name, is_error, .. } => eprintln!("[tool] {name} {}", if *is_error { "error" } else { "ok" }),
        AgentEvent::ProviderFallback { from, to, error } => eprintln!("[fallback] {from} -> {to} ({error})"),
        AgentEvent::VerifyFailed(msg) => eprintln!("[verify] {msg}"),
        AgentEvent::Compacted { before_tokens, after_tokens } => eprintln!("[context] compacted {before_tokens} -> {after_tokens}"),
        AgentEvent::Error(e) => eprintln!("[error] {e}"),
        AgentEvent::Done { .. } => println!(),
        _ => {}
    }
}

fn make_agent(host: &Host, project: &Path) -> Agent {
    let provider = provider_from_settings(host);
    let model = model_from_settings(host);
    let prompt = format!("{}\n\n## Active mode\nMode: BUILD. Implement changes directly, verify them, and keep edits minimal and correct.\n", host.system_prompt());
    let mut agent = Agent::new(provider, model, prompt).with_tools(host.tools.clone());
    agent.verify = Some(Arc::new(rambo_host::verify::ProjectVerify::new(project.to_path_buf())));
    agent
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match cli.command {
        Commands::Config { model, base_url, api_key, auto_approve } => cmd_config(model, base_url, api_key, auto_approve),
        Commands::Sessions { project } => cmd_sessions(project),
        Commands::Run { prompt, project, session, yes } => cmd_run(prompt, project, session, yes).await,
        Commands::Chat { project, session, yes } => cmd_chat(project, session, yes).await,
        Commands::Serve { addr } => cmd_serve(addr).await,
    }
}

fn cmd_config(model: Option<String>, base_url: Option<String>, api_key: Option<String>, auto_approve: Option<bool>) {
    let paths = Paths::default();
    let mut s = Settings::load(&paths);
    let mut changed = false;
    if let Some(v) = model { s.model = v.clone(); if let Some(p)=s.providers.first_mut(){p.model=v;} changed=true; }
    if let Some(v) = base_url { s.base_url = v.clone(); if let Some(p)=s.providers.first_mut(){p.base_url=v;} changed=true; }
    if let Some(v) = api_key { s.api_key = Some(v.clone()); if let Some(p)=s.providers.first_mut(){p.api_key=Some(v);} changed=true; }
    if let Some(v) = auto_approve { s.auto_approve = v; changed=true; }
    if changed { s.save(&paths).expect("save settings"); }
    println!("model={}", s.model);
    println!("base_url={}", s.base_url);
    println!("api_key={}", if s.api_key.as_deref().unwrap_or("").is_empty() { "(not set)" } else { "(set)" });
    println!("auto_approve={}", s.auto_approve);
    println!("settings={}", paths.settings_file().display());
}

fn cmd_sessions(project: Option<PathBuf>) {
    let project = resolve_project(project);
    let paths = Paths::default();
    let sessions = list_sessions(&paths.root, &project);
    if sessions.is_empty() {
        println!("No sessions for {}", project.display());
        return;
    }
    for p in sessions {
        let title = title_of(&p);
        println!("{}\t{}", p.display(), title);
    }
}

fn wrap_tools(tools: Vec<Arc<dyn Tool>>, host: &Host, yes: bool) -> Vec<Arc<dyn Tool>> {
    struct CliPermTool { inner: Arc<dyn Tool>, rules: Vec<rambo_host::permissions::PermissionRule>, yes: bool }
    #[async_trait::async_trait]
    impl Tool for CliPermTool {
        fn def(&self) -> rambo_ai::ToolDef { self.inner.def() }
        fn sequential(&self) -> bool { self.inner.sequential() }
        async fn execute(&self, args: &serde_json::Value, ctx: &rambo_agent::ToolContext) -> rambo_agent::ToolResult {
            let name = self.inner.def().name;
            let decision = decide(&self.rules, &classify_tool(&name, args).0, &classify_tool(&name, args).1);
            match decision {
                Decision::Allow => self.inner.execute(args, ctx).await,
                Decision::Deny => rambo_agent::ToolResult::err(format!("permission denied: {name}")),
                Decision::Ask => {
                    if self.yes {
                        return self.inner.execute(args, ctx).await;
                    }
                    eprintln!("[permission] allow {name}? [y/N/a] ");
                    let mut line = String::new();
                    if io::stdin().read_line(&mut line).is_err() { return rambo_agent::ToolResult::err("permission denied"); }
                    match line.trim().to_lowercase().as_str() {
                        "y" | "yes" | "a" | "always" => self.inner.execute(args, ctx).await,
                        _ => rambo_agent::ToolResult::err(format!("permission denied: {name}")),
                    }
                }
            }
        }
    }
    let rules = host.settings.permissions.clone();
    tools.into_iter().map(|t| Arc::new(CliPermTool { inner: t, rules: rules.clone(), yes }) as Arc<dyn Tool>).collect()
}

async fn load_host(project: &Path) -> Host {
    let paths = Paths::default();
    let trusted = TrustStore::load(&paths).is_trusted(project);
    Host::load(paths, project, trusted).await
}

async fn cmd_run(prompt: String, project: Option<PathBuf>, session: Option<PathBuf>, yes: bool) {
    let project = resolve_project(project);
    let mut host = load_host(&project).await;
    host.tools = wrap_tools(host.tools.clone(), &host, yes || host.settings.auto_approve);
    let mut sess = open_or_create_session(&project, &host.paths, session);
    let mut agent = make_agent(&host, &project);
    agent.messages = sess.context_messages();
    let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
    let printer = tokio::spawn(async move { while let Some(ev) = rx.recv().await { print_event(&ev); } });
    let _ = agent.run(&prompt, &host.ctx, Some(&tx)).await;
    drop(tx);
    let _ = printer.await;
    // persist messages added after seed? agent.messages contains full history; easiest to save by reopening as fresh write not ideal.
    // Minimal: append user+assistant final from this run by scanning tail.
    let _ = sess.append_message(rambo_ai::Message::User { content: prompt });
    // final answer is last assistant in agent.messages
    if let Some(rambo_ai::Message::Assistant { content, tool_calls }) = agent.messages.iter().rev().find(|m| matches!(m, rambo_ai::Message::Assistant { .. })).cloned() {
        let _ = sess.append_message(rambo_ai::Message::Assistant { content, tool_calls });
    }
}

async fn cmd_chat(project: Option<PathBuf>, session: Option<PathBuf>, yes: bool) {
    let project = resolve_project(project);
    let mut host = load_host(&project).await;
    host.tools = wrap_tools(host.tools.clone(), &host, yes || host.settings.auto_approve);
    let mut sess = open_or_create_session(&project, &host.paths, session);
    eprintln!("Rambo chat — project {}", project.display());
    eprintln!("Session: {}", sess.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "(memory)".into()));
    eprintln!("Commands: /exit /new /sessions /help");
    let mut agent = make_agent(&host, &project);
    agent.messages = sess.context_messages();
    loop {
        eprint!("\n> ");
        let _ = io::stderr().flush();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_err() { break; }
        let input = line.trim();
        if input.is_empty() { continue; }
        match input {
            "/exit" | "/quit" => break,
            "/new" => {
                let dir = session_dir(&host.paths.root, &project);
                sess = Session::create(&dir, &project).unwrap_or_else(|_| Session::create_in_memory(project.to_string_lossy().into_owned()));
                agent = make_agent(&host, &project);
                agent.messages.clear();
                eprintln!("[new session] {}", sess.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                continue;
            }
            "/sessions" => { cmd_sessions(Some(project.clone())); continue; }
            "/help" => { eprintln!("/exit /new /sessions /help"); continue; }
            _ => {}
        }
        let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
        let printer = tokio::spawn(async move { while let Some(ev) = rx.recv().await { print_event(&ev); } });
        let _ = sess.append_message(rambo_ai::Message::User { content: input.to_string() });
        let _ = agent.run(input, &host.ctx, Some(&tx)).await;
        drop(tx);
        let _ = printer.await;
        if let Some(rambo_ai::Message::Assistant { content, tool_calls }) = agent.messages.iter().rev().find(|m| matches!(m, rambo_ai::Message::Assistant { .. })).cloned() {
            let _ = sess.append_message(rambo_ai::Message::Assistant { content, tool_calls });
        }
    }
}

#[derive(Deserialize)]
struct ServePromptReq {
    project: Option<String>,
    session: Option<String>,
    prompt: String,
    yes: Option<bool>,
}
#[derive(Serialize)]
struct ApiError { error: String }
#[derive(Serialize)]
struct SessionInfo { path: String, title: String }

async fn cmd_serve(addr: String) {
    use axum::{routing::{get, post}, Router, Json, extract::Query};
    use axum::response::sse::{Event, Sse};
    use std::convert::Infallible;
    use futures_util::stream::Stream;

    async fn health() -> Json<serde_json::Value> { Json(serde_json::json!({"ok":true,"name":"rambo"})) }

    #[derive(Deserialize)]
    struct SessionsQuery { project: Option<String> }
    async fn sessions(Query(q): Query<SessionsQuery>) -> Json<serde_json::Value> {
        let project = resolve_project(q.project.map(PathBuf::from));
        let paths = Paths::default();
        let items: Vec<SessionInfo> = list_sessions(&paths.root, &project).into_iter().map(|p| SessionInfo { title: title_of(&p), path: p.display().to_string() }).collect();
        Json(serde_json::json!({"project": project, "sessions": items}))
    }

    async fn create_session(Json(body): Json<SessionsQuery>) -> Json<serde_json::Value> {
        let project = resolve_project(body.project.map(PathBuf::from));
        let paths = Paths::default();
        let dir = session_dir(&paths.root, &project);
        let sess = Session::create(&dir, &project).unwrap_or_else(|_| Session::create_in_memory(project.to_string_lossy().into_owned()));
        Json(serde_json::json!({"project": project, "session": sess.path.map(|p| p.display().to_string())}))
    }

    async fn prompt(Json(req): Json<ServePromptReq>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
        let project = resolve_project(req.project.map(PathBuf::from));
        let session_path = req.session.map(PathBuf::from);
        let yes = req.yes.unwrap_or(false);
        let prompt = req.prompt;
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut host = load_host(&project).await;
            host.tools = wrap_tools(host.tools.clone(), &host, yes || host.settings.auto_approve);
            let mut sess = open_or_create_session(&project, &host.paths, session_path);
            let mut agent = make_agent(&host, &project);
            agent.messages = sess.context_messages();
            let (atx, mut arx) = mpsc::unbounded_channel::<AgentEvent>();
            let tx2 = tx.clone();
            let forward = tokio::spawn(async move {
                while let Some(ev) = arx.recv().await {
                    let payload = match &ev {
                        AgentEvent::TextDelta(d) => serde_json::json!({"type":"text_delta","text":d}),
                        AgentEvent::ThinkingDelta(d) => serde_json::json!({"type":"thinking_delta","text":d}),
                        AgentEvent::ToolStart { name, arguments, .. } => serde_json::json!({"type":"tool_start","name":name,"args":arguments}),
                        AgentEvent::ToolEnd { name, is_error, content, .. } => serde_json::json!({"type":"tool_end","name":name,"is_error":is_error,"content":content}),
                        AgentEvent::ProviderFallback { from,to,error } => serde_json::json!({"type":"fallback","from":from,"to":to,"error":error}),
                        AgentEvent::VerifyFailed(msg) => serde_json::json!({"type":"verify_failed","message":msg}),
                        AgentEvent::Done { final_text } => serde_json::json!({"type":"done","final_text":final_text}),
                        AgentEvent::Error(e) => serde_json::json!({"type":"error","error":e}),
                        AgentEvent::Compacted { before_tokens, after_tokens } => serde_json::json!({"type":"compacted","before":before_tokens,"after":after_tokens}),
                        _ => continue,
                    };
                    let _ = tx2.send(payload.to_string());
                }
            });
            let _ = sess.append_message(rambo_ai::Message::User { content: prompt.clone() });
            let _ = agent.run(&prompt, &host.ctx, Some(&atx)).await;
            drop(atx);
            let _ = forward.await;
            if let Some(rambo_ai::Message::Assistant { content, tool_calls }) = agent.messages.iter().rev().find(|m| matches!(m, rambo_ai::Message::Assistant { .. })).cloned() {
                let _ = sess.append_message(rambo_ai::Message::Assistant { content, tool_calls });
            }
            let _ = tx.send(serde_json::json!({"type":"session_saved","session":sess.path.map(|p| p.display().to_string())}).to_string());
        });

        let stream = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|msg| (Ok::<_, Infallible>(Event::default().data(msg)), rx))
        });
        Sse::new(stream)
    }

    let app = Router::new()
        .route("/health", get(health))
        .route("/sessions", get(sessions).post(create_session))
        .route("/sessions/prompt", post(prompt));

    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    eprintln!("rambo serve listening on http://{addr}");
    axum::serve(listener, app).await.expect("serve");
}
