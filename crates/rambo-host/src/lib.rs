//! Rambo host: paths, settings, permissions, trust, skills, prompt, plugins, MCP.

pub mod config;
pub mod formatter;
pub mod lsp;
pub mod mcp;
pub mod models;
pub mod permissions;
pub mod plugins;
pub mod prompt;
pub mod prompts;
pub mod routing;
pub mod skills;
pub mod snapshots;
pub mod subagent;
pub mod verify;

pub use config::{Paths, Settings, TrustStore};
use rambo_agent::{Agent, AgentEvent, Tool, ToolContext};
use rambo_ai::Provider;
use rambo_tools::system::{HostTool, scan_host_tools};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Host {
    pub paths: Paths,
    pub settings: Settings,
    pub trust: TrustStore,
    pub ctx: ToolContext,
    pub tools: Vec<Arc<dyn Tool>>,
    pub inventory: Vec<HostTool>,
    pub skills: Vec<skills::Skill>,
    pub prompts: Vec<prompts::PromptCommand>,
    pub diagnostics: Vec<String>,
    pub lsp: Arc<lsp::LspManager>,
    /// Cached layered base prompt (core/global/project/skills/env);
    /// repo map is appended fresh on every `system_prompt()` call.
    system_prompt_cache: std::cell::RefCell<Option<(String, String)>>,
}

pub fn bundled_bin_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(p) = std::env::var("RAMBO_BUNDLED_BIN") {
        for part in p.split(':') {
            if !part.is_empty() {
                v.push(PathBuf::from(part));
            }
        }
    }
    let appdir = std::env::var_os("APPDIR").map(PathBuf::from);
    if let Some(a) = appdir {
        let p = a.join("usr/lib/rambo/bin");
        if p.is_dir() {
            v.push(p);
        }
    }
    for p in ["/usr/lib/rambo/bin", "/opt/rambo/bin"] {
        let p = PathBuf::from(p);
        if p.is_dir() {
            v.push(p);
        }
    }
    v
}

pub fn bundled_python() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RAMBO_PYTHON") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(a) = std::env::var_os("APPDIR") {
        let p = PathBuf::from(a).join("usr/lib/rambo/python/bin/python3");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

impl Host {
    /// Load configuration and discover tools for a project directory.
    pub async fn load(paths: Paths, project: &Path, project_trusted: bool) -> Self {
        let settings = Settings::load(&paths);
        let trust = TrustStore::load(&paths);
        let mut extra_bin = bundled_bin_dirs();
        let tools_bin = paths.tools_bin_dir();
        if tools_bin.is_dir() {
            extra_bin.push(tools_bin);
        }
        let lsp_manager = Arc::new(lsp::LspManager::new());
        let mut ctx = ToolContext::new(project);
        ctx.extra_bin = extra_bin;
        ctx.diagnostics = Some(lsp_manager.clone());
        ctx.formatter = Some(Arc::new(formatter::FormatterManager::new(project)));
        ctx.rambo_home = paths.root.clone();
        let terminal_manager = Arc::new(rambo_tools::terminal::TerminalManager::new());
        ctx.terminals = Some(terminal_manager.clone());
        let mut tools = rambo_tools::default_tools_with_terminal(terminal_manager);
        tools.push(Arc::new(rambo_tools::task::TaskTool));
        let mut diagnostics = Vec::new();

        let mut plugin_dirs: Vec<PathBuf> = vec![paths.plugins_dir()];
        if project_trusted {
            plugin_dirs.push(project.join(".rambo").join("plugins"));
        }
        let py = bundled_python();
        let loaded = plugins::load_plugins(&plugin_dirs, py.as_deref()).await;
        tools.extend(loaded.tools);
        diagnostics.extend(loaded.diagnostics);

        let mut mcp_paths: Vec<PathBuf> = vec![paths.root.join("mcp.json")];
        if project_trusted {
            mcp_paths.push(project.join(".rambo").join("mcp.json"));
        }
        let (mcp_tools, mcp_diag) = mcp::load_mcp_tools(&mcp_paths).await;
        tools.extend(mcp_tools);
        diagnostics.extend(mcp_diag);

        let inventory = scan_host_tools(&ctx);
        let skills = skills::load_skills(&paths.root, project, project_trusted);
        let prompt_commands = prompts::load_prompt_commands(&paths, project, project_trusted);

        let mut host = Self {
            paths,
            settings,
            trust,
            ctx,
            tools,
            inventory,
            skills,
            prompts: prompt_commands,
            diagnostics,
            lsp: lsp_manager,
            system_prompt_cache: std::cell::RefCell::new(None),
        };
        host.ctx.subagent = Some(host.subagent_runner(false));
        host
    }

