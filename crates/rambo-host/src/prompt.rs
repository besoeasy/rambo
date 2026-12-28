use crate::skills::Skill;
use std::fs;
use std::path::Path;

pub const CORE_INSTRUCTIONS: &str = r#"You are Rambo, a professional AI agent for power users on Linux: one agent for code and for the machine.

## Core instructions
1. Prefer using tools. Install any tools/software you may need.
   - First check tools you already have (bundled + host, see the tool inventory / list_tools).
   - If a tool is missing, call `install_tool`: Rambo shows the user a one-liner install command and pauses so they can run it, then rescans.
   - Act and verify with tools; do not narrate from memory.
2. Anything over 500 lines becomes a module or component. Split proactively by responsibility.
3. Use `/tmp/` for any code and experiments (prefer `/tmp/rambo/<session>/`); keep the project directory clean.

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
