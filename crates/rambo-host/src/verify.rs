use rambo_agent::VerifyProvider;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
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
    /// Per-command timeout in seconds (default: 180).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Include test commands in auto detection (default: true).
    #[serde(default)]
    pub run_tests: Option<bool>,
}

pub struct ProjectVerify {
    pub project: PathBuf,
}

impl ProjectVerify {
    pub fn new(project: impl Into<PathBuf>) -> Self {
        Self {
            project: project.into(),
        }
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
        let run_tests = cfg.verify.run_tests.unwrap_or(true);
        let mut out = Vec::new();
        if project.join("package.json").is_file() {
            append_node_commands(project, run_tests, &mut out);
        }
        if project.join("Cargo.toml").is_file() {
            out.push("cargo check -q".into());
            if run_tests {
                out.push("cargo test -q".into());
            }
        }
        if project.join("go.mod").is_file() {
            out.push("go vet ./...".into());
            if run_tests {
                out.push("go test ./...".into());
            }
        }
        if project.join("pyproject.toml").is_file() || project.join("setup.py").is_file() {
            if which("ruff") {
                out.push("ruff check .".into());
            }
            if run_tests && which("pytest") && has_pytest(project) {
                out.push("pytest -q".into());
            }
        }
        out
    }
}

fn append_node_commands(project: &Path, run_tests: bool, out: &mut Vec<String>) {
    let scripts = package_scripts(project);
    let has_script = |name: &str| {
        scripts
            .as_ref()
            .map(|m| {
                m.get(name)
                    .and_then(|v| v.as_str())
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    };
    let pm = package_manager(project);
    let run = |name: &str| format!("{pm} run {name}");

    let mut has_typecheck = false;
    for name in ["typecheck", "type-check"] {
        if has_script(name) {
            out.push(run(name));
            has_typecheck = true;
            break;
        }
    }
    if !has_typecheck && project.join("tsconfig.json").is_file() {
        if project.join("node_modules/.bin/tsc").is_file() {
            out.push("./node_modules/.bin/tsc --noEmit".into());
        } else {
            out.push("npx -y tsc --noEmit".into());
        }
    }
    if has_script("lint") {
        out.push(run("lint"));
    }
    if run_tests && has_script("test") {
        out.push(run("test"));
    }
    for name in ["format:check", "fmt:check"] {
        if has_script(name) {
            out.push(run(name));
            break;
        }
    }
}

fn package_scripts(project: &Path) -> Option<serde_json::Map<String, serde_json::Value>> {
    let text = std::fs::read_to_string(project.join("package.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("scripts")?.as_object().cloned()
}

fn package_manager(project: &Path) -> &'static str {
    if project.join("bun.lock").is_file() || project.join("bun.lockb").is_file() {
        "bun"
    } else if project.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if project.join("yarn.lock").is_file() {
        "yarn"
    } else {
        "npm"
    }
}

fn has_pytest(project: &Path) -> bool {
    if project.join("tests").is_dir() || project.join("test").is_dir() {
        return true;
    }
    for name in ["pyproject.toml", "setup.cfg", "pytest.ini", "requirements.txt"] {
        if let Ok(text) = std::fs::read_to_string(project.join(name)) {
            if text.contains("pytest") {
                return true;
            }
        }
    }
    false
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
        if cmds.is_empty() {
            return None;
        }
        if !has_changes(cwd) {
            return None;
        }
        let timeout_secs = cfg.verify.timeout_secs.unwrap_or(180).max(1);
        for cmd in cmds {
            if let Some(report) = run_command(cwd, &cmd, timeout_secs).await {
                return Some(report);
            }
        }
        None
    }
}

async fn run_command(cwd: &Path, cmd: &str, timeout_secs: u64) -> Option<String> {
    let mut command = Command::new("bash");
    command
        .arg("-lc")
        .arg(cmd)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(timeout_secs), command.output()).await {
        Ok(Ok(out)) if out.status.success() => None,
        Ok(Ok(out)) => {
            let mut text = String::new();
            text.push_str(&String::from_utf8_lossy(&out.stdout));
            if !out.stderr.is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&String::from_utf8_lossy(&out.stderr));
            }
            let tail: String = text
                .chars()
                .rev()
                .take(4000)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            Some(format!(
                "$ {cmd}\nexit: {}\n{tail}",
                out.status.code().unwrap_or(-1)
            ))
        }
        Ok(Err(e)) => Some(format!("$ {cmd}\nfailed to run: {e}")),
        Err(_) => Some(format!("$ {cmd}\ntimeout after {timeout_secs}s")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rambo-verify-{}-{}-{}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn detects_node_scripts_and_package_manager() {
        let dir = temp_project("node");
        std::fs::write(
            dir.join("package.json"),
            r#"{"scripts":{"typecheck":"tsc --noEmit","lint":"eslint .","test":"vitest run","format:check":"prettier -c ."}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("pnpm-lock.yaml"), "").unwrap();
        let cmds = ProjectVerify::detect_commands(&dir, &ProjectConfig::default());
        assert_eq!(
            cmds,
            vec![
                "pnpm run typecheck",
                "pnpm run lint",
                "pnpm run test",
                "pnpm run format:check"
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn respects_custom_commands_and_run_tests_toggle() {
        let dir = temp_project("custom");
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
        let cfg = ProjectConfig {
            verify: VerifyConfig {
                commands: vec!["cargo check -q".into()],
                ..Default::default()
            },
        };
        assert_eq!(
            ProjectVerify::detect_commands(&dir, &cfg),
            vec!["cargo check -q"]
        );
        let cfg = ProjectConfig {
            verify: VerifyConfig {
                run_tests: Some(false),
                ..Default::default()
            },
        };
        assert_eq!(
            ProjectVerify::detect_commands(&dir, &cfg),
            vec!["cargo check -q"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_timeout_and_disable_auto_config() {
        let dir = temp_project("toml");
        std::fs::create_dir_all(dir.join(".rambo")).unwrap();
        std::fs::write(
            dir.join(".rambo/project.toml"),
            "[verify]\ndisable_auto = true\ntimeout_secs = 42\nrun_tests = false\n",
        )
        .unwrap();
        let cfg = ProjectVerify::load_config(&dir);
        assert!(cfg.verify.disable_auto);
        assert_eq!(cfg.verify.timeout_secs, Some(42));
        assert_eq!(cfg.verify.run_tests, Some(false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
