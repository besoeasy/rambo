//! Compact, human-readable summaries and previews for tool calls shown in
//! the transcript and permission dialogs.

use serde_json::Value;

const MAX_SUMMARY: usize = 64;
const MAX_PREVIEW_LINES: usize = 12;

fn clip(s: &str, max: usize) -> String {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max {
        return clean;
    }
    let mut out: String = clean.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn str_arg<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| args.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn style_call(name: &str, detail: String) -> String {
    if detail.trim().is_empty() {
        name.to_string()
    } else {
        format!("{name} {}", clip(&detail, MAX_SUMMARY))
    }
}

pub fn format_call(name: &str, args: &Value) -> String {
    match name {
        "read" => style_call(
            name,
            str_arg(args, &["path", "file"]).unwrap_or("").to_string(),
        ),
        "write" => {
            let path = str_arg(args, &["path", "file"]).unwrap_or("");
            let lines = args
                .get("content")
                .and_then(Value::as_str)
                .map(|c| c.lines().count())
                .unwrap_or(0);
            style_call(name, format!("{path} ({lines} lines)"))
        }
        "edit" => {
            let path = str_arg(args, &["path", "file"]).unwrap_or("");
            let (add, del) = edit_counts(args);
            style_call(name, format!("{path} (+{add} -{del})"))
        }
        "patch" => {
            let text = str_arg(args, &["patch"]).unwrap_or("");
            let files = patch_files(text).len();
            let (add, del) = patch_counts(text);
            style_call(name, format!("{files} file(s) (+{add} -{del})"))
        }
        "bash" => style_call(name, str_arg(args, &["command"]).unwrap_or("").to_string()),
        "terminal" => {
            let action = str_arg(args, &["action", "op"]).unwrap_or("run");
            let cmd = str_arg(args, &["command", "cmd"]).unwrap_or("");
            style_call(name, format!("{action} {cmd}"))
        }
        "grep" => {
            let pat = str_arg(args, &["pattern"]).unwrap_or("");
            let path = str_arg(args, &["path"]).unwrap_or(".");
            style_call(name, format!("\"{pat}\" in {path}"))
        }
        "glob" => style_call(name, str_arg(args, &["pattern"]).unwrap_or("").to_string()),
        "ls" => style_call(name, str_arg(args, &["path"]).unwrap_or(".").to_string()),
        "task" => {
            let desc = str_arg(args, &["description"]).unwrap_or("task");
            let mode = str_arg(args, &["mode", "role"]).unwrap_or("");
            style_call(name, format!("{desc} [{mode}]"))
        }
        "question" => style_call(
            name,
            str_arg(args, &["header", "question"])
                .unwrap_or("")
                .to_string(),
        ),
        "web_fetch" => style_call(name, str_arg(args, &["url"]).unwrap_or("").to_string()),
        "web_search" => style_call(name, str_arg(args, &["query"]).unwrap_or("").to_string()),
        "install_tool" => style_call(
            name,
            str_arg(args, &["tool", "name"]).unwrap_or("").to_string(),
        ),
        "git_commit" => style_call(name, str_arg(args, &["message"]).unwrap_or("").to_string()),
        "pr_create" => style_call(name, str_arg(args, &["title"]).unwrap_or("").to_string()),
        "pr_review" => style_call(name, str_arg(args, &["pr"]).unwrap_or("").to_string()),
        n if n.starts_with("lsp_") => {
            let path = str_arg(args, &["path"]).unwrap_or("");
            let line = args.get("line").and_then(Value::as_u64).unwrap_or(0);
            let col = args.get("col").and_then(Value::as_u64).unwrap_or(0);
            let pos = if line > 0 {
                format!("{path}:{line}:{col}")
            } else {
                path.to_string()
            };
            style_call(name, pos)
        }
        _ => {
            let first = args
                .as_object()
                .and_then(|o| o.values().find_map(Value::as_str))
                .unwrap_or("");
            style_call(name, first.to_string())
        }
    }
}

fn edit_counts(args: &Value) -> (usize, usize) {
    let old = args.get("old_string").and_then(Value::as_str).unwrap_or("");
    let new = args.get("new_string").and_then(Value::as_str).unwrap_or("");
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len().saturating_sub(prefix)
        && suffix < new_lines.len().saturating_sub(prefix)
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    (
        new_lines.len().saturating_sub(prefix + suffix),
        old_lines.len().saturating_sub(prefix + suffix),
    )
}

fn patch_files(text: &str) -> Vec<String> {
    let mut files = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("+++ ") {
            let path = rest.trim_start_matches("b/").trim();
            if path != "/dev/null" && !path.is_empty() && !files.iter().any(|f| f == path) {
                files.push(path.to_string());
            }
        }
    }
    files
}