    /// Build a runner for the `task` tool from the current host settings and
    /// raw tools. `yes` auto-approves child permission prompts; settings
    /// `auto_approve` is honored too.
    pub fn subagent_runner(&self, yes: bool) -> Arc<dyn rambo_agent::SubagentRunner> {
        self.subagent_runner_with_progress(yes, None)
    }

    /// Like `subagent_runner`, forwarding live child progress as
    /// `AgentEvent::Subagent` events on `progress`.
    pub fn subagent_runner_with_progress(
        &self,
        yes: bool,
        progress: Option<tokio::sync::mpsc::UnboundedSender<AgentEvent>>,
    ) -> Arc<dyn rambo_agent::SubagentRunner> {
        let mut base_ctx = self.ctx.clone();
        base_ctx.question = None;
        base_ctx.subagent = None;
        Arc::new(subagent::HostSubagentRunner::new(
            self.paths.clone(),
            self.settings.clone(),
            self.tools.clone(),
            self.system_prompt(),
            base_ctx,
            yes || self.settings.auto_approve,
            progress,
        ))
    }

    /// Layered base prompt is assembled once and cached (stable prefix
    /// for provider prompt caching); call `invalidate_system_prompt`
    /// after project/skills/settings changes. Repo map stays fresh.
    pub fn system_prompt(&self) -> String {
        // Fingerprint detects AGENTS.md edits between runs (stat only);
        // skills signature covers reloads not triggered via load_project.
        let mut fp = prompt::instructions_fingerprint(&self.ctx.cwd);
        for s in &self.skills {
            fp.push_str(&format!("{}@{};", s.name, s.path.display()));
        }
        let base = {
            let mut cache = self.system_prompt_cache.borrow_mut();
            match &*cache {
                Some((cf, c)) if *cf == fp => c.clone(),
                _ => {
                    let built = prompt::build_system_prompt(&self.ctx.cwd, &self.skills);
                    *cache = Some((fp, built.clone()));
                    built
                }
            }
        };
        let mut p = base;
        let map = rambo_tools::repo_map::build_repo_map(&self.ctx.cwd, 60);
        let map = if map.len() > 12000 { map.chars().take(12000).collect::<String>() + "
...[truncated]" } else { map };
        p.push_str("\n## Repo map (tree-sitter, compact)\nUse this for orientation; use read/lsp_definition/references for detail.\n");
        p.push_str(&map);
        p
    }

    pub fn invalidate_system_prompt(&self) {
        *self.system_prompt_cache.borrow_mut() = None;
    }

    pub fn agent(&self, provider: Arc<dyn Provider>, model: impl Into<String>) -> Agent {
        let prompt = self.system_prompt();
        let mut agent = Agent::new(provider, model, prompt).with_tools(self.tools.clone());
        agent.verify = Some(Arc::new(verify::ProjectVerify::new(self.ctx.cwd.clone())));
        agent
    }

    pub fn rescan_inventory(&mut self) {
        self.inventory = scan_host_tools(&self.ctx);
    }

    /// Append a permission decision to ~/.rambo/audit.jsonl.
    pub fn audit(&self, line: &str) {
        use std::io::Write;
        let _ = std::fs::create_dir_all(&self.paths.root);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.paths.audit_file())
        {
            let ts = chrono_now();
            let _ = writeln!(f, "{{\"ts\":\"{ts}\",\"event\":{}}}", serde_json::to_string(line).unwrap_or_default());
        }
    }
}

