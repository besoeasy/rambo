mod serve;
mod tui;
mod updater;

use clap::{Parser, Subcommand};
use rambo_agent::{Agent, AgentEvent, Tool};
use rambo_ai::{FallbackProvider, OpenAiProvider, Provider};
use rambo_host::permissions::{classify_tool, decide, Decision};
use rambo_host::config::{ModelRole, ResolvedModel};
use rambo_host::{Host, Paths, Settings, TrustStore, default_project, ensure_project};
use rambo_session::{Session, list_sessions, session_dir, title_of};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

pub(crate) const VERSION: &str = env!("RAMBO_VERSION");

#[derive(Parser)]
#[command(
    name = "rambo",
    version = crate::VERSION,
    about = "A native AI coding agent for Linux"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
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
        /// Allow binding to non-loopback addresses (requires RAMBO_API_TOKEN)
        #[arg(long)]
        allow_remote: bool,
    },
}

fn resolve_project(project: Option<PathBuf>) -> PathBuf {
    let p = project.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| default_project()));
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

fn provider_for_resolved(host: &Host, resolved: &ResolvedModel) -> Arc<dyn Provider> {
    let selected = &resolved.provider;
    let mut entries = vec![rambo_ai::ChainEntry {
        name: selected.name.clone(),
        model: resolved.model.clone(),
        provider: Arc::new(OpenAiProvider::new(
            selected.base_url.clone(),
            selected.api_key.clone(),
        )) as Arc<dyn Provider>,
    }];
    for p in host.settings.provider_chain(&host.paths) {
        if p.base_url == selected.base_url && p.name == selected.name {
            continue;
        }
        entries.push(rambo_ai::ChainEntry {
            name: p.name,
            model: p.model,
            provider: Arc::new(OpenAiProvider::new(p.base_url, p.api_key)) as Arc<dyn Provider>,
        });
    }
    Arc::new(FallbackProvider::new(entries)) as Arc<dyn Provider>
}

pub(crate) fn configure_agent_for_role(
    host: &Host,
    role: ModelRole,
    agent: &mut Agent,
) -> Option<ResolvedModel> {
    let resolved = host.settings.resolved_for_role(role, &host.paths)?;
    agent.provider = provider_for_resolved(host, &resolved);
    agent.model = resolved.model.clone();
    if let Some(ctx) = resolved.context_size {
        agent.compact_after_tokens = ((ctx as usize * 3) / 5).max(4000);
    }
    Some(resolved)
}

pub(crate) fn configure_agent_for_prompt(
    host: &Host,
    prompt: &str,
    mode: Option<&str>,
    agent: &mut Agent,
) -> Option<(ModelRole, ResolvedModel)> {
    let role = rambo_host::routing::select_role(prompt, mode);
    let resolved = configure_agent_for_role(host, role, agent)?;
    Some((role, resolved))
}

fn model_from_settings(host: &Host) -> String {
    host.settings.primary_model()
}

fn open_or_create_session(project: &std::path::Path, paths: &Paths, session: Option<PathBuf>) -> Session {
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
        AgentEvent::TurnEnd { usage } => eprintln!("[tokens] input={} output={}", usage.input_tokens, usage.output_tokens),
        AgentEvent::Error(e) => eprintln!("[error] {e}"),
        AgentEvent::Done { .. } => println!(),
        _ => {}
    }
}

fn make_agent(host: &Host, project: &std::path::Path) -> Agent {
    let provider = provider_from_settings(host);
    let model = model_from_settings(host);
    let prompt = format!("{}\n\n## Active mode\nMode: BUILD. Implement changes directly, verify them, and keep edits minimal and correct.\n", host.system_prompt());
    let mut agent = Agent::new(provider, model, prompt).with_tools(host.tools.clone());
    agent.verify = Some(Arc::new(rambo_host::verify::ProjectVerify::new(project.to_path_buf())));
    agent
}

#[tokio::main]
async fn main() {
    updater::apply_pending_and_reexec(VERSION);
    let cli = Cli::parse();
    let _ = updater::check_and_stage(VERSION).await;
    match cli.command.unwrap_or(Commands::Chat { project: None, session: None, yes: false }) {
        Commands::Config { model, base_url, api_key, auto_approve } => cmd_config(model, base_url, api_key, auto_approve),
        Commands::Sessions { project } => cmd_sessions(project),
        Commands::Run { prompt, project, session, yes } => cmd_run(prompt, project, session, yes).await,
        Commands::Chat { project, session, yes } => {
            if let Err(e) = tui::run(project, session, yes).await {
                eprintln!("tui error: {e}");
            }
        }
        Commands::Serve { addr, allow_remote } => serve::serve(addr, allow_remote).await,
    }
}

