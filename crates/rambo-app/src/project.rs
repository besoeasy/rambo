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
use rambo_session::{Session, list_projects, list_sessions, session_dir};
use std::path::{Component, Path, PathBuf};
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

/// Validate a user-typed new-file path: non-empty, relative, and
/// strictly inside the project (no `..`/root components).
fn validate_new_rel(raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("enter a file path".into());
    }
    let rel = Path::new(raw);
    if rel.is_absolute() {
        return Err("use a relative path inside the project".into());
    }
    for c in rel.components() {
        if matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            return Err("use a relative path inside the project".into());
        }
    }
    if rel.file_name().is_none() {
        return Err("path needs a file name".into());
    }
    Ok(rel.to_path_buf())
}

/// Create a new empty file under `project` (parents created) after
/// taking its edit mark. Errors with `exists:<rel>` when the file is
/// already there — never truncates an existing file.
pub(crate) fn create_new_file(home: &Path, project: &Path, rel_raw: &str) -> Result<PathBuf, String> {
    let rel = validate_new_rel(rel_raw)?;
    let full = project.join(&rel);
    if full.exists() {
        return Err(format!("exists:{}", rel.display()));
    }
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let _mark = rambo_tools::filelock::try_mark_file(home, &full)?;
    std::fs::write(&full, "").map_err(|e| format!("create {}: {e}", full.display()))?;
    Ok(full)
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

    /// Cache displayable titles for all known session files (lazy scan).
    pub(crate) fn refresh_session_titles(&mut self) {
        let root = self.host.paths.root.clone();
        for (_, sessions) in list_projects(&root) {
            for s in sessions {
                if !self.session_titles.contains_key(&s) {
                    let title = rambo_session::title_of(&s);
                    self.session_titles.insert(s.clone(), title);
                }
            }
        }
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
        self.show_new_file = false;
        self.editor_path = Some(full);
        self.editor_dirty = false;
        self.page = Page::Files;
        self.status = format!("Opened {rel}");
        cx.notify();
    }

    fn close_new_file(&mut self) {
        self.show_new_file = false;
        self.new_file_input.clear();
        self.new_file_cursor = 0;
    }

    /// Create the file named in the New-file input and open it in the
    /// editor; an existing path opens that file instead of truncating.
    pub(crate) fn create_file(&mut self, cx: &mut Context<Self>) {
        let raw = self.new_file_input.trim().to_string();
        if raw.is_empty() {
            return;
        }
        let result = create_new_file(&self.host.paths.root, &self.project, &raw);
        let exists = matches!(&result, Err(e) if e.starts_with("exists:"));
        match result {
            Ok(full) => {
                self.close_new_file();
                self.editor_path = Some(full);
                self.editor_content = String::new();
                self.editor_cursor = 0;
                self.editor_dirty = false;
                self.status = format!("Created {raw}");
                self.refresh_files();
                self.refresh_changes();
            }
            Err(_) if exists => {
                self.close_new_file();
                self.open_file(&raw, cx);
                return;
            }
            Err(e) => self.status = format!("Create failed: {e}"),
        }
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
                self.refresh_session_titles();
            }
            Err(e) => self.status = format!("New session failed: {e}"),
        }
        cx.notify();
    }

    /// Delete a session file. If it was the open session, fall back to the
    /// newest remaining session of the project (creating one if empty).
    pub(crate) fn delete_session(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let was_current = self.session.path.as_ref() == Some(&path);
        self.session_titles.remove(&path);
        if let Err(e) = std::fs::remove_file(&path) {
            self.status = format!("Delete failed: {e}");
            cx.notify();
            return;
        }
        self.sessions = list_sessions(&self.host.paths.root, &self.project);
        if was_current {
            let root = self.host.paths.root.clone();
            self.session = open_or_create_session(&self.project, &root);
            self.sessions = list_sessions(&root, &self.project);
            self.transcript = transcript_from_session(&self.session);
            let (total, last) = crate::actions::usage_totals(&self.session);
            self.usage_total = total;
            self.last_input_tokens = last;
            self.chat_scroll.scroll_to_bottom();
        }
        self.status = format!(
            "Deleted session {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        self.refresh_session_titles();
        cx.notify();
    }

    pub(crate) fn delete_current_session(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.session.path.clone() {
            self.delete_session(p, cx);
        }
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

    /// Rebuild permission/install/question wrappers after host.tools change.
    pub(crate) fn rebuild_tools(&mut self) {
        let rules = std::sync::Arc::new(std::sync::Mutex::new(self.host.settings.permissions.clone()));
        self.rules = rules.clone();
        let perm_tx = self.perm_tx.clone();
        let inst_tx = self.inst_tx.clone();
        let question_tx = self.question_tx.clone();
        self.tools = crate::build_tools(
            &self.host,
            rules,
            self.auto_approve.clone(),
            perm_tx,
            inst_tx,
            question_tx,
        );
    }

    /// Mark the project trusted, persist it, and load project resources
    /// (.rambo/plugins, .rambo/mcp.json, project skills) by reloading Host.
    pub(crate) fn trust_project(&mut self, cx: &mut Context<Self>) {
        let project = self.project.clone();
        let paths = self.host.paths.clone();
        if let Err(e) = self.host.trust.set(&project, true, &paths) {
            self.status = format!("Trust save failed: {e}");
            cx.notify();
            return;
        }
        let loaded = crate::rt().block_on(rambo_host::Host::load(paths, &project, true));
        self.host = loaded;
        self.trust_banner_dismissed = true;
        self.rebuild_tools();
        self.host.invalidate_system_prompt();
        self.status = format!("Project trusted — loaded project skills/plugins/MCP for {}", project.display());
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
        // Reload the whole host for the new project: cwd, inventory,
        // skills, and (when trusted) project plugins + MCP servers.
        let trusted = self.host.trust.is_trusted(&project);
        let loaded = crate::rt().block_on(rambo_host::Host::load(
            self.host.paths.clone(),
            &project,
            trusted,
        ));
        self.host = loaded;
        self.trust_banner_dismissed = false;
        self.rebuild_tools();
        self.host.invalidate_system_prompt();
        let root = self.host.paths.root.clone();
        self.session = open_or_create_session(&project, &root);
        let bucket = session_dir(&root, &project);
        let _ = rambo_session::prune_sessions_in_dir(
            &bucket,
            rambo_session::SESSION_KEEP,
            self.session.path.as_deref(),
        );
        self.sessions = list_sessions(&root, &project);
        self.transcript = transcript_from_session(&self.session);
        self.chat_scroll.scroll_to_bottom();
        let (total, last) = crate::actions::usage_totals(&self.session);
        self.usage_total = total;
        self.last_input_tokens = last;
        self.clear_chat(cx);
        self.current_prompt = None;
        self.files = list_project_files(&project);
        self.snapshots = SnapshotStore::new(&root, &project);
        self.snapshot_count = self.snapshots.list().len();
        if let Ok(t) = spawn_shell(&project) {
            self.terminal = Some(t);
            self.vt_rows.clear();
            self.term_size = None;
            self.term_sel = None;
            self.terminal_text.clear();
        }
        self.editor_content.clear();
        self.editor_cursor = 0;
        self.editor_path = None;
        self.editor_dirty = false;
        self.expanded_tools.clear();
        self.collapsed_dirs.clear();
        self.refresh_session_titles();
        self.status = format!("Opened project {}", project.display());
        cx.notify();
        true
    }

    /// Open the system folder picker (XDG portal via GPUI) so any
    /// folder on the machine can be chosen as the project.
    pub(crate) fn browse_project(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match rx.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => None, // cancelled
                Ok(Err(e)) => {
                    let _ = this.update(cx, |app, cx| {
                        app.status = format!("Folder picker unavailable: {e}");
                        cx.notify();
                    });
                    None
                }
                Err(_) => None,
            };
            if let Some(p) = picked {
                let _ = this.update(cx, |app, cx| {
                    app.project_input = p.to_string_lossy().into_owned();
                    app.project_cursor = app.project_input.len();
                    app.load_project(p, cx);
                });
            }
        })
        .detach();
    }

    pub(crate) fn open_project(&mut self, cx: &mut Context<Self>) {
        let raw = self.project_input.trim().to_string();
        if raw.is_empty() {
            return;
        }
        self.load_project(PathBuf::from(raw), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{create_new_file, validate_new_rel};
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn validate_rejects_escapes() {
        assert!(validate_new_rel("").is_err());
        assert!(validate_new_rel("/etc/passwd").is_err());
        assert!(validate_new_rel("../x.txt").is_err());
        assert!(validate_new_rel("a/../../x.txt").is_err());
        assert_eq!(validate_new_rel("a/b.txt").unwrap(), PathBuf::from("a/b.txt"));
    }

    #[test]
    fn create_new_file_makes_nested_and_never_truncates() {
        let base = std::env::temp_dir().join(format!("rambo-newfile-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let home = base.join("home");
        let proj = base.join("proj");
        fs::create_dir_all(&proj).unwrap();
        let full = create_new_file(&home, &proj, "sub/new.txt").unwrap();
        assert!(full.is_file());
        assert_eq!(fs::read_to_string(&full).unwrap(), "");
        fs::write(&full, "sentinel").unwrap();
        let err = create_new_file(&home, &proj, "sub/new.txt").unwrap_err();
        assert!(err.starts_with("exists:"), "unexpected error: {err}");
        assert_eq!(fs::read_to_string(&full).unwrap(), "sentinel");
        let _ = fs::remove_dir_all(&base);
    }
}
