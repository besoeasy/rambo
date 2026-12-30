//! Session picker catalog and lookup helpers.

use rambo_session::{list_sessions, title_of};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct SessionChoice {
    pub path: PathBuf,
    pub id: String,
    pub title: String,
}

impl SessionChoice {
    pub fn short_id(&self) -> String {
        short_id(&self.id)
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

/// Sessions for a project, newest first.
pub fn choices(data_dir: &Path, project: &Path) -> Vec<SessionChoice> {
    list_sessions(data_dir, project)
        .into_iter()
        .map(|path| {
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("session")
                .to_string();
            let title = title_of(&path);
            SessionChoice { path, id, title }
        })
        .collect()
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
                c.id.to_lowercase().starts_with(&lower)
                    || c.title.to_lowercase().contains(&lower)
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
            },
            SessionChoice {
                path: PathBuf::from("/data/sessions/p/20261229-090000_bbbb2222.jsonl"),
                id: "20261229-090000_bbbb2222".into(),
                title: "Add tests".into(),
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
}
