//! Append-only JSONL session trees (Pi-inspired). Each entry points at its
//! parent; the active leaf defines the branch that becomes model context.

use chrono::Utc;
use rambo_ai::Message;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const SESSION_VERSION: u32 = 3;

/// Auto-clean: keep at most this many sessions per project.
pub const SESSION_KEEP: usize = 100;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionHeader {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u32,
    pub id: String,
    pub timestamp: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub parent_id: Option<String>,
    pub timestamp: String,
    #[serde(flatten)]
    pub kind: EntryKind,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EntryKind {
    Message {
        message: Message,
    },
    ModelChange {
        provider: String,
        model_id: String,
    },
    ThinkingLevelChange {
        thinking_level: String,
    },
    Compaction {
        summary: String,
        first_kept_entry_id: String,
        tokens_before: u64,
    },
    BranchSummary {
        from_id: String,
        summary: String,
    },
    ContextEdit {
        target_id: String,
        replacement: Option<String>,
    },
    Label {
        target_id: String,
        label: Option<String>,
    },
    SessionInfo {
        name: String,
    },
    Custom {
        custom_type: String,
        data: serde_json::Value,
    },
    CustomMessage {
        custom_type: String,
        content: String,
        #[serde(default)]
        display: bool,
    },
    Usage {
        kind: String,
        provider: String,
        model: String,
        input_tokens: u64,
        output_tokens: u64,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("session error: {0}")]
    Json(#[from] serde_json::Error),
}

pub struct Session {
    pub header: SessionHeader,
    pub path: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub leaf: Option<String>,
}

impl Session {
    pub fn create_in_memory(cwd: impl Into<String>) -> Self {
        let header = SessionHeader {
            kind: "session".into(),
            version: SESSION_VERSION,
            id: Uuid::new_v4().to_string(),
            timestamp: Utc::now().to_rfc3339(),
            cwd: cwd.into(),
            parent_session: None,
        };
        Self {
            header,
            path: None,
            entries: Vec::new(),
            leaf: None,
        }
    }

    /// Create a persistent session file under `dir`.
    pub fn create(dir: &Path, cwd: &Path) -> Result<Self, SessionError> {
        fs::create_dir_all(dir)?;
        let id = Uuid::new_v4().to_string();
        let ts = Utc::now().format("%Y%m%d-%H%M%S").to_string();
        let path = dir.join(format!("{ts}_{}.jsonl", &id[..8]));
        let mut s = Self::create_in_memory(cwd.to_string_lossy().to_string());
        s.header.id = id;
        s.path = Some(path);
        s.persist_header()?;
        // Keep the project's session bucket tidy: newest SESSION_KEEP only.
        if let Some(current) = s.path.clone() {
            let _ = prune_sessions_in_dir(dir, SESSION_KEEP, Some(&current));
        }
        Ok(s)
    }

    pub fn open(path: &Path) -> Result<Self, SessionError> {
        let file = fs::File::open(path)?;
        let reader = BufReader::new(file);
        let mut lines = reader.lines();
        let first = lines.next().ok_or_else(|| {
            SessionError::Json(serde_json::Error::io(std::io::Error::other("empty")))
        })??;
        let header: SessionHeader = serde_json::from_str(&first)?;
        let mut entries = Vec::new();
        for line in lines {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            entries.push(serde_json::from_str::<Entry>(&line)?);
        }
        let leaf = entries.last().map(|e| e.id.clone());
        Ok(Self {
            header,
            path: Some(path.to_path_buf()),
            entries,
            leaf,
        })
    }

    fn persist_header(&self) -> Result<(), SessionError> {
        if let Some(p) = &self.path {
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut f = OpenOptions::new().create(true).append(true).open(p)?;
            writeln!(f, "{}", serde_json::to_string(&self.header)?)?;
        }
        Ok(())
    }

    /// Append a new entry as a child of the current leaf and make it the leaf.
    pub fn append(&mut self, kind: EntryKind) -> Result<Entry, SessionError> {
        let entry = Entry {
            id: Uuid::new_v4().simple().to_string()[..8].to_string(),
            parent_id: self.leaf.clone(),
            timestamp: Utc::now().to_rfc3339(),
            kind,
        };
        if let Some(p) = &self.path {
            let mut f = OpenOptions::new().create(true).append(true).open(p)?;
            writeln!(f, "{}", serde_json::to_string(&entry)?)?;
        }
        self.leaf = Some(entry.id.clone());
        self.entries.push(entry.clone());
        Ok(entry)
    }

    pub fn append_message(&mut self, message: Message) -> Result<Entry, SessionError> {
        self.append(EntryKind::Message { message })
    }

    pub fn append_usage(
        &mut self,
        kind: &str,
        provider: &str,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> Result<Entry, SessionError> {
        self.append(EntryKind::Usage {
            kind: kind.into(),
            provider: provider.into(),
            model: model.into(),
            input_tokens,
            output_tokens,
        })
    }

    /// Total model usage recorded on the active branch of this session.
    pub fn usage_totals(&self) -> (u64, u64) {
        let mut input = 0u64;
        let mut output = 0u64;
        for e in self.path_to(None) {
            if let EntryKind::Usage {
                input_tokens,
                output_tokens,
                ..
            } = &e.kind
            {
                input = input.saturating_add(*input_tokens);
                output = output.saturating_add(*output_tokens);
            }
        }
        (input, output)
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Path from root to the given leaf (or current leaf).
    pub fn path_to(&self, leaf: Option<&str>) -> Vec<&Entry> {
        let mut target = leaf.map(str::to_string).or_else(|| self.leaf.clone());
        let mut out = Vec::new();
        let mut guard = 0;
        while let Some(id) = target {
            guard += 1;
            if guard > self.entries.len() + 1 {
                break;
            }
            let Some(e) = self.entry(&id) else { break };
            out.push(e);
            target = e.parent_id.clone();
        }
        out.reverse();
        out
    }

    /// Navigate to an existing entry (creates a branch on the next append).
    pub fn set_leaf(&mut self, id: &str) -> bool {
        if self.entry(id).is_some() {
            self.leaf = Some(id.to_string());
            true
        } else {
            false
        }
    }

    /// Build the model-visible message list for the active branch, honoring
    /// the latest compaction entry (summary replaces older messages).
    pub fn context_messages(&self) -> Vec<Message> {
        let path = self.path_to(None);
        let last_compaction = path
            .iter()
            .rposition(|e| matches!(e.kind, EntryKind::Compaction { .. }));
        let mut out = Vec::new();
        if let Some(ci) = last_compaction {
            let c = path[ci];
            if let EntryKind::Compaction {
                summary,
                first_kept_entry_id,
                ..
            } = &c.kind
            {
                let keep_idx = path
                    .iter()
                    .position(|e| e.id == *first_kept_entry_id)
                    .unwrap_or(ci + 1);
                out.push(Message::user(format!(
                    "[Compaction summary of earlier conversation]\n{summary}"
                )));
                for (idx, e) in path.iter().enumerate() {
                    if idx == ci || idx < keep_idx {
                        continue;
                    }
                    push_context_entry(e, &mut out);
                }
                return out;
            }
        }
        for e in path {
            push_context_entry(e, &mut out);
        }
        out
    }

    pub fn title(&self) -> String {
        let mut first_user: Option<String> = None;
        let mut named: Option<String> = None;
        for e in self.path_to(None) {
            match &e.kind {
                EntryKind::SessionInfo { name } if !name.trim().is_empty() => {
                    named = Some(name.clone());
                }
                EntryKind::Message {
                    message: Message::User { content, images },
                } if first_user.is_none() => {
                    let title: String = if content.trim().is_empty() && !images.is_empty() {
                        format!("[{} image{}]", images.len(), if images.len() == 1 { "" } else { "s" })
                    } else {
                        content.chars().take(60).collect()
                    };
                    first_user = Some(title);
                }
                _ => {}
            }
        }
        named.or(first_user).unwrap_or_else(|| "New session".into())
    }

    /// Fork the active branch into a new session at `path`.
    pub fn fork(&self, path: &Path) -> Result<Self, SessionError> {
        let mut child = Self::create_in_memory(self.header.cwd.clone());
        child.header.parent_session = self.path.as_ref().map(|p| p.to_string_lossy().to_string());
        child.path = Some(path.to_path_buf());
        child.persist_header()?;
        for e in self.path_to(None) {
            child.append(e.kind.clone())?;
        }
        Ok(child)
    }
}

fn push_context_entry(e: &Entry, out: &mut Vec<Message>) {
    match &e.kind {
        EntryKind::Message { message } => out.push(message.clone()),
        EntryKind::CustomMessage {
            content,
            custom_type,
            ..
        } => out.push(Message::user(format!("[{custom_type}] {content}"))),
        EntryKind::BranchSummary { summary, .. } => {
            out.push(Message::user(format!("[Branch summary]\n{summary}")))
        }
        _ => {}
    }
}

/// Directory for sessions of a cwd under the data dir (Pi-style sanitized path).
pub fn session_dir(data_dir: &Path, cwd: &Path) -> PathBuf {
    let s = cwd.to_string_lossy();
    let cleaned: String = s
        .trim_start_matches('/')
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c == ':' {
                '-'
            } else {
                c
            }
        })
        .collect();
    data_dir.join("sessions").join(format!("--{cleaned}--"))
}

/// Project path recorded in a session file's header (exact, unlike the
/// lossy bucket-dir name which cannot tell `-` from `/`).
fn header_cwd(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut line = String::new();
    BufReader::new(file).read_line(&mut line).ok()?;
    let header: SessionHeader = serde_json::from_str(line.trim()).ok()?;
    (!header.cwd.is_empty()).then_some(header.cwd)
}

/// All projects that own sessions, grouped project -> sessions (newest
/// first). No session is listed outside a project: the project is taken
/// from the session header `cwd`. The default project (/tmp/rambo) sorts
/// first, the rest alphabetically.
pub fn list_projects(data_dir: &Path) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let root = data_dir.join("sessions");
    let Ok(rd) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut out: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    for e in rd.flatten() {
        let bucket = e.path();
        if !bucket.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(&bucket) else {
            continue;
        };
        let mut sessions: Vec<PathBuf> = rd
            .filter_map(|x| x.ok().map(|x| x.path()))
            .filter(|p| p.extension().map(|x| x == "jsonl").unwrap_or(false))
            .collect();
        sessions.sort();
        sessions.reverse();
        let Some(mut iter) = sessions.iter().next().map(|p| header_cwd(p)) else {
            continue;
        };
        let Some(cwd) = iter
            .take()
            .or_else(|| sessions.iter().find_map(|p| header_cwd(p)))
        else {
            continue;
        };
        out.push((PathBuf::from(cwd), sessions));
    }
    out.sort_by(|a, b| {
        let rank = |p: &PathBuf| (p != &PathBuf::from("/tmp/rambo")) as u8;
        rank(&a.0).cmp(&rank(&b.0)).then_with(|| a.0.cmp(&b.0))
    });
    out
}

/// Delete the oldest `*.jsonl` sessions in `dir` until at most `keep`
/// remain. `active` (the current session) is never deleted. Session
/// filenames start with a timestamp, so ascending name order is oldest
/// first. Returns the number of removed files.
pub fn prune_sessions_in_dir(
    dir: &Path,
    keep: usize,
    active: Option<&Path>,
) -> std::io::Result<usize> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Ok(0);
    };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "jsonl").unwrap_or(false))
        .collect();
    if files.len() <= keep {
        return Ok(0);
    }
    files.sort(); // oldest timestamp prefix first
    let mut excess = files.len() - keep;
    let mut removed = 0;
    for p in files {
        if excess == 0 {
            break;
        }
        if Some(p.as_path()) == active {
            continue;
        }
        if fs::remove_file(&p).is_ok() {
            removed += 1;
            excess -= 1;
        }
    }
    Ok(removed)
}

