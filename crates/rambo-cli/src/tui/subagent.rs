//! TUI presentation of live subagent progress.

use crate::tui::app::{App, Entry, EntryKind};
use rambo_agent::SubagentProgress;

const MAX_DETAIL_CHARS: usize = 160;
const MAX_DESCRIPTION_CHARS: usize = 48;

/// Apply a live subagent progress event to its parent `task` tool entry and
/// return an optional global footer status update.
pub fn apply(app: &mut App, call_id: Option<&str>, progress: SubagentProgress) -> Option<String> {
    match progress {
        SubagentProgress::Started {
            description,
            mode,
            role,
            model,
        } => {
            let description = clip(&description, MAX_DESCRIPTION_CHARS);
            let title = format!(
                "task · {description} [{} · {}]",
                mode.as_str(),
                role.as_str()
            );
            let detail = format!("starting with {model}…");
            set_entry(app, call_id, title, detail.clone());
            Some(format!(
                "Subagent {}: starting ({model})",
                if description.is_empty() {
                    "task"
                } else {
                    &description
                }
            ))
        }
        SubagentProgress::Activity { detail } => {
            let detail = clean(&detail);
            if detail.is_empty() {
                return None;
            }
            set_detail(app, call_id, detail.clone());
            Some(format!("Subagent: {detail}"))
        }
        SubagentProgress::Completed { ok, detail } => {
            let detail = detail.as_deref().map(clean).filter(|d| !d.is_empty());
            let line = match (ok, detail) {
                (true, Some(d)) => format!("✓ {d}"),
                (true, None) => "✓ completed".into(),
                (false, Some(d)) => format!("✗ {d}"),
                (false, None) => "✗ failed".into(),
            };
            set_detail(app, call_id, line);
            Some(if ok {
                "Subagent completed".into()
            } else {
                "Subagent failed".into()
            })
        }
    }
}

fn find_entry_mut<'a>(app: &'a mut App, call_id: Option<&str>) -> Option<&'a mut Entry> {
    if let Some(id) = call_id {
        return app
            .entries
            .iter_mut()
            .rev()
            .find(|e| e.kind == EntryKind::Tool && e.tool_id.as_deref() == Some(id));
    }
    app.entries.iter_mut().rev().find(|e| {
        e.kind == EntryKind::Tool
            && e.status.as_deref() == Some("running")
            && e.text.starts_with("task")
    })
}

fn set_entry(app: &mut App, call_id: Option<&str>, title: String, detail: String) {
    if let Some(entry) = find_entry_mut(app, call_id) {
        entry.kind = EntryKind::Tool;
        entry.text = title;
        entry.detail = Some(detail);
        return;
    }
    let Some(id) = call_id else { return };
    let mut entry = Entry::new(EntryKind::Tool, title);
    entry.tool_id = Some(id.to_string());
    entry.status = Some("running".into());
    entry.detail = Some(detail);
    app.entries.push(entry);
}

fn set_detail(app: &mut App, call_id: Option<&str>, detail: String) {
    if let Some(entry) = find_entry_mut(app, call_id) {
        entry.detail = Some(detail);
        return;
    }
    let Some(id) = call_id else { return };
    let mut entry = Entry::new(EntryKind::Tool, "task");
    entry.tool_id = Some(id.to_string());
    entry.status = Some("running".into());
    entry.detail = Some(detail);
    app.entries.push(entry);
}

fn clean(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&collapsed, MAX_DETAIL_CHARS)
}

fn clip(raw: &str, max: usize) -> String {
    if raw.chars().count() <= max {
        return raw.to_string();
    }
    let mut out: String = raw.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rambo_agent::{SubagentMode, SubagentModel};

    fn app() -> App {
        App::new(
            "/tmp".into(),
            "/tmp".into(),
            "mock".into(),
            "session".into(),
            Vec::new(),
        )
    }

    #[test]
    fn updates_task_entry_through_started_activity_and_completion() {
        let mut app = app();
        app.push_tool_start("call-1".into(), "task".into());
        let status = apply(
            &mut app,
            Some("call-1"),
            SubagentProgress::Started {
                description: "scan parser".into(),
                mode: SubagentMode::Explore,
                role: SubagentModel::Small,
                model: "small-m".into(),
            },
        )
        .unwrap();
        assert!(status.contains("scan parser"));
        let entry = app.entries.last().unwrap();
        assert_eq!(entry.kind, EntryKind::Tool);
        assert!(entry.text.contains("scan parser"));
        assert!(entry.text.contains("explore · small"));
        assert!(entry.detail.as_deref().unwrap().contains("small-m"));

        let status = apply(
            &mut app,
            Some("call-1"),
            SubagentProgress::Activity {
                detail: "read src/lib.rs".into(),
            },
        )
        .unwrap();
        assert_eq!(status, "Subagent: read src/lib.rs");
        assert_eq!(
            app.entries.last().unwrap().detail.as_deref(),
            Some("read src/lib.rs")
        );

        apply(
            &mut app,
            Some("call-1"),
            SubagentProgress::Completed {
                ok: true,
                detail: Some("Found the parser entry point.".into()),
            },
        );
        let entry = app.entries.last().unwrap();
        assert!(entry.detail.as_deref().unwrap().starts_with("✓ "));
        assert!(entry.text.contains("scan parser"));

        app.push_tool_end("call-1", "task", false);
        let entry = app.entries.last().unwrap();
        assert_eq!(entry.status.as_deref(), Some("ok"));
        assert!(
            entry
                .detail
                .as_deref()
                .unwrap()
                .contains("parser entry point")
        );
    }

    #[test]
    fn creates_missing_entry_and_cleans_long_details() {
        let mut app = app();
        apply(
            &mut app,
            Some("orphan"),
            SubagentProgress::Activity {
                detail: format!("line one\nline two {}", "x ".repeat(200)),
            },
        );
        let entry = app.entries.last().unwrap();
        assert_eq!(entry.tool_id.as_deref(), Some("orphan"));
        let detail = entry.detail.as_deref().unwrap();
        assert!(!detail.contains('\n'));
        assert_eq!(detail.chars().count(), MAX_DETAIL_CHARS);
        assert!(detail.ends_with('…'));
    }

    #[test]
    fn completion_defaults_when_detail_is_missing() {
        let mut app = app();
        app.push_tool_start("c".into(), "task".into());
        apply(
            &mut app,
            Some("c"),
            SubagentProgress::Completed {
                ok: false,
                detail: None,
            },
        );
        assert_eq!(
            app.entries.last().unwrap().detail.as_deref(),
            Some("✗ failed")
        );
    }
}
