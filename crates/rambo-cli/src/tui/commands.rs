//! Slash-command catalog and fuzzy-ish completion.

use rambo_host::prompts::PromptCommand;

#[derive(Clone, Debug)]
pub struct CommandItem {
    pub name: String,
    pub description: String,
    pub template: Option<String>,
}

pub fn build_commands(prompts: &[PromptCommand]) -> Vec<CommandItem> {
    let mut items = vec![
        cmd("help", "Show available commands"),
        cmd("version", "Show Rambo version"),
        cmd("connect", "Configure an LLM provider"),
        cmd("model", "Choose smart/balanced/small models"),
        cmd("next", "Show or run a suggested next action (Ctrl+N)"),
        cmd("btw", "Ask a side question about this conversation"),
        cmd("side", "Alias for /btw"),
        cmd("undo", "Restore project files from before the last turn"),
        cmd("redo", "Reapply project files undone by /undo"),
        cmd("build", "Switch to BUILD mode"),
        cmd("plan", "Switch to PLAN mode (read-only)"),
        cmd("new", "Start a new session"),
        cmd("sessions", "Pick a saved session to resume"),
        cmd("resume", "Resume a session by number, id, or title"),
        cmd("jobs", "Show terminal sessions / jobs"),
        cmd("clear", "Clear the transcript"),
        cmd("exit", "Exit Rambo"),
        cmd("quit", "Exit Rambo"),
    ];
    for p in prompts {
        items.push(CommandItem {
            name: p.name.clone(),
            description: if p.description.is_empty() {
                "Prompt command".into()
            } else {
                p.description.clone()
            },
            template: Some(p.body.clone()),
        });
    }
    items.sort_by(|a, b| {
        let ab = is_builtin(&a.name);
        let bb = is_builtin(&b.name);
        bb.cmp(&ab).then_with(|| a.name.cmp(&b.name))
    });
    items
}

fn cmd(name: &str, description: &str) -> CommandItem {
    CommandItem {
        name: name.into(),
        description: description.into(),
        template: None,
    }
}

fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "help" | "version" | "connect" | "model" | "next" | "btw" | "side" | "undo" | "redo" | "build"
            | "plan" | "new" | "sessions" | "resume" | "jobs" | "clear" | "exit" | "quit"
    )
}

pub fn find<'a>(commands: &'a [CommandItem], name: &str) -> Option<&'a CommandItem> {
    commands.iter().find(|c| c.name == name)
}

/// Return completion matches for the current input. Suggestions are only
/// active while typing the command word itself (`/foo`, no arguments yet).
pub fn completions(commands: &[CommandItem], input: &str) -> Vec<CommandItem> {
    let Some(rest) = input.strip_prefix('/') else {
        return Vec::new();
    };
    if rest.chars().any(char::is_whitespace) {
        return Vec::new();
    }
    let q = rest.to_lowercase();
    commands
        .iter()
        .filter(|c| {
            let n = c.name.to_lowercase();
            q.is_empty() || n.starts_with(&q) || n.contains(&q)
        })
        .cloned()
        .collect()
}

/// Parse `/name args...` into (name, args).
pub fn parse_slash(input: &str) -> Option<(&str, &str)> {
    let rest = input.strip_prefix('/')?;
    let rest = rest.trim_start();
    if rest.is_empty() {
        return None;
    }
    match rest.find(char::is_whitespace) {
        Some(i) => Some((&rest[..i], rest[i..].trim_start())),
        None => Some((rest, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_command_names() {
        let cmds = build_commands(&[]);
        let got = completions(&cmds, "/he");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "help");
        assert!(completions(&cmds, "/help now").is_empty());
        assert!(completions(&cmds, "hello").is_empty());
    }

    #[test]
    fn parses_command_and_args() {
        assert_eq!(parse_slash("/help"), Some(("help", "")));
        assert_eq!(parse_slash("/review src/a.rs"), Some(("review", "src/a.rs")));
        assert_eq!(parse_slash("/"), None);
    }
}