/// Lightweight title lookup from a JSONL session file: latest SessionInfo
/// name wins, otherwise the first user message (avoids parsing into Message).
pub fn title_of(path: &Path) -> String {
    let Ok(file) = fs::File::open(path) else {
        return "New session".into();
    };
    let reader = BufReader::new(file);
    let mut lines = reader.lines();
    let _ = lines.next(); // header
    let mut first_user: Option<String> = None;
    let mut named: Option<String> = None;
    for line in lines.flatten() {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Entry>(&line) else {
            continue;
        };
        match entry.kind {
            EntryKind::SessionInfo { name } if !name.trim().is_empty() => {
                named = Some(name.chars().take(80).collect());
            }
            EntryKind::Message {
                message: Message::User { content, images },
            } if first_user.is_none() => {
                let title = content.trim().lines().next().unwrap_or("").trim();
                if !title.is_empty() && !title.starts_with('[') {
                    first_user = Some(title.chars().take(64).collect());
                } else if !images.is_empty() {
                    first_user = Some(format!("[{} image{}]", images.len(), if images.len() == 1 { "" } else { "s" }));
                }
            }
            _ => {}
        }
    }
    named.or(first_user).unwrap_or_else(|| "New session".into())
}

pub fn list_sessions(data_dir: &Path, cwd: &Path) -> Vec<PathBuf> {
    let dir = session_dir(data_dir, cwd);
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "jsonl").unwrap_or(false))
        .collect();
    out.sort();
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_branch_and_context() {
        let mut s = Session::create_in_memory("/tmp/p");
        let a = s
            .append_message(Message::user("hello"))
            .unwrap();
        let b = s
            .append_message(Message::Assistant {
                content: "hi".into(),
                tool_calls: vec![],
            })
            .unwrap();
        assert_eq!(s.context_messages().len(), 2);
        s.set_leaf(&a.id);
        s.append_message(Message::user("branch"))
        .unwrap();
        assert_eq!(s.context_messages().len(), 2);
        assert_eq!(s.entries.len(), 3);
        s.set_leaf(&b.id);
        assert_eq!(s.context_messages().len(), 2);
    }

    #[test]
    fn compaction_replaces_old_messages() {
        let mut s = Session::create_in_memory("/tmp/p");
        s.append_message(Message::user("u1"))
        .unwrap();
        let keep = s
            .append_message(Message::Assistant {
                content: "a1".into(),
                tool_calls: vec![],
            })
            .unwrap();
        s.append(EntryKind::Compaction {
            summary: "we talked".into(),
            first_kept_entry_id: keep.id.clone(),
            tokens_before: 100,
        })
        .unwrap();
        s.append_message(Message::user("u2"))
        .unwrap();
        let ctx = s.context_messages();
        assert_eq!(ctx.len(), 3);
        match &ctx[0] {
            Message::User { content, .. } => assert!(content.contains("we talked")),
            _ => panic!(),
        }
        assert!(matches!(&ctx[2], Message::User { content, .. } if content == "u2"));
    }

    #[test]
    fn roundtrip_file() {
        let dir = std::env::temp_dir().join(format!("rambo-sess-{}", Uuid::new_v4()));
        let mut s = Session::create(&dir, Path::new("/tmp/p")).unwrap();
        s.append_message(Message::user("persist"))
        .unwrap();
        let path = s.path.clone().unwrap();
        let loaded = Session::open(&path).unwrap();
        assert_eq!(loaded.context_messages().len(), 1);
        assert_eq!(loaded.leaf, s.leaf);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn roundtrips_user_images() {
        let dir = std::env::temp_dir().join(format!("rambo-img-{}", Uuid::new_v4()));
        let mut s = Session::create(&dir, Path::new("/tmp/p")).unwrap();
        s.append_message(Message::user_with_images(
            "look",
            vec![rambo_ai::ImageAttachment { mime: "image/png".into(), base64: "AAAA".into() }],
        ))
        .unwrap();
        let path = s.path.clone().unwrap();
        let loaded = Session::open(&path).unwrap();
        match &loaded.context_messages()[0] {
            Message::User { content, images } => {
                assert_eq!(content, "look");
                assert_eq!(images.len(), 1);
                assert_eq!(images[0].base64, "AAAA");
            }
            _ => panic!(),
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn title_of_reads_first_user_message_without_full_open() {
        let dir = std::env::temp_dir().join(format!("rambo-title-{}", Uuid::new_v4()));
        let mut s = Session::create(&dir, Path::new("/tmp/p")).unwrap();
        s.append_message(Message::user("Fix the login crash\nmore detail"))
        .unwrap();
        s.append_message(Message::Assistant {
            content: "ok".into(),
            tool_calls: vec![],
        })
        .unwrap();
        let path = s.path.clone().unwrap();
        assert_eq!(title_of(&path), "Fix the login crash");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn prune_keeps_newest_and_active() {
        let dir = std::env::temp_dir().join(format!("rambo-prune-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        for i in 0..105 {
            let name = format!("20260101-0000{i:02}_x.jsonl");
            fs::write(dir.join(&name), "{}\n").unwrap();
        }
        let active = dir.join("20260101-000000_x.jsonl"); // oldest, but active
        let removed = prune_sessions_in_dir(&dir, 100, Some(&active)).unwrap();
        assert_eq!(removed, 5);
        let left: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 100);
        assert!(active.exists(), "active session must survive prune");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_projects_groups_sessions_under_project() {
        let data = std::env::temp_dir().join(format!("rambo-projs-{}", Uuid::new_v4()));
        for cwd in ["/tmp/rambo", "/home/u/my-proj"] {
            let dir = session_dir(&data, Path::new(cwd));
            let _s = Session::create(&dir, Path::new(cwd)).unwrap();
        }
        let projects = list_projects(&data);
        assert_eq!(projects.len(), 2);
        // Default project first, exact header cwd preserved.
        assert_eq!(projects[0].0, PathBuf::from("/tmp/rambo"));
        assert_eq!(projects[0].1.len(), 1);
        assert_eq!(projects[1].0, PathBuf::from("/home/u/my-proj"));
        assert_eq!(list_sessions(&data, Path::new("/tmp/rambo")).len(), 1);
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn session_dir_sanitizes() {
        let d = session_dir(Path::new("/data"), Path::new("/home/u/proj"));
        assert!(d.ends_with("--home-u-proj--"));
    }
}
