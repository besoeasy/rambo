use crate::{Item, NextStep, RamboApp};
use std::collections::HashSet;

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").trim().to_lowercase()
}

fn has_any(text: &str, needles: &[&str]) -> bool {
    let t = text.to_lowercase();
    needles.iter().any(|n| t.contains(n))
}

fn last_assistant_text(items: &[Item]) -> String {
    for item in items.iter().rev() {
        if let Item::Assistant { text, .. } = item {
            let t = text.trim();
            if !t.is_empty() {
                return t.chars().take(4000).collect();
            }
        }
    }
    String::new()
}

fn last_tool_error(items: &[Item]) -> Option<String> {
    for item in items.iter().rev() {
        if let Item::Tool { name, output, error, .. } = item {
            if *error {
                let out = output.lines().next().unwrap_or("tool error").trim();
                return Some(format!("{name}: {out}"));
            }
        }
    }
    None
}

fn has_uncommitted_changes(changes_text: &str) -> bool {
    let t = changes_text.trim();
    !t.is_empty() && t != "(clean working tree)" && !t.starts_with("Not a git repository")
}

fn pick_script_name(project_name: &str, edited: bool, has_changes: bool) -> String {
    let base = project_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>();
    let base = base.trim_matches('-');
    let base = if base.is_empty() { "project" } else { base };
    if has_changes || edited {
        format!("./rambo-{base}-check.sh")
    } else {
        format!("./rambo-{base}-dev.sh")
    }
}

impl RamboApp {
    pub(crate) fn clear_next_steps(&mut self) {
        self.next_steps.clear();
    }

    pub(crate) fn generate_next_steps(&mut self) {
        let last = last_assistant_text(&self.transcript);
        let lower = last.to_lowercase();
        let edited = self.edited;
        let dirty = has_uncommitted_changes(&self.changes_text);
        let tool_error = last_tool_error(&self.transcript);
        let project_name = self
            .project
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string();
        let script = pick_script_name(&project_name, edited, dirty);

        let mut out: Vec<NextStep> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let completed = self.completed_next_steps.clone();

        let mut push = |label: &str, rationale: &str, prompt: String| {
            let key = norm(&prompt);
            if key.is_empty() || !seen.insert(key.clone()) || completed.contains(&key) {
                return;
            }
            out.push(NextStep {
                label: label.to_string(),
                rationale: rationale.to_string(),
                prompt,
            });
        };

        // 1) Most useful: fix obvious failures first.
        if let Some(err) = tool_error {
            push(
                "Fix the failing step",
                &format!("Last tool error: {}", err.chars().take(90).collect::<String>()),
                format!(
                    "Fix this issue from the last run: {err}. Reproduce it, apply the smallest correct fix, then verify with the relevant test/build command."
                ),
            );
        } else if has_any(&lower, &["error", "failed", "failure", "panic", "broken"]) {
            push(
                "Debug and fix the reported issue",
                "The last reply mentions an error or failure.",
                "Debug the error/failure mentioned in your last reply. Find the root cause, fix it, and verify the fix with the relevant command.".to_string(),
            );
        }

        // 2) Contextual action.
        if dirty || edited {
            push(
                "Verify and commit",
                "There are code changes to validate before shipping.",
                "Run the relevant tests/build for the changes you just made, fix any issues, then commit with a clear message.".to_string(),
            );
        }
        if has_any(&lower, &["test", "cargo test", "build", "compile"]) && !dirty {
            push(
                "Run the suggested checks",
                "The reply points to verification steps.",
                "Run the checks/tests/build you suggested in your last reply, report the result, and fix any failures.".to_string(),
            );
        }
        if has_any(&lower, &["refactor", "split", "module", "cleanup"]) {
            push(
                "Refactor the risky area",
                "The reply identified maintainability work.",
                "Refactor the area you mentioned: simplify the design, remove duplication, and keep behavior correct. Run the relevant checks after.".to_string(),
            );
        }
        if has_any(&lower, &["next", "todo", "follow-up", "follow up"]) {
            push(
                "Do the next concrete step",
                "The reply already contains a follow-up.",
                "Do the most important next step you suggested. Make the change, verify it, and report what remains.".to_string(),
            );
        }

        // Fill remaining slots with useful defaults.
        push(
            "Review changes",
            "Inspect the diff for regressions or missing pieces.",
            "Review the current uncommitted changes, point out any bugs/regressions or missing tests, and fix the important ones.".to_string(),
        );
        push(
            "Add missing tests",
            "Lock in behavior with focused tests.",
            "Add focused tests for the behavior changed in this session, run them, and fix any failures.".to_string(),
        );
        push(
            "Explain current state",
            "Get a clear status summary and next decision.",
            "Summarize the current project state, what changed, what is risky, and the single best next action.".to_string(),
        );

        // Mandatory: better-over-compatibility + rambo-*.sh (always present).
        let script_prompt = format!(
            "Don't worry about backward compatibility; focus on doing things better, removing bugs, and optimizing. \
Identify the highest-impact improvement in this project right now, implement it, and verify it. \
Also create {script} for a repetitive task in this project (make it executable, with a clear usage comment) so the task can be rerun easily."
        );
        let mut mandatory = NextStep {
            label: "Improve it properly".to_string(),
            rationale: format!("No-compat cleanup + add {script} for repeat work."),
            prompt: script_prompt,
        };
        let mut mandatory_key = norm(&mandatory.prompt);
        if completed.contains(&mandatory_key) {
            // Keep the mandatory no-compat rule but make a fresh, non-duplicate action.
            let alt = format!("{script}.v2");
            mandatory.rationale = format!("No-compat cleanup + add {alt} for repeat work.");
            mandatory.prompt = format!(
                "Don't worry about backward compatibility; focus on doing things better, removing bugs, and optimizing. \
Find the next highest-impact improvement (different from what was already done), implement it, and verify it. \
Also create {alt} for another repetitive task in this project (make it executable, with a clear usage comment)."
            );
            mandatory_key = norm(&mandatory.prompt);
        }
        out.retain(|s| norm(&s.prompt) != mandatory_key);
        if out.len() >= 3 {
            out.truncate(2);
        }
        if !completed.contains(&mandatory_key) {
            out.push(mandatory);
        }
        out.truncate(3);
        self.next_steps = out;
    }

    pub(crate) fn use_next_step(&mut self, idx: usize, cx: &mut gpui::Context<Self>) {
        let Some(step) = self.next_steps.get(idx).cloned() else {
            return;
        };
        self.completed_next_steps.insert(norm(&step.prompt));
        self.next_steps.remove(idx);
        self.send_prompt_text(step.prompt, cx);
    }
}
