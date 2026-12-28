//! Project/session ownership: every session lives under exactly one
//! project (its canonical directory, recorded in the session header).
//! There is no floating session — creation always goes through
//! `session_dir(root, project)`, and failures fall back to the default
//! project (/tmp/rambo) instead of an unpersisted in-memory session.

use crate::actions::{list_project_files, transcript_from_session};
use crate::terminal::spawn_shell;
use crate::{Page, RamboApp};
use gpui::Context;
use rambo_host::snapshots::SnapshotStore;
use rambo_host::{default_project, ensure_project};
use rambo_session::{Session, list_sessions, session_dir};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Open the newest session of `project`, creating one under it if none
/// exists. On failure, falls back to a session under the default project
/// so a session never dangles without a project.
pub(crate) fn open_or_create_session(project: &Path, root: &Path) -> Session {
    let dir = session_dir(root, project);
    if let Some(p) = list_sessions(root, project).into_iter().next() {
        if let Ok(s) = Session::open(&p) {
            return s;
        }
    }
    match Session::create(&dir, project) {
        Ok(s) => s,
        Err(_) => {
            let def = default_project();
            if def != project {
                let ddir = session_dir(root, &def);
                if let Ok(s) = Session::create(&ddir, &def) {
                    return s;
                }
                if let Some(p) = list_sessions(root, &def).into_iter().next() {
                    if let Ok(s) = Session::open(&p) {
                        return s;
                    }
                }
            }
            // Last resort only (data dir unwritable): unpersisted scratch.
            Session::create_in_memory(project.to_string_lossy().into_owned())
        }
    }
}

/// Files with uncommitted changes (git porcelain, project-relative).
pub(crate) fn changed_files(project: &Path) -> Vec<String> {
    let Ok(o) = Command::new("git")
        .args(["-C", &project.to_string_lossy(), "status", "--porcelain"])
        .output()
    else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let p = l.get(3..)?;
            let p = p.rsplit(" -> ").next().unwrap_or(p).trim().trim_matches('"');
            (!p.is_empty()).then(|| p.to_string())
        })
        .collect()
}

impl RamboApp {
    pub(crate) fn refresh_changes(&mut self) {
        self.snapshot_count = self.snapshots.list().len();
        let p = &self.project;
        let out = Command::new("git")
            .args(["-C", &p.to_string_lossy(), "status", "--short"])
            .output();
        let text = match out {
            Ok(o) if o.status.success() => {
                let mut s = String::from_utf8_lossy(&o.stdout).to_string();
                if s.trim().is_empty() {
                    s.push_str("(clean working tree)\n");
                }
                if let Ok(d) = Command::new("git")
                    .args(["-C", &p.to_string_lossy(), "diff", "--stat"])
                    .output()
                {
                    s.push_str(&String::from_utf8_lossy(&d.stdout));
                }
                s
            }
            _ => "Not a git repository.".into(),
        };
        self.changes_text = text;
    }

    pub(crate) fn refresh_files(&mut self) {
        self.files = list_project_files(&self.project);
    }

    pub(crate) fn open_file(&mut self, rel: &str, cx: &mut Context<Self>) {
        let full = self.project.join(rel);
        let content = std::fs::read(&full)
            .map(|b| String::from_utf8_lossy(&b).to_string())
            .unwrap_or_default();
        self.editor_content = content;
        self.editor_cursor = self.editor_content.len();
        self.editor_path = Some(full);
        self.editor_dirty = false;
        self.page = Page::Files;
        self.status = format!("Opened {rel}");
        cx.notify();
    }

