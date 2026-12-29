//! Composer commands: built-in slash commands, prompt-template slash
//! commands, and @file mention expansion.

use crate::{Item, Page, RamboApp};
use gpui::{Context, Window};
use rambo_host::Host;
use rambo_host::prompts::expand as expand_prompt;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

pub(crate) const BUILTINS: &[(&str, &str)] = &[
    ("help", "List slash commands"),
    ("new", "Start a new session"),
    ("stop", "Stop the running agent"),
    ("undo", "Undo last snapshot"),
    ("auto", "Toggle auto-approve permissions"),
    ("plan", "Create a concrete plan/todos"),
    ("fix", "Debug and fix the reported issue"),
    ("review", "Review code for bugs/risks/tests"),
    ("ship", "Verify, commit, and summarize"),
    ("check", "Run relevant tests/build checks"),
    ("panel", "Toggle Review pane"),
    ("model", "Open model picker"),
    ("chat", "Go to Chat"),
    ("files", "Go to Files"),
    ("terminal", "Go to Terminal"),
    ("changes", "Go to Changes"),
    ("system", "Go to System"),
    ("tools", "Go to Tools"),
    ("settings", "Go to Settings"),
];

pub(crate) struct SlashItem {
    pub name: String,
    pub desc: String,
}

pub(crate) enum SlashOutcome {
    Handled,
    Prompt(String),
}

pub(crate) fn slash_items(host: &Host, query: &str) -> Vec<SlashItem> {
    let q = query.trim().to_lowercase();
    let mut out = Vec::new();
    for (name, desc) in BUILTINS {
        if q.is_empty() || name.starts_with(&q) || name.contains(&q) {
            out.push(SlashItem { name: (*name).to_string(), desc: (*desc).to_string() });
        }
    }
    for p in &host.prompts {
        if q.is_empty() || p.name.to_lowercase().starts_with(&q) {
            out.push(SlashItem {
                name: p.name.clone(),
                desc: format!("{} · prompt", p.description),
            });
        }
    }
    out.truncate(10);
    out
}

pub(crate) fn mention_items(files: &[String], query: &str) -> Vec<String> {
    let q = query.to_lowercase();
    let mut out: Vec<String> = files
        .iter()
        .filter(|f| q.is_empty() || f.to_lowercase().contains(&q))
        .cloned()
        .collect();
    out.sort_by_key(|f| {
        let score = if q.is_empty() { 1 } else if f.to_lowercase().starts_with(&q) { 0 } else if f.to_lowercase().contains(&q) { 1 } else { 2 };
        (score, f.clone())
    });
    out.truncate(8);
    out
}

pub(crate) fn active_slash_query(value: &str) -> Option<String> {
    let t = value.trim_start();
    if !t.starts_with('/') || t.contains(char::is_whitespace) {
        return None;
    }
    Some(t.trim_start_matches('/').to_string())
}

pub(crate) fn active_mention_query(value: &str) -> Option<String> {
    // Match a trailing "@token" at end of input.
    let tail = value.rsplit(|c: char| c.is_whitespace()).next().unwrap_or("");
    tail.strip_prefix('@').map(|s| s.to_string())
}

pub(crate) fn replace_trailing_mention(value: &str, path: &str) -> String {
    if let Some(pos) = value.rfind('@') {
        let before = &value[..pos];
        format!("{before}@{path} ")
    } else {
        format!("{value} @{path} ")
    }
}

pub(crate) fn expand_mentions(project: &Path, files: &[String], input: &str) -> String {
    let mut sections = Vec::new();
    let mut seen = HashSet::new();
    let mut total = 0usize;
    for token in input.split_whitespace() {
        let Some(raw) = token.strip_prefix('@') else { continue };
        let name = raw.trim_matches(|c: char| c == ',' || c == '.' || c == ';' || c == ':' || c == '?' || c == ')');
        if name.is_empty() || !files.iter().any(|f| f == name) || !seen.insert(name.to_string()) {
            continue;
        }
        let path = project.join(name);
        let Ok(content) = fs::read_to_string(&path) else { continue };
        let mut text = content;
        if text.chars().count() > 12000 {
            text = text.chars().take(12000).collect::<String>() + "\n…";
        }
        let block = format!("--- {name} ---\n{text}");
        if total + block.len() > 40000 {
            sections.push(format!("… more files omitted (@{name})"));
            break;
        }
        total += block.len();
        sections.push(block);
    }
    if sections.is_empty() {
        input.to_string()
    } else {
        format!("{input}\n\nAttached files:\n{}", sections.join("\n\n"))
    }
}

impl RamboApp {
    fn slash_help_text(&self) -> String {
        let mut out = String::from("Slash commands:\n");
        for (n, d) in BUILTINS {
            out.push_str(&format!("/{:<9} {}\n", n, d));
        }
        for p in &self.host.prompts {
            out.push_str(&format!("/{:<9} {}\n", p.name, p.description));
        }
        out.push_str("Type / to see the command menu. Use @path to attach project files.");
        out
    }

