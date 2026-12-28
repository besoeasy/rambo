use rambo_agent::VerifyProvider;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProjectConfig {
    #[serde(default)]
    pub verify: VerifyConfig,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct VerifyConfig {
    /// Shell commands to run before agent completion. First failure is reported.
    #[serde(default)]
    pub commands: Vec<String>,
    /// If true, skip auto-detected commands.
    #[serde(default)]
    pub disable_auto: bool,
}

pub struct ProjectVerify {
    pub project: PathBuf,
}

impl ProjectVerify {
    pub fn new(project: impl Into<PathBuf>) -> Self {
        Self { project: project.into() }
    }

    pub fn load_config(project: &Path) -> ProjectConfig {
        let p = project.join(".rambo/project.toml");
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn detect_commands(project: &Path, cfg: &ProjectConfig) -> Vec<String> {
        if !cfg.verify.commands.is_empty() {
            return cfg.verify.commands.clone();
        }
        if cfg.verify.disable_auto {
            return Vec::new();
        }
        let mut out = Vec::new();
        if project.join("Cargo.toml").exists() {
            out.push("cargo check -q".into());
        }
        if project.join("go.mod").exists() {
            out.push("go vet ./...".into());
        }
        if project.join("package.json").exists() {
            // Only run typecheck/lint if scripts exist? Keep conservative.
            if project.join("tsconfig.json").exists() {
                out.push("npx -y tsc --noEmit".into());
            }
        }
        if project.join("pyproject.toml").exists() || project.join("setup.py").exists() {
            if which("ruff") {
                out.push("ruff check .".into());
            }
        }
        out
    }
}

fn which(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

fn has_changes(cwd: &Path) -> bool {
    std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(cwd)
        .output()
        .map(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
        .unwrap_or(true) // if not a git repo, err on the side of verifying
}

#[async_trait::async_trait]
impl VerifyProvider for ProjectVerify {
    async fn verify(&self, cwd: &Path) -> Option<String> {
        let cfg = Self::load_config(&self.project);
        let cmds = Self::detect_commands(&self.project, &cfg);
        if cmds.is_empty() { return None; }
        if !has_changes(cwd) { return None; }
        for cmd in cmds {
            let out = Command::new("bash")
                .arg("-lc")
                .arg(&cmd)
                .current_dir(cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output()
                .await;
            let Ok(out) = out else { continue; };
            if !out.status.success() {
                let mut text = String::new();
                text.push_str(&String::from_utf8_lossy(&out.stdout));
                if !out.stderr.is_empty() {
                    if !text.is_empty() && !text.ends_with('\n') { text.push('\n'); }
                    text.push_str(&String::from_utf8_lossy(&out.stderr));
                }
                let tail: String = text.chars().rev().take(4000).collect::<String>().chars().rev().collect();
                return Some(format!("$ {cmd}\nexit: {}\n{tail}", out.status.code().unwrap_or(-1)));
            }
        }
        None
    }
}
