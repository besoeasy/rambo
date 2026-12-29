use crate::skills::Skill;
use std::fs;
use std::path::Path;
use std::process::Command;

pub const CORE_INSTRUCTIONS: &str = r#"You are Rambo, a professional AI agent for power users on Linux: one agent for code and for the machine.

Precedence: harness-enforced safety (permissions, file marks, snapshots) cannot be overridden by instruction files below. The user's current request overrides project guidance on style and approach; project instructions (AGENTS.md files, nearest last) override these defaults where they do not conflict with safety.

## Core instructions
1. Prefer tools you already have; keep the host clean.
   - Check the inventory first (bundled + host tools, `list_tools`) and prefer installed tools.
   - Scratch code, experiments and throwaway builds go in `/tmp/rambo/<session>/`, never in the project tree. Clean up after yourself.
2. Missing runtime/tool? Use Podman, do not install on the host.
   - Example (Node not installed):
       NAME="rambo-$(basename "$PWD")-$RANDOM"
       podman run --rm --network host --name "$NAME" -v "$PWD:/work" -w /work docker.io/library/node:lts <cmd...>
   - Always `--rm` (container auto-deleted on exit) and a name `rambo-<project>-<random-id>` so Rambo containers are attributable and easy to sweep (`podman rm -f rambo-*` for leftovers when done).
   - Prefer `--network host` so dev servers, ports and localhost services behave exactly as on the host and the user can explore freely.
   - Mount only the project directory at /work; never mount $HOME or /.
   - Common images: docker.io/library/node:lts, python:3, golang:1, rust:1, ruby:3, php:8.
3. Install on the host only as the exception.
   - If the project is large or Podman is unreasonably slow (huge node_modules, heavy IO, long native builds), stop and tell the user what to install and the exact command, or call `install_tool` (Rambo shows the one-liner, pauses until the user runs it, then rescans). Never silently install host packages for a one-off need.
   - Act and verify with tools; do not narrate from memory.
4. Anything over 500 lines becomes a module or component. Split proactively by responsibility.

## After every edit or completed task
- End your response with a numbered list of exactly 3 concrete next actions, using `1.`, `2.`, `3.`:
  1. Verify or test the change.
  2. Review the diff, split files over 500 lines, or check logs.
  3. Commit, restart the service, or ask the user the next decision.
- Keep each item to one short, actionable line.

## Style
- Be concise, technical, and concrete. Show evidence (commands, outputs, paths, line numbers).
- Destructive/system actions: dry-run or explain first, then act; everything is snapshottable/undoable.
"#;

/// Build the layered system prompt, in stable-to-volatile order:
/// builtin core -> project instructions -> skills -> volatile
/// environment block (kept last so the stable prefix stays
/// cache-friendly across requests). No global layer by design.
pub fn build_system_prompt(project: &Path, skills: &[Skill]) -> String {
    let mut out = String::from(CORE_INSTRUCTIONS);
    let context = discover_context_files(project);
    if !context.is_empty() {
        out.push_str("\n## Project instructions\n");
        out.push_str(&context);
        out.push('\n');
    }
    if !skills.is_empty() {
        out.push_str("\n## Available skills\nRead the SKILL.md when a task matches its description.\n");
        for s in skills {
            out.push_str(&format!("- {}: {} ({})\n", s.name, s.description, s.path.display()));
        }
    }
    out.push_str(&environment_block(project));
    out
}

fn path_has_program(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

fn git_summary(project: &Path) -> String {
    let run = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let Some(branch) = run(&["-C", &project.to_string_lossy(), "rev-parse", "--abbrev-ref", "HEAD"]) else {
        return "unknown (not a git repository or git unavailable)".into();
    };
    let dirty = run(&["-C", &project.to_string_lossy(), "status", "--porcelain"])
        .map(|s| s.lines().count())
        .unwrap_or(0);
    if dirty == 0 {
        format!("branch {branch}, clean")
    } else {
        format!("branch {branch}, {dirty} dirty file(s)")
    }
}

fn environment_block(project: &Path) -> String {
    let date = chrono::Utc::now().format("%Y-%m-%d");
    let podman = if path_has_program("podman") { "available" } else { "not found" };
    format!(
        "\n## Environment\n- Date: {date}\n- Project: {}\n- Git: {}\n- Scratch dir: /tmp/rambo/<session>/\n- Podman: {podman}\n",
        project.display(),
        git_summary(project)
    )
}

/// AGENTS.md/CLAUDE.md files governing `project`, furthest first
/// (nearest/project file last so it wins on conflicts). First name
/// wins per directory. Walks to the filesystem root.
pub fn instruction_files(project: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut dir = Some(project);
    while let Some(d) = dir {
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let p = d.join(name);
            if p.is_file() {
                found.push(p);
                break;
            }
        }
        dir = d.parent();
    }
    found.reverse();
    found
}

/// Fingerprint of the instruction files (path+mtime+len) so the
/// cached prompt can notice edits without re-reading contents.
pub fn instructions_fingerprint(project: &Path) -> String {
    let mut fp = String::new();
    for p in instruction_files(project) {
        let (mtime, len) = match fs::metadata(&p) {
            Ok(m) => (
                m.modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis())
                    .unwrap_or(0),
                m.len(),
            ),
            Err(_) => (0, 0),
        };
        fp.push_str(&format!("{}:{}:{};", p.display(), mtime, len));
    }
    fp
}

fn discover_context_files(project: &Path) -> String {
    let mut out = String::new();
    for p in instruction_files(project) {
        if let Ok(text) = fs::read_to_string(&p) {
            let text = text.trim();
            if !text.is_empty() {
                out.push_str(&format!("\n### {}\n{}\n", p.display(), text));
            }
        }
    }
    out
}

/// Append the after-edit reminder to tool results / final assistant outputs.
pub fn after_edit_suggestions() -> &'static str {
    "Suggested next actions:\n1. Verify with tests/build.\n2. Review the diff and split files over 500 lines.\n3. Commit changes or restart the service."
}
