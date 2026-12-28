use crate::skills::Skill;
use std::fs;
use std::path::Path;

pub const CORE_INSTRUCTIONS: &str = r#"You are Rambo, a professional AI agent for power users on Linux: one agent for code and for the machine.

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

## After every edit
- Suggest what to do next: concrete next steps (run tests/build, split a file, commit, check logs, restart service).

## Style
- Be concise, technical, and concrete. Show evidence (commands, outputs, paths, line numbers).
- Destructive/system actions: dry-run or explain first, then act; everything is snapshottable/undoable.
"#;

/// Build the system prompt from core instructions, project context files, and skills.
pub fn build_system_prompt(project: &Path, skills: &[Skill]) -> String {
    let mut out = String::from(CORE_INSTRUCTIONS);
    out.push_str(&format!("\n## Workspace\n- Project: {}\n", project.display()));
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
    out
}

/// Read AGENTS.md (and CLAUDE.md) from the project upward until root.
fn discover_context_files(project: &Path) -> String {
    let mut out = String::new();
    let mut dir = Some(project);
    let mut seen = 0;
    while let Some(d) = dir {
        if seen > 5 {
            break;
        }
        seen += 1;
        for name in ["AGENTS.md", "CLAUDE.md"] {
            let p = d.join(name);
            if let Ok(text) = fs::read_to_string(&p) {
                if !text.trim().is_empty() {
                    out.push_str(&format!("\n### {}\n{}\n", p.display(), text.trim()));
                }
            }
        }
        dir = d.parent();
    }
    out
}

/// Append the after-edit reminder to tool results / final assistant outputs.
pub fn after_edit_suggestions() -> &'static str {
    "Suggested next: verify with tests/build, split files over 500 lines, commit changes."
}