    pub(crate) fn save_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.editor_path.clone() {
            // Mark before writing (held >=5s past the save): if another
            // Rambo instance holds this file, refuse instead of clobber.
            match rambo_tools::filelock::try_mark_file(&self.host.paths.root, &path) {
                Ok(_mark) => match std::fs::write(&path, &self.editor_content) {
                    Ok(_) => {
                        self.editor_dirty = false;
                        self.status = format!("Saved {}", path.display());
                        self.refresh_files();
                        self.refresh_changes();
                    }
                    Err(e) => self.status = format!("Save failed: {e}"),
                },
                Err(e) => self.status = format!("Save blocked: {e}"),
            }
        }
        cx.notify();
    }

    pub(crate) fn new_session(&mut self, cx: &mut Context<Self>) {
        let dir = session_dir(&self.host.paths.root, &self.project);
        match Session::create(&dir, &self.project) {
            Ok(s) => {
                self.session = s;
                self.usage_total = Default::default();
                self.last_input_tokens = 0;
                self.sessions = list_sessions(&self.host.paths.root, &self.project);
                self.transcript.clear();
                self.current_prompt = None;
                self.expanded_tools.clear();
                self.status = "New session".into();
            }
            Err(e) => self.status = format!("New session failed: {e}"),
        }
        cx.notify();
    }

    pub(crate) fn open_session(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match Session::open(&path) {
            Ok(s) => {
                let cwd = PathBuf::from(&s.header.cwd);
                let current = self.project.to_string_lossy().into_owned();
                if !cwd.as_os_str().is_empty() && cwd.to_string_lossy() != current {
                    // Session belongs to another project: switch context to
                    // that project first, then open this exact session.
                    self.load_project(cwd, cx);
                }
                self.session = s;
                self.transcript = transcript_from_session(&self.session);
                let (total, last) = crate::actions::usage_totals(&self.session);
                self.usage_total = total;
                self.last_input_tokens = last;
                self.sessions = list_sessions(&self.host.paths.root, &self.project);
                self.status = format!(
                    "Opened {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
            }
            Err(e) => self.status = format!("Open session failed: {e}"),
        }
        cx.notify();
    }

    /// Switch all project-scoped state to `project` (created if missing)
    /// and open its newest (or a fresh) session under it.
    pub(crate) fn load_project(&mut self, project: PathBuf, cx: &mut Context<Self>) -> bool {
        let project = match ensure_project(&project) {
            Ok(p) => p,
            Err(e) => {
                self.status = format!("Open project failed: {e}");
                cx.notify();
                return false;
            }
        };
        self.project_input = project.to_string_lossy().into_owned();
        self.project_cursor = self.project_input.len();
        self.project = project.clone();
        self.host.ctx.cwd = project.clone();
        self.host.ctx.workspace = project.clone();
        self.host.rescan_inventory();
        self.host.skills = rambo_host::skills::load_skills(
            &self.host.paths.root,
            &project,
            self.host.trust.is_trusted(&project),
        );
        let root = self.host.paths.root.clone();
        self.session = open_or_create_session(&project, &root);
        self.sessions = list_sessions(&root, &project);
        self.transcript = transcript_from_session(&self.session);
        let (total, last) = crate::actions::usage_totals(&self.session);
        self.usage_total = total;
        self.last_input_tokens = last;
        self.chat_input.clear();
        self.chat_cursor = 0;
        self.current_prompt = None;
        self.files = list_project_files(&project);
        self.snapshots = SnapshotStore::new(&root, &project);
        self.snapshot_count = self.snapshots.list().len();
        if let Ok(t) = spawn_shell(&project) {
            self.terminal_output = t.output.clone();
            self.terminal = Some(t);
            self.terminal_text.clear();
        }
        self.editor_content.clear();
        self.editor_cursor = 0;
        self.editor_path = None;
        self.editor_dirty = false;
        self.expanded_tools.clear();
        self.status = format!("Opened project {}", project.display());
        cx.notify();
        true
    }

    pub(crate) fn open_project(&mut self, cx: &mut Context<Self>) {
        let raw = self.project_input.trim().to_string();
        if raw.is_empty() {
            return;
        }
        self.load_project(PathBuf::from(raw), cx);
    }
}
