//! Translate child Agent events into compact live subagent progress.

use rambo_agent::{AgentEvent, SubagentProgress};
use serde_json::Value;
use std::collections::HashMap;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

const MAX_DETAIL_CHARS: usize = 160;

pub(super) fn emit(
    tx: Option<&UnboundedSender<AgentEvent>>,
    call_id: &Option<String>,
    progress: SubagentProgress,
) {
    let Some(tx) = tx else { return };
    let _ = tx.send(AgentEvent::Subagent {
        call_id: call_id.clone(),
        progress,
    });
}

/// Forward a child agent's event stream to the parent event channel as
/// `AgentEvent::Subagent` progress updates.
pub(super) async fn forward(
    call_id: Option<String>,
    mut rx: UnboundedReceiver<AgentEvent>,
    tx: UnboundedSender<AgentEvent>,
) {
    let mut preview = String::new();
    let mut last_sent = String::new();
    let mut active_tools: HashMap<String, String> = HashMap::new();
    while let Some(ev) = rx.recv().await {
        match ev {
            AgentEvent::TextDelta(delta) => {
                append_preview(&mut preview, &delta);
                send_activity(&tx, &call_id, &preview, &mut last_sent);
            }
            AgentEvent::ThinkingDelta(_) => {
                send_activity(&tx, &call_id, "thinking…", &mut last_sent);
            }
            AgentEvent::ToolStart {
                id,
                name,
                arguments,
            } => {
                preview.clear();
                let what = tool_activity(&name, &arguments);
                active_tools.insert(id, what.clone());
                send_activity(&tx, &call_id, &what, &mut last_sent);
            }
            AgentEvent::ToolEnd {
                id,
                name,
                is_error,
                ..
            } => {
                let base = active_tools
                    .remove(&id)
                    .unwrap_or_else(|| name.clone());
                let what = format!("{base} {}", if is_error { "failed" } else { "done" });
                send_activity(&tx, &call_id, &what, &mut last_sent);
            }
            AgentEvent::ProviderFallback { from, to, .. } => {
                send_activity(
                    &tx,
                    &call_id,
                    &format!("fallback {from} → {to}"),
                    &mut last_sent,
                );
            }
            AgentEvent::VerifyFailed(_) => {
                send_activity(&tx, &call_id, "verification failed; fixing…", &mut last_sent);
            }
            AgentEvent::Compacted { .. } => {
                send_activity(&tx, &call_id, "compacting context…", &mut last_sent);
            }
            AgentEvent::Error(e) => {
                send_activity(&tx, &call_id, &format!("error: {e}"), &mut last_sent);
            }
            _ => {}
        }
    }
}

fn send_activity(
    tx: &UnboundedSender<AgentEvent>,
    call_id: &Option<String>,
    raw: &str,
    last_sent: &mut String,
) {
    let detail = normalize_detail(raw);
    if detail.is_empty() || detail == *last_sent {
        return;
    }
    *last_sent = detail.clone();
    let _ = tx.send(AgentEvent::Subagent {
        call_id: call_id.clone(),
        progress: SubagentProgress::Activity { detail },
    });
}

fn append_preview(buf: &mut String, delta: &str) {
    for ch in delta.chars() {
        if ch == '\n' || ch == '\r' || ch == '\t' {
            buf.push(' ');
        } else {
            buf.push(ch);
        }
    }
    let count = buf.chars().count();
    if count > MAX_DETAIL_CHARS * 2 {
        let skip = count - MAX_DETAIL_CHARS;
        *buf = buf.chars().skip(skip).collect();
    }
}