fn patch_counts(text: &str) -> (usize, usize) {
    let mut add = 0;
    let mut del = 0;
    for line in text.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            add += 1;
        } else if line.starts_with('-') {
            del += 1;
        }
    }
    (add, del)
}

fn limit_lines(lines: Vec<String>) -> String {
    let mut out = lines;
    if out.len() > MAX_PREVIEW_LINES {
        let extra = out.len() - MAX_PREVIEW_LINES;
        out.truncate(MAX_PREVIEW_LINES);
        out.push(format!("… +{extra} more line(s)"));
    }
    out.join("\n")
}

fn edit_diff(old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len().saturating_sub(prefix)
        && suffix < new_lines.len().saturating_sub(prefix)
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mut out = Vec::new();
    for line in &old_lines[prefix..old_lines.len().saturating_sub(suffix)] {
        out.push(format!("-{line}"));
    }
    for line in &new_lines[prefix..new_lines.len().saturating_sub(suffix)] {
        out.push(format!("+{line}"));
    }
    if out.is_empty() {
        out.push("(no visible change)".into());
    }
    limit_lines(out)
}

/// Preview text for a tool call: compact diff for edits/writes/patches and
/// command line for shell calls. Returns None when there is nothing useful.
pub fn preview(name: &str, args: &Value) -> Option<String> {
    match name {
        "edit" => {
            let old = args.get("old_string").and_then(Value::as_str).unwrap_or("");
            let new = args.get("new_string").and_then(Value::as_str).unwrap_or("");
            Some(edit_diff(old, new))
        }
        "write" => {
            let content = args.get("content").and_then(Value::as_str).unwrap_or("");
            let lines: Vec<String> = content
                .lines()
                .take(MAX_PREVIEW_LINES)
                .map(|l| format!("+{l}"))
                .collect();
            if lines.is_empty() {
                None
            } else {
                Some(limit_lines(lines))
            }
        }
        "patch" => {
            let text = args.get("patch").and_then(Value::as_str).unwrap_or("");
            let lines: Vec<String> = text
                .lines()
                .filter(|l| {
                    l.starts_with('+')
                        || l.starts_with('-')
                        || l.starts_with("@@")
                        || l.starts_with("+++")
                        || l.starts_with("---")
                })
                .map(str::to_string)
                .collect();
            if lines.is_empty() {
                None
            } else {
                Some(limit_lines(lines))
            }
        }
        "bash" => str_arg(args, &["command"]).map(|c| format!("$ {c}")),
        "terminal" => {
            let cmd = str_arg(args, &["command", "cmd"]).unwrap_or("");
            if cmd.is_empty() {
                None
            } else {
                Some(format!("$ {cmd}"))
            }
        }
        _ => None,
    }
}

/// Multi-line detail shown in the permission modal: action, resource, and a
/// preview of the edit/command.
pub fn permission_detail(name: &str, action: &str, resource: &str, args: &Value) -> String {
    let mut out = format!("{action}: {resource}");
    if let Some(p) = preview(name, args) {
        out.push('\n');
        out.push_str(&p);
    }
    out
}

/// Detail shown under a tool entry when it finishes. Errors keep a truncated
/// output excerpt; successful calls keep their precomputed preview.
pub fn result_detail(_name: &str, content: &str, is_error: bool) -> Option<String> {
    if !is_error {
        return None;
    }
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = trimmed.lines().take(8).map(str::to_string).collect();
    let total = trimmed.lines().count();
    if total > lines.len() {
        lines.push(format!("… +{} more line(s)", total - lines.len()));
    }
    Some(limit_lines(lines))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summarizes_common_tools() {
        assert_eq!(
            format_call("read", &json!({"path": "src/lib.rs"})),
            "read src/lib.rs"
        );
        assert_eq!(
            format_call("bash", &json!({"command": "cargo test --workspace"})),
            "bash cargo test --workspace"
        );
    }

    #[test]
    fn builds_edit_diff_preview() {
        let args = json!({"path": "a.rs", "old_string": "one\ntwo", "new_string": "one\nthree"});
        let p = preview("edit", &args).unwrap();
        assert!(p.contains("-two"));
        assert!(p.contains("+three"));
        assert!(!p.contains(" one"));
        assert!(format_call("edit", &args).contains("+1 -1"));
    }
}
