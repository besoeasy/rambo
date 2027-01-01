//! Slash-command catalog and fuzzy completion with recent-command ranking.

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
        cmd("setting", "Configure Rambo settings (search, etc.)"),
        cmd("settings", "Alias for /setting"),
        cmd("feedback", "Send feedback or report an issue on GitHub"),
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
        "help"
            | "version"
            | "connect"
            | "model"
            | "setting"
            | "settings"
            | "feedback"
            | "btw"
            | "side"
            | "undo"
            | "redo"
            | "build"
            | "plan"
            | "new"
            | "sessions"
            | "resume"
            | "jobs"
            | "clear"
            | "exit"
            | "quit"
    )
}

pub fn find<'a>(commands: &'a [CommandItem], name: &str) -> Option<&'a CommandItem> {
    commands.iter().find(|c| c.name == name)
}

/// Fuzzy subsequence score: higher is better. Prefix and consecutive matches
/// win over scattered letters; recent commands get a boost separately.
fn fuzzy_score(query: &str, name: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let q: Vec<char> = query.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let mut score = 0i32;
    let mut qi = 0usize;
    let mut last_match: Option<usize> = None;
    for (ni, ch) in n.iter().enumerate() {
        if qi >= q.len() {
            break;
        }
        if *ch == q[qi] {
            if ni == 0 {
                score += 12;
            }
            if qi == 0 && name.starts_with(query) {
                score += 30;
            }
            if let Some(last) = last_match {
                if ni == last + 1 {
                    score += 14;
                } else {
                    score -= ((ni - last - 1) as i32).min(10);
                }
            }
            score += 20;
            last_match = Some(ni);
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    // Prefer shorter names when match quality ties.
    Some(score - (n.len() as i32))
}

/// Completion matches for the command word, ranked by fuzzy match quality and
/// recent usage. `recent` is newest first.
pub fn completions_ranked(
    commands: &[CommandItem],
    input: &str,
    recent: &[String],
) -> Vec<CommandItem> {
    let Some(rest) = input.strip_prefix('/') else {
        return Vec::new();
    };
    if rest.chars().any(char::is_whitespace) {
        return Vec::new();
    }
    let q = rest.to_lowercase();
    let mut scored: Vec<(i32, usize, CommandItem)> = Vec::new();
    for (idx, cmd) in commands.iter().enumerate() {
        let name = cmd.name.to_lowercase();
        let Some(base) = fuzzy_score(&q, &name) else {
            continue;
        };
        let recent_boost = recent
            .iter()
            .position(|r| r == &cmd.name)
            .map(|pos| 80 - (pos as i32) * 6)
            .unwrap_or(0);
        let empty_bonus = if q.is_empty() { 100 - idx as i32 } else { 0 };
        scored.push((base + recent_boost + empty_bonus, idx, cmd.clone()));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.name.cmp(&b.2.name))
    });
    scored.into_iter().map(|(_, _, c)| c).collect()
}

/// Return completion matches for the current input. Suggestions are only
/// active while typing the command word itself (`/foo`, no arguments yet).
#[allow(dead_code)]
pub fn completions(commands: &[CommandItem], input: &str) -> Vec<CommandItem> {
    completions_ranked(commands, input, &[])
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
    fn fuzzy_matches_subsequences() {
        let cmds = build_commands(&[]);
        let got = completions(&cmds, "/cn");
        assert_eq!(got.first().map(|c| c.name.as_str()), Some("connect"));
        let got = completions(&cmds, "/ses");
        assert_eq!(got.first().map(|c| c.name.as_str()), Some("sessions"));
    }

    #[test]
    fn recent_commands_rank_first() {
        let cmds = build_commands(&[]);
        let recent = vec!["model".to_string()];
        let got = completions_ranked(&cmds, "/", &recent);
        assert_eq!(got[0].name, "model");
    }

    #[test]
    fn parses_command_and_args() {
        assert_eq!(parse_slash("/help"), Some(("help", "")));
        assert_eq!(
            parse_slash("/review src/a.rs"),
            Some(("review", "src/a.rs"))
        );
        assert_eq!(parse_slash("/"), None);
    }

    #[test]
    fn feedback_command_is_registered() {
        let items = build_commands(&[]);
        let cmd = find(&items, "feedback").expect("feedback command present");
        assert_eq!(cmd.description, "Send feedback or report an issue on GitHub");
        assert!(is_builtin("feedback"));
    }
}