    pub(crate) fn handle_slash(&mut self, raw: &str, cx: &mut Context<Self>) -> SlashOutcome {
        let body = raw.trim().trim_start_matches('/');
        let mut parts = body.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("").trim();
        let args = parts.next().unwrap_or("").trim();
        match cmd {
            "help" => self.transcript.push(Item::Info(self.slash_help_text())),
            "new" => self.new_session(cx),
            "stop" => self.stop_run(cx),
            "undo" => self.undo_last_snapshot(cx),
            "auto" => self.toggle_auto_approve(cx),
            "panel" => {
                self.review_open = !self.review_open;
            }
            "plan" => {
                self.work_mode = crate::WorkMode::Build;
                return SlashOutcome::Prompt(format!(
                    "Create a concrete execution plan for this request: {args}. Use todo_write to record the plan as actionable todos (pending/in_progress/done). Then explain the plan briefly and start with the first step if appropriate."
                , args = if args.is_empty() { "the current task" } else { args }));
            }
            "fix" => {
                self.work_mode = crate::WorkMode::Debug;
                return SlashOutcome::Prompt(format!(
                    "Debug and fix this issue: {args}. Reproduce it, find the root cause, apply the smallest correct fix, run the relevant checks/tests, and report what changed."
                , args = if args.is_empty() { "the issue described in the current context" } else { args }));
            }
            "review" => {
                self.work_mode = crate::WorkMode::Review;
                self.review_open = true;
                let focus = if args.is_empty() { String::new() } else { format!(" with focus: {args}") };
                return SlashOutcome::Prompt(format!(
                    "Review the current work{focus}. Focus on bugs, regressions, missing tests, and risky assumptions. Use git diff / changed files and relevant checks. Give findings ordered by severity with file references; do not make code changes unless asked."
                ));
            }
            "ship" => {
                self.work_mode = crate::WorkMode::Build;
                return SlashOutcome::Prompt(format!(
                    "Prepare this work to ship: {args}. Run relevant tests/build checks, fix failures, review the diff, then commit with a clear message. Report what was verified and any remaining risk."
                , args = if args.is_empty() { "current changes" } else { args }));
            }
            "check" | "verify" => {
                return SlashOutcome::Prompt(format!(
                    "Run the most relevant verification for {args}. Use the project's normal test/build/lint commands, report results clearly, and fix failures if there are any."
                , args = if args.is_empty() { "the current project/changes" } else { args }));
            }
            "model" => {
                self.show_models = true;
                self.model_query.clear();
                self.model_picker_cursor = 0;
                self.model_sel = 0;
                if self.models.is_empty() && !self.models_loading {
                    self.refresh_models(cx);
                }
                self.status = "Select a model".into();
            }
            "chat" | "files" | "terminal" | "changes" | "system" | "tools" | "settings" => {
                self.page = match cmd {
                    "chat" => Page::Chat,
                    "files" => Page::Files,
                    "terminal" => Page::Terminal,
                    "changes" => Page::Changes,
                    "system" => Page::System,
                    "tools" => Page::Tools,
                    _ => Page::Settings,
                };
                if self.page == Page::Changes {
                    self.refresh_changes();
                }
                if self.page == Page::Tools {
                    self.host.rescan_inventory();
                }
            }
            _ => {
                if let Some(p) = self.host.prompts.iter().find(|p| p.name == cmd).cloned() {
                    return SlashOutcome::Prompt(expand_prompt(&p.body, args));
                }
                self.transcript.push(Item::Info(format!("Unknown command /{cmd} — try /help")));
            }
        }
        cx.notify();
        SlashOutcome::Handled
    }

    pub(crate) fn set_chat_value(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_state.update(cx, |state, cx| state.set_value(value, window, cx));
        use gpui::Focusable as _;
        let h = self.chat_state.read(cx).focus_handle(cx).clone();
        window.focus(&h, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mention_expansion_attaches_once() {
        let dir = std::env::temp_dir().join(format!("rambo-mention-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "HELLO").unwrap();
        let files = vec!["a.txt".to_string()];
        let out = expand_mentions(&dir, &files, "check @a.txt and @a.txt");
        assert_eq!(out.matches("HELLO").count(), 1);
        assert!(out.contains("--- a.txt ---"));
        let plain = expand_mentions(&dir, &files, "check @missing.txt");
        assert_eq!(plain, "check @missing.txt");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mention_suggestions_filter_and_sort() {
        let files = vec!["src/main.rs".into(), "src/mail.rs".into(), "README.md".into()];
        let items = mention_items(&files, "mai");
        assert!(items.contains(&"src/main.rs".to_string()));
        assert!(items.contains(&"src/mail.rs".to_string()));
        assert_eq!(items.len(), 2);
        assert_eq!(mention_items(&files, "read"), vec!["README.md".to_string()]);
    }
}
