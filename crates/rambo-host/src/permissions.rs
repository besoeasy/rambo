use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PermissionRule {
    pub action: String,
    pub resource: String,
    pub effect: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

/// Destructive shell commands that should ask the user before running.
pub fn is_destructive_shell(cmd: &str) -> bool {
    let c = cmd.trim();
    let patterns = [
        "rm -rf", "rm -fr", "sudo ", "kill ", "pkill ", "killall ", "systemctl stop",
        "systemctl restart", "systemctl disable", "systemctl enable", "dd ", "mkfs", "git reset --hard",
        "git clean", "install ", "remove ", "uninstall ", "upgrade ", "pacman -S", "dnf install",
        "apt-get install", "apt install", "zypper install", "apk add", "chmod -R", "chown -R",
        "mv ", "cp -r", "> /etc/", "tee /etc/",
    ];
    patterns.iter().any(|p| c.contains(p))
}

/// Simple wildcard match where `*` matches any sequence (including `/`).
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut rest = text;
    if let Some(first) = parts.first() {
        if !first.is_empty() {
            let Some(stripped) = rest.strip_prefix(first) else {
                return false;
            };
            rest = stripped;
        }
    }
    for (i, part) in parts.iter().enumerate().skip(1) {
        if part.is_empty() {
            continue;
        }
        let Some(pos) = rest.find(part) else {
            return false;
        };
        if i == parts.len() - 1 && !pattern.ends_with('*') && pos + part.len() != rest.len() {
            return false;
        }
        rest = &rest[pos + part.len()..];
    }
    pattern.ends_with('*') || rest.is_empty()
}

/// Map a tool call to (action, resource).
pub fn classify_tool(tool: &str, args: &Value) -> (String, String) {
    let s = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match tool {
        "bash" => ("shell".into(), s("command")),
        "terminal" => {
            let action = s("action");
            if matches!(action.as_str(), "start" | "send" | "kill") {
                let cmd = s("command");
                let resource = if cmd.is_empty() { s("input") } else { cmd };
                ("shell".into(), resource)
            } else {
                ("read".into(), args.to_string())
            }
        }
        "write" | "edit" | "lsp_rename_symbol" => ("edit".into(), s("path")),
        "patch" => {
            let p = s("path");
            ("edit".into(), if p.is_empty() { "patch".into() } else { p })
        }
        "lsp_code_actions" => {
            if args.get("apply").is_some() {
                ("edit".into(), s("path"))
            } else {
                ("read".into(), args.to_string())
            }
        }
        "git_branch" => {
            let action = s("action");
            let action = if action.is_empty() { "list" } else { action.as_str() };
            if action == "list" {
                ("read".into(), args.to_string())
            } else {
                ("edit".into(), format!("git:{action}"))
            }
        }
        "git_commit" | "git_worktree_create" | "git_worktree_remove" | "pr_create" => {
            ("edit".into(), tool.into())
        }
        "task" => {
            let mode = s("mode");
            let mode = if mode.trim().is_empty() { "explore".to_string() } else { mode };
            let desc = s("description");
            if mode.eq_ignore_ascii_case("build") {
                ("edit".into(), format!("subagent:{desc}"))
            } else {
                ("read".into(), format!("subagent:{mode}:{desc}"))
            }
        }
        "read" | "grep" | "glob" | "ls" | "repo_map" | "lsp_diagnostics" | "lsp_definition"
        | "lsp_references" | "lsp_hover" | "lsp_symbols" | "lsp_call_hierarchy"
        | "lsp_workspace_diagnostics" | "git_status" | "git_diff" | "git_log" | "question"
        | "git_worktree_list" | "pr_review" | "todo_read" | "install_tool" | "list_tools"
        | "web_fetch" | "web_search" => ("read".into(), args.to_string()),
        "execute" => ("execute".into(), "execute".into()),
        _ => ("execute".into(), tool.into()),
    }
}

/// Evaluate ordered rules (last match wins). With no rules, use defaults:
/// read-only and safe edits allowed; destructive shell asks; unknown execute asks.
pub fn decide(rules: &[PermissionRule], action: &str, resource: &str) -> Decision {
    if rules.is_empty() {
        return match action {
            "read" | "edit" => Decision::Allow,
            "shell" => {
                if is_destructive_shell(resource) {
                    Decision::Ask
                } else {
                    Decision::Allow
                }
            }
            _ => Decision::Ask,
        };
    }
    for rule in rules.iter().rev() {
        if (rule.action == action || rule.action == "*")
            && wildcard_match(&rule.resource, resource)
        {
            return match rule.effect.as_str() {
                "allow" => Decision::Allow,
                "deny" => Decision::Deny,
                _ => Decision::Ask,
            };
        }
    }
    Decision::Ask
}

pub fn decide_tool(rules: &[PermissionRule], tool: &str, args: &Value) -> Decision {
    let (action, resource) = classify_tool(tool, args);
    decide(rules, &action, &resource)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_ask_only_destructive_shell() {
        assert_eq!(decide(&[], "shell", "ls -la"), Decision::Allow);
        assert_eq!(decide(&[], "shell", "rm -rf build"), Decision::Ask);
        assert_eq!(decide(&[], "read", "x"), Decision::Allow);
        assert_eq!(decide(&[], "execute", "x"), Decision::Ask);
    }

    #[test]
    fn last_rule_wins() {
        let rules = vec![
            PermissionRule { action: "shell".into(), resource: "*".into(), effect: "ask".into() },
            PermissionRule { action: "shell".into(), resource: "git status*".into(), effect: "allow".into() },
            PermissionRule { action: "shell".into(), resource: "git push*".into(), effect: "deny".into() },
        ];
        assert_eq!(decide(&rules, "shell", "git status --short"), Decision::Allow);
        assert_eq!(decide(&rules, "shell", "git push origin main"), Decision::Deny);
        assert_eq!(decide(&rules, "shell", "npm test"), Decision::Ask);
    }

    #[test]
    fn classifies_tools() {
        assert_eq!(classify_tool("bash", &json!({"command": "pwd"})).0, "shell");
        assert_eq!(classify_tool("write", &json!({"path": "a"})).1, "a");
        assert_eq!(classify_tool("write", &json!({"path": "a"})).0, "edit");
        assert_eq!(classify_tool("patch", &json!({"patch": "..."})).0, "edit");
        assert_eq!(
            classify_tool("lsp_rename_symbol", &json!({"path": "a.rs"})).1,
            "a.rs"
        );
        assert_eq!(classify_tool("lsp_diagnostics", &json!({"path": "a.rs"})).0, "read");
        assert_eq!(classify_tool("git_commit", &json!({"message": "x"})).0, "edit");
        assert_eq!(
            classify_tool("task", &json!({"description": "scan"})).0,
            "read"
        );
        assert_eq!(
            classify_tool("task", &json!({"description": "edit", "mode": "build"})).0,
            "edit"
        );
    }
}