fn cmd_config(model: Option<String>, base_url: Option<String>, api_key: Option<String>, auto_approve: Option<bool>) {
    let paths = Paths::default();
    let mut s = Settings::load(&paths);
    let mut changed = false;
    if model.is_some() || base_url.is_some() || api_key.is_some() {
        if s.providers.is_empty() {
            s.providers.push(rambo_host::config::ProviderConfig {
                name: "Default".into(),
                base_url: base_url.clone().unwrap_or_else(|| "https://api.openai.com/v1".into()),
                api_key: api_key.clone(),
                model: model.clone().unwrap_or_default(),
                priority: 100,
                enabled: true,
            });
        } else {
            let p = &mut s.providers[0];
            if let Some(v) = model.clone() { p.model = v; }
            if let Some(v) = base_url.clone() { p.base_url = v; }
            if let Some(v) = api_key.clone() { p.api_key = Some(v); }
        }
        changed = true;
    }
    if let Some(v) = auto_approve { s.auto_approve = v; changed = true; }
    if changed { s.save(&paths).expect("save settings"); }
    let active = s.active_provider();
    println!("model={}", active.model);
    println!("base_url={}", active.base_url);
    println!("api_key={}", if active.api_key.as_deref().unwrap_or("").is_empty() { "(not set)" } else { "(set)" });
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
                    if self.yes { return self.inner.execute(args, ctx).await; }
                    eprintln!("[permission] allow {name}? [y/N] ");
                    let mut line = String::new();
                    if io::stdin().read_line(&mut line).is_err() { return rambo_agent::ToolResult::err("permission denied"); }
                    match line.trim().to_lowercase().as_str() {
                        "y" | "yes" => self.inner.execute(args, ctx).await,
                        _ => rambo_agent::ToolResult::err(format!("permission denied: {name}")),
                    }
                }
            }
        }
    }
    let rules = host.settings.permissions.clone();
    tools.into_iter().map(|t| Arc::new(CliPermTool { inner: t, rules: rules.clone(), yes }) as Arc<dyn Tool>).collect()
}

async fn load_host(project: &std::path::Path) -> Host {
    let paths = Paths::default();
    let trusted = TrustStore::load(&paths).is_trusted(project);
    Host::load(paths, project, trusted).await
}

async fn cmd_run(prompt: String, project: Option<PathBuf>, session: Option<PathBuf>, yes: bool) {
    let project = resolve_project(project);
    let mut host = load_host(&project).await;
    if !host.settings.has_provider() {
        eprintln!("No provider configured. Run `rambo` and use /connect to set one.");
        return;
    }
    if !host.settings.has_model() {
        eprintln!("No model selected. Run `rambo` and use /model to choose one.");
        return;
    }
    host.ctx.subagent = Some(host.subagent_runner(yes));
    host.tools = wrap_tools(host.tools.clone(), &host, yes || host.settings.auto_approve);
    let mut sess = open_or_create_session(&project, &host.paths, session);
    let mut agent = make_agent(&host, &project);
    if configure_agent_for_prompt(&host, &prompt, Some("build"), &mut agent).is_none() {
        eprintln!("No model selected. Run `rambo` and use /model to choose one.");
        return;
    }
    agent.messages = sess.context_messages();
    let expanded = match crate::tui::attachments::expand_with_images(&project, &prompt) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<AgentEvent>();
    let printer = tokio::spawn(async move { while let Some(ev) = rx.recv().await { print_event(&ev); } });
    let _ = sess.append_message(rambo_ai::Message::user_with_images(
        expanded.text.clone(),
        expanded.images.clone(),
    ));
    let _ = agent.run_with_images(&expanded.text, expanded.images, &host.ctx, Some(&tx)).await;
    drop(tx);
    let _ = printer.await;
    if let Some(rambo_ai::Message::Assistant { content, tool_calls }) = agent.messages.iter().rev().find(|m| matches!(m, rambo_ai::Message::Assistant { .. })).cloned() {
        let _ = sess.append_message(rambo_ai::Message::Assistant { content, tool_calls });
    }
}

