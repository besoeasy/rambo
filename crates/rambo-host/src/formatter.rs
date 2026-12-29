//! Automatic formatter after `write` / `edit`: detects common project
//! formatters (or `.rambo/project.toml` overrides) and formats only the
//! touched file. Formatter output is ignored unless the run fails.

use rambo_agent::FormatterProvider;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FormatterConfig {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub disable_auto: bool,
    #[serde(default)]
    pub commands: Vec<FormatterCommand>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct FormatterCommand {
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub command: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ProjectFile {
    #[serde(default)]
    formatter: FormatterConfig,
}

pub fn load_config(project: &Path) -> FormatterConfig {
    let p = project.join(".rambo").join("project.toml");
    fs::read_to_string(p)
        .ok()
        .and_then(|s| toml::from_str::<ProjectFile>(&s).ok())
        .map(|f| f.formatter)
        .unwrap_or_default()
}

pub struct FormatterManager {
    project: PathBuf,
}

impl FormatterManager {
    pub fn new(project: impl Into<PathBuf>) -> Self {
        Self {
            project: project.into(),
        }
    }
}

#[async_trait::async_trait]
impl FormatterProvider for FormatterManager {
    async fn format_file(&self, path: &Path) -> Option<String> {
        let cfg = load_config(&self.project);
        if cfg.enabled == Some(false) {
            return None;
        }
        let candidates = candidates(&self.project, path, &cfg);
        if candidates.is_empty() {
            return None;
        }
        let mut last = None;
        for cand in candidates {
            match run_candidate(&self.project, &cand).await {
                None => return None,
                Some(err) => last = Some(err),
            }
        }
        last
    }
}

struct Candidate {
    name: String,
    argv: Vec<String>,
}

fn normal_ext(ext: &str) -> String {
    let e = ext.trim().to_lowercase();
    if e.starts_with('.') {
        e
    } else {
        format!(".{e}")
    }
}

fn path_ext(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(normal_ext)
        .unwrap_or_default()
}

fn candidates(project: &Path, path: &Path, cfg: &FormatterConfig) -> Vec<Candidate> {
    let ext = path_ext(path);
    let file = path.to_string_lossy().to_string();
    let mut out = Vec::new();
    for c in &cfg.commands {
        if c.command.is_empty() {
            continue;
        }
        if c.extensions.iter().any(|e| normal_ext(e) == ext) {
            let argv = c
                .command
                .iter()
                .map(|a| a.replace("$FILE", &file))
                .collect();
            out.push(Candidate {
                name: "custom".into(),
                argv,
            });
        }
    }
    if cfg.disable_auto {
        return out;
    }
    let mut push = |name: &str, program: &Path, args: &[&str]| {
        let mut argv = vec![program.to_string_lossy().to_string()];
        argv.extend(args.iter().map(|a| a.replace("$FILE", &file)));
        out.push(Candidate {
            name: name.into(),
            argv,
        });
    };
    match ext.as_str() {
        ".rs" => {
            if let Some(bin) = exe_on_path("rustfmt") {
                push("rustfmt", &bin, &["$FILE"]);
            }
        }
        ".go" => {
            if let Some(bin) = exe_on_path("gofmt") {
                push("gofmt", &bin, &["-w", "$FILE"]);
            }
        }
        ".py" | ".pyi" => {
            if ruff_enabled(project, path) {
                if let Some(bin) = exe_on_path("ruff") {
                    push("ruff", &bin, &["format", "$FILE"]);
                }
            }
        }
        ".sh" | ".bash" => {
            if let Some(bin) = exe_on_path("shfmt") {
                push("shfmt", &bin, &["-w", "$FILE"]);
            }
        }
        ".zig" | ".zon" => {
            if let Some(bin) = exe_on_path("zig") {
                push("zig", &bin, &["fmt", "$FILE"]);
            }
        }
        ".dart" => {
            if let Some(bin) = exe_on_path("dart") {
                push("dart", &bin, &["format", "$FILE"]);
            }
        }
        ".nix" => {
            if let Some(bin) = exe_on_path("nixfmt") {
                push("nixfmt", &bin, &["$FILE"]);
            }
        }
        ".kt" | ".kts" => {
            if let Some(bin) = exe_on_path("ktlint") {
                push("ktlint", &bin, &["-F", "$FILE"]);
            }
        }
        ".tf" | ".tfvars" => {
            if let Some(bin) = exe_on_path("terraform") {
                push("terraform", &bin, &["fmt", "$FILE"]);
            }
        }
        ".ex" | ".exs" | ".eex" | ".heex" | ".leex" | ".neex" | ".sface" => {
            if let Some(bin) = exe_on_path("mix") {
                push("mix", &bin, &["format", "$FILE"]);
            }
        }
        ".c" | ".cc" | ".cpp" | ".cxx" | ".c++" | ".h" | ".hh" | ".hpp" | ".hxx"
        | ".h++" | ".ino" => {
            if find_up(project, path, &[".clang-format"]).is_some() {
                if let Some(bin) = exe_on_path("clang-format") {
                    push("clang-format", &bin, &["-i", "$FILE"]);
                }
            }
        }
        _ => {}
    }
    if is_web_ext(&ext) {
        if let Some(pkg) = find_up(project, path, &["package.json"]) {
            if let Some(dir) = pkg.parent() {
                if package_has_dep(&pkg, "oxfmt") {
                    if let Some(bin) = node_bin(project, dir, "oxfmt") {
                        push("oxfmt", &bin, &["$FILE"]);
                    }
                }
                if package_has_dep(&pkg, "prettier") {
                    if let Some(bin) = node_bin(project, dir, "prettier") {
                        push("prettier", &bin, &["--write", "$FILE"]);
                    }
                }
            }
        }
        if let Some(cfg_file) = find_up(project, path, &["biome.json", "biome.jsonc"]) {
            if let Some(dir) = cfg_file.parent() {
                if let Some(bin) = node_bin(project, dir, "biome") {
                    push("biome", &bin, &["format", "--write", "$FILE"]);
                }
            }
        }
    }
    out
}

fn is_web_ext(ext: &str) -> bool {
    matches!(
        ext,
        ".js" | ".jsx"
            | ".mjs"
            | ".cjs"
            | ".ts"
            | ".tsx"
            | ".mts"
            | ".cts"
            | ".html"
            | ".htm"
            | ".css"
            | ".scss"
            | ".sass"
            | ".less"
            | ".vue"
            | ".svelte"
            | ".json"
            | ".jsonc"
            | ".yaml"
            | ".yml"
            | ".toml"
            | ".xml"
            | ".md"
            | ".mdx"
            | ".graphql"
            | ".gql"
    )
}

fn ruff_enabled(project: &Path, path: &Path) -> bool {
    if find_up(project, path, &["ruff.toml", ".ruff.toml"]).is_some() {
        return true;
    }
    if let Some(p) = find_up(project, path, &["pyproject.toml"]) {
        if let Ok(text) = fs::read_to_string(&p) {
            if text.contains("[tool.ruff]") || text.contains("ruff") {
                return true;
            }
        }
    }
    for name in ["requirements.txt", "Pipfile"] {
        if let Ok(text) = fs::read_to_string(project.join(name)) {
            if text.contains("ruff") {
                return true;
            }
        }
    }
    false
}

fn exe_on_path(name: &str) -> Option<PathBuf> {
    let p = std::env::var_os("PATH")?;
    std::env::split_paths(&p)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

fn find_up(project: &Path, path: &Path, names: &[&str]) -> Option<PathBuf> {
    let mut dir = path.parent().unwrap_or(project).to_path_buf();
    loop {
        for n in names {
            let p = dir.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
        if dir == project || !dir.starts_with(project) {
            break;
        }
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => break,
        }
    }
    for n in names {
        let p = project.join(n);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn package_has_dep(pkg_json: &Path, dep: &str) -> bool {
    let Ok(text) = fs::read_to_string(pkg_json) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    for key in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        if v.get(key).and_then(|d| d.get(dep)).is_some() {
            return true;
        }
    }
    false
}

fn node_bin(project: &Path, from: &Path, name: &str) -> Option<PathBuf> {
    let mut dir = from.to_path_buf();
    loop {
        let p = dir.join("node_modules").join(".bin").join(name);
        if p.is_file() {
            return Some(p);
        }
        if dir == project || !dir.starts_with(project) {
            break;
        }
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => break,
        }
    }
    let p = project.join("node_modules").join(".bin").join(name);
    if p.is_file() {
        return Some(p);
    }
    exe_on_path(name)
}

async fn run_candidate(project: &Path, cand: &Candidate) -> Option<String> {
    let mut cmd = Command::new(&cand.argv[0]);
    cmd.args(&cand.argv[1..])
        .current_dir(project)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let fut = cmd.output();
    match tokio::time::timeout(Duration::from_secs(15), fut).await {
        Ok(Ok(out)) if out.status.success() => None,
        Ok(Ok(out)) => {
            let mut text = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if text.is_empty() {
                text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            }
            let tail: String = text
                .chars()
                .rev()
                .take(800)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            Some(format!(
                "{} exited {}: {}",
                cand.name,
                out.status.code().unwrap_or(-1),
                tail
            ))
        }
        Ok(Err(e)) => Some(format!("{} failed to run: {e}", cand.name)),
        Err(_) => Some(format!("{} timed out after 15s", cand.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_project(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rambo-fmt-{}-{}-{}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn custom_formatter_config() {
        let dir = temp_project("cfg");
        fs::create_dir_all(dir.join(".rambo")).unwrap();
        fs::write(
            dir.join(".rambo/project.toml"),
            r#"[formatter]
[[formatter.commands]]
extensions = [".txt"]
command = ["sh", "-c", "printf formatted > \"$1\"", "sh", "$FILE"]
"#,
        )
        .unwrap();
        let file = dir.join("a.txt");
        fs::write(&file, "raw").unwrap();
        let manager = FormatterManager::new(&dir);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let err = rt.block_on(manager.format_file(&file));
        assert!(err.is_none(), "unexpected formatter error: {err:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "formatted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disabled_formatter_is_noop() {
        let dir = temp_project("off");
        fs::create_dir_all(dir.join(".rambo")).unwrap();
        fs::write(dir.join(".rambo/project.toml"), "[formatter]\nenabled = false\n").unwrap();
        let file = dir.join("a.txt");
        fs::write(&file, "raw").unwrap();
        let manager = FormatterManager::new(&dir);
        let rt = tokio::runtime::Runtime::new().unwrap();
        assert_eq!(rt.block_on(manager.format_file(&file)), None);
        assert_eq!(fs::read_to_string(&file).unwrap(), "raw");
        let _ = fs::remove_dir_all(&dir);
    }
}
