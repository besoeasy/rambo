//! Session picker catalog and lookup helpers.

use rambo_session::{EntryKind, Session, list_projects, list_sessions, title_of};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug)]
pub struct SessionChoice {
    pub path: PathBuf,
    pub id: String,
    pub title: String,
    pub project: PathBuf,
    pub modified: Option<SystemTime>,
}

impl SessionChoice {
    pub fn short_id(&self) -> String {
        short_id(&self.id)
    }

    pub fn age_label(&self) -> String {
        format_age(self.modified, SystemTime::now())
    }
}

pub fn short_id(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 18 {
        return id.to_string();
    }
    let tail: String = chars[chars.len() - 18..].iter().collect();
    format!("…{tail}")
}

fn choice_for(path: PathBuf, project: &Path) -> SessionChoice {
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    let title = title_of(&path);
    let modified = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
    SessionChoice {
        path,
        id,
        title,
        project: project.to_path_buf(),
        modified,
    }
}

/// Sessions for a project, newest first.
pub fn choices(data_dir: &Path, project: &Path) -> Vec<SessionChoice> {
    list_sessions(data_dir, project)
        .into_iter()
        .map(|path| choice_for(path, project))
        .collect()
}

/// Sessions across all projects, grouped by project order from
/// `list_projects` (default project first, then alphabetical).
#[allow(dead_code)]
pub fn choices_all(data_dir: &Path) -> Vec<SessionChoice> {
    let mut out = Vec::new();
    for (project, sessions) in list_projects(data_dir) {
        for path in sessions {
            out.push(choice_for(path, &project));
        }
    }
    out
}

/// Human-friendly relative age for a session timestamp.
pub fn format_age(modified: Option<SystemTime>, now: SystemTime) -> String {
    let Some(m) = modified else {
        return "-".into();
    };
    let secs = now.duration_since(m).unwrap_or(Duration::ZERO).as_secs();
    if secs < 60 {
        "now".into()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}d", secs / 86_400)
    }
}

/// Append a SessionInfo entry to rename a session (title shown in picker).
pub fn rename_session(path: &Path, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Session name cannot be empty".into());
    }
    let mut session = Session::open(path).map_err(|e| format!("open session: {e}"))?;
    session
        .append(EntryKind::SessionInfo {
            name: name.chars().take(80).collect(),
        })
        .map_err(|e| format!("rename session: {e}"))?;
    Ok(())
}

/// Delete a session file from disk.
pub fn delete_session(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| format!("delete session: {e}"))
}

/// Pick a session by 1-based list index, filename/stem, path, or title text.
pub fn find_choice<'a>(items: &'a [SessionChoice], query: &str) -> Option<&'a SessionChoice> {
    let q = query.trim();
    if q.is_empty() || items.is_empty() {
        return None;
    }
    if let Ok(n) = q.parse::<usize>() {
        if (1..=items.len()).contains(&n) {
            return items.get(n - 1);
        }
    }
    let lower = q.to_lowercase();
    items
        .iter()
        .find(|c| {
            c.id.eq_ignore_ascii_case(q)
                || c.id.to_lowercase().ends_with(&lower)
                || c.path.to_string_lossy().eq_ignore_ascii_case(q)
                || c.path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|name| name.eq_ignore_ascii_case(q))
                    .unwrap_or(false)
        })
        .or_else(|| {
            items.iter().find(|c| {
                c.id.to_lowercase().starts_with(&lower) || c.title.to_lowercase().contains(&lower)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<SessionChoice> {
        vec![
            SessionChoice {
                path: PathBuf::from("/data/sessions/p/20261230-120000_aaaa1111.jsonl"),
                id: "20261230-120000_aaaa1111".into(),
                title: "Fix parser".into(),
                project: PathBuf::from("/data/p"),
                modified: None,
            },
            SessionChoice {
                path: PathBuf::from("/data/sessions/p/20261229-090000_bbbb2222.jsonl"),
                id: "20261229-090000_bbbb2222".into(),
                title: "Add tests".into(),
                project: PathBuf::from("/data/p"),
                modified: None,
            },
        ]
    }

    #[test]
    fn finds_by_index_id_and_title() {
        let items = sample();
        assert_eq!(find_choice(&items, "1").unwrap().title, "Fix parser");
        assert_eq!(find_choice(&items, "2").unwrap().title, "Add tests");
        assert_eq!(find_choice(&items, "bbbb2222").unwrap().title, "Add tests");
        assert_eq!(find_choice(&items, "parser").unwrap().title, "Fix parser");
        assert!(find_choice(&items, "3").is_none());
        assert!(find_choice(&items, "missing").is_none());
    }

    #[test]
    fn shortens_long_ids() {
        let id = "20261230-120000_aaaa1111";
        let short = short_id(id);
        assert!(short.starts_with('…'));
        assert!(short.ends_with("aaaa1111"));
        assert!(short.chars().count() <= 19);
    }

    #[test]
    fn renames_and_deletes_session_file() {
        let dir = std::env::temp_dir().join(format!("rambo-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut session = Session::create(&dir, Path::new("/tmp/p")).unwrap();
        session
            .append_message(rambo_ai::Message::User {
                content: "old title".into(),
            })
            .unwrap();
        let path = session.path.clone().unwrap();
        rename_session(&path, "New title").unwrap();
        assert_eq!(title_of(&path), "New title");
        delete_session(&path).unwrap();
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_relative_age() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert_eq!(format_age(Some(now - Duration::from_secs(10)), now), "now");
        assert_eq!(format_age(Some(now - Duration::from_secs(180)), now), "3m");
        assert_eq!(format_age(Some(now - Duration::from_secs(7200)), now), "2h");
        assert_eq!(
            format_age(Some(now - Duration::from_secs(86_400 * 3)), now),
            "3d"
        );
        assert_eq!(format_age(None, now), "-");
    }
}