fn chrono_now() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    secs.to_string()
}

/// Default project directory when none is chosen: /tmp/rambo.
/// Every session lives under a project; this is the home project a
/// first-run or fallback session always belongs to.
pub fn default_project() -> PathBuf {
    PathBuf::from("/tmp/rambo")
}

pub fn ensure_project(dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    Ok(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_contains_core_rules() {
        let p = prompt::build_system_prompt(Path::new("/tmp"), &[]);
        assert!(p.contains("500 lines"));
        assert!(p.contains("/tmp/"));
        assert!(p.contains("install_tool"));
        assert!(p.contains("podman run --rm --network host"));
        assert!(p.contains("rambo-<project>-<random-id>"));
        assert!(p.contains("/tmp/rambo/<session>/"));
        assert!(p.contains("cannot be overridden"));
        assert!(p.contains("## Environment"));
        assert!(p.contains("exactly 2 concrete next actions"));
        assert!(p.contains("`1.`, `2.`"));
        assert!(p.contains("- Podman:"));
    }

    #[test]
    fn prompt_layers_project_before_env_and_first_name_wins() {
        let base = std::env::temp_dir().join(format!("rambo-prompt-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let proj = base.join("proj");
        std::fs::create_dir_all(proj.join("sub")).unwrap();
        std::fs::write(proj.join("AGENTS.md"), "PROJECT_RULE_Y").unwrap();
        std::fs::write(proj.join("CLAUDE.md"), "CLAUDE_SHOULD_NOT_APPEAR").unwrap();
        std::fs::write(proj.join("sub/AGENTS.md"), "SUB_RULE_Z").unwrap();
        let p = prompt::build_system_prompt(&proj, &[]);
        assert!(p.contains("PROJECT_RULE_Y"));
        assert!(!p.contains("CLAUDE_SHOULD_NOT_APPEAR"));
        // Nested subdir files are injected at tool time, not in the base prompt.
        assert!(!p.contains("SUB_RULE_Z"));
        let pr = p.find("PROJECT_RULE_Y").unwrap();
        let env = p.find("## Environment").unwrap();
        assert!(pr < env, "project must precede env: project@{pr} env@{env}");
        // Fingerprint changes when the project file is edited.
        let fp1 = prompt::instructions_fingerprint(&proj);
        std::fs::write(proj.join("AGENTS.md"), "PROJECT_RULE_Y_LONGER").unwrap();
        let fp2 = prompt::instructions_fingerprint(&proj);
        assert_ne!(fp1, fp2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn loads_plugin_tool() {
        let root = std::env::temp_dir().join(format!("rambo-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let plugin = root.join("plugins").join("echo");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(
            plugin.join("rambo.toml"),
            "name = \"echo\"\nversion = \"0.1.0\"\nprotocol = 1\nentry = \"plugin.py\"\ninterpreter = \"python3\"\n",
        )
        .unwrap();
        std::fs::write(
            plugin.join("plugin.py"),
            r#"import sys, json
for line in sys.stdin:
    m = json.loads(line)
    i = m.get("id")
    meth = m.get("method")
    if meth == "initialize":
        r = {"protocol": 1}
    elif meth == "tools/list":
        r = {"tools": [{"name": "hi", "description": "say hi", "parameters": {"type": "object"}}]}
    elif meth == "tools/call":
        r = {"content": "hi " + m["params"]["arguments"].get("name", "world")}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": i, "result": r}), flush=True)
"#,
        )
        .unwrap();
        let paths = Paths::with_root(&root);
        let host = Host::load(paths, Path::new("/tmp"), false).await;
        assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
        assert!(
            host.tools.iter().any(|t| t.def().name == "task"),
            "task tool registered"
        );
        let tool = host
            .tools
            .iter()
            .find(|t| t.def().name == "echo/hi")
            .expect("echo/hi registered");
        let res = tool
            .execute(&serde_json::json!({"name": "rambo"}), &host.ctx)
            .await;
        assert_eq!(res.content, "hi rambo");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