fn normalize_detail(raw: &str) -> String {
    let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= MAX_DETAIL_CHARS {
        return cleaned;
    }
    let mut out: String = cleaned.chars().take(MAX_DETAIL_CHARS - 1).collect();
    out.push('…');
    out
}

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn short(raw: &str, max: usize) -> String {
    let cleaned = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= max {
        return cleaned;
    }
    let mut out: String = cleaned.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub(super) fn tool_activity(name: &str, args: &Value) -> String {
    let detail = match name {
        "read" | "write" | "edit" | "lsp_rename_symbol" => {
            arg(args, "path").map(|p| format!("{name} {p}"))
        }
        "grep" => arg(args, "pattern").map(|p| match arg(args, "path") {
            Some(path) => format!("grep {p:?} in {path}"),
            None => format!("grep {p:?}"),
        }),
        "glob" => arg(args, "pattern").map(|p| format!("glob {p}")),
        "bash" => arg(args, "command").map(|c| format!("bash {}", short(c, 64))),
        "terminal" => arg(args, "command").map(|c| format!("terminal {}", short(c, 64))),
        "patch" => Some("patch".into()),
        "web_fetch" => arg(args, "url").map(|u| format!("fetch {u}")),
        "web_search" => arg(args, "query").map(|q| format!("search {q:?}")),
        "todo_write" => Some("update todos".into()),
        "lsp_code_actions" | "lsp_diagnostics" | "lsp_definition" | "lsp_references"
        | "lsp_hover" | "lsp_symbols" | "lsp_workspace_diagnostics" | "lsp_call_hierarchy" => {
            arg(args, "path").map(|p| format!("{name} {p}"))
        }
        _ => None,
    };
    normalize_detail(&detail.unwrap_or_else(|| name.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summarizes_tool_activity() {
        assert_eq!(
            tool_activity("read", &json!({"path": "src/lib.rs"})),
            "read src/lib.rs"
        );
        assert_eq!(
            tool_activity("grep", &json!({"pattern": "needle", "path": "src"})),
            "grep \"needle\" in src"
        );
        assert_eq!(
            tool_activity("bash", &json!({"command": "cargo test\n--all"})),
            "bash cargo test --all"
        );
        assert_eq!(tool_activity("patch", &json!({})), "patch");
    }

    #[tokio::test]
    async fn forwards_child_events_as_live_activity() {
        let (child_tx, child_rx) = tokio::sync::mpsc::unbounded_channel();
        let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel();
        let handle = tokio::spawn(forward(Some("call-1".into()), child_rx, out_tx));

        child_tx
            .send(AgentEvent::ThinkingDelta("hmm".into()))
            .unwrap();
        child_tx
            .send(AgentEvent::ToolStart {
                id: "t1".into(),
                name: "read".into(),
                arguments: json!({"path": "src/lib.rs"}),
            })
            .unwrap();
        child_tx
            .send(AgentEvent::ToolEnd {
                id: "t1".into(),
                name: "read".into(),
                content: "ok".into(),
                is_error: false,
            })
            .unwrap();
        child_tx
            .send(AgentEvent::ToolStart {
                id: "t2".into(),
                name: "grep".into(),
                arguments: json!({"pattern": "needle"}),
            })
            .unwrap();
        drop(child_tx);
        handle.await.unwrap();

        let mut details = Vec::new();
        while let Ok(ev) = out_rx.try_recv() {
            match ev {
                AgentEvent::Subagent { call_id, progress } => {
                    assert_eq!(call_id.as_deref(), Some("call-1"));
                    if let SubagentProgress::Activity { detail } = progress {
                        details.push(detail);
                    }
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }
        assert_eq!(
            details,
            vec![
                "thinking…",
                "read src/lib.rs",
                "read src/lib.rs done",
                "grep \"needle\""
            ]
        );
    }

    #[test]
    fn bounds_and_collapses_text_previews() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let call_id = Some("c".into());
        let mut last = String::new();
        let long = "line one\nline two ".repeat(40);
        send_activity(&tx, &call_id, &long, &mut last);
        let detail = match rx.try_recv().unwrap() {
            AgentEvent::Subagent {
                progress: SubagentProgress::Activity { detail },
                ..
            } => detail,
            _ => panic!("expected activity"),
        };
        assert!(!detail.contains('\n'));
        assert_eq!(detail.chars().count(), MAX_DETAIL_CHARS);
        assert!(detail.ends_with('…'));
    }
}
