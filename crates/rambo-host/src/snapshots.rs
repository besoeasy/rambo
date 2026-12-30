//! Lightweight per-turn filesystem snapshots (shadow copies under
//! ~/.rambo/snapshots/<project-key>/<timestamp>/). Used for "Undo turn".

use rambo_tools::filelock::try_mark_file_for_restore;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const SKIP: &[&str] = &[".git", "target", "node_modules", "dist", ".venv", "__pycache__"];
const MAX_BYTES: u64 = 64 * 1024 * 1024;

pub struct SnapshotStore {
    root: PathBuf,
    project: PathBuf,
    key: String,
}

impl SnapshotStore {
    pub fn new(rambo_home: &Path, project: &Path) -> Self {
        let key = project
            .to_string_lossy()
            .trim_start_matches('/')
            .chars()
            .map(|c| if c == '/' || c == ':' { '-' } else { c })
            .collect();
        Self {
            root: rambo_home.join("snapshots"),
            project: project.to_path_buf(),
            key,
        }
    }

    fn project_root(&self) -> PathBuf {
        self.root.join(&self.key)
    }

    fn redo_root(&self) -> PathBuf {
        self.project_root().join(".redo")
    }

    /// Rambo home (parent of snapshots/): file marks live under it.
    fn rambo_home(&self) -> PathBuf {
        self.root.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| self.root.clone())
    }

    fn unique_id(&self, dir: &Path, tag: &str) -> String {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = format!("{stamp}-{tag}");
        if !dir.join(&base).exists() {
            return base;
        }
        let mut n = 2usize;
        loop {
            let id = format!("{base}-{n}");
            if !dir.join(&id).exists() {
                return id;
            }
            n += 1;
        }
    }

    fn capture_into(&self, dir: &Path, tag: &str) -> io::Result<String> {
        fs::create_dir_all(dir)?;
        let id = self.unique_id(dir, tag);
        let dest = dir.join(&id);
        fs::create_dir_all(&dest)?;
        let mut copied: u64 = 0;
        if let Err(e) = copy_tree(&self.project, &dest, &self.project, &mut copied) {
            let _ = fs::remove_dir_all(&dest);
            return Err(e);
        }
        Ok(id)
    }

    fn restore_from(&self, snap: &Path) -> io::Result<()> {
        let home = self.rambo_home();
        // Remove files in project that don't exist in snapshot.
        remove_extra(&self.project, snap, &self.project, &home)?;
        // Copy snapshot files back preserving content.
        copy_back(snap, &self.project, &home);
        Ok(())
    }

    fn list_ids(dir: &Path) -> Vec<String> {
        let Ok(rd) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut ids: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| !name.starts_with('.'))
            .collect();
        ids.sort();
        ids.reverse();
        ids
    }

    /// Snapshot the project before a turn. Returns the snapshot id (timestamp).
    /// Starting new work invalidates the redo stack.
    pub fn snapshot(&self, tag: &str) -> io::Result<String> {
        let id = self.capture_into(&self.project_root(), tag)?;
        let _ = fs::remove_dir_all(self.redo_root());
        Ok(id)
    }

    pub fn list(&self) -> Vec<String> {
        Self::list_ids(&self.project_root())
    }

    pub fn redo_available(&self) -> bool {
        !Self::list_ids(&self.redo_root()).is_empty()
    }

    fn capture_redo(&self, tag: &str) -> io::Result<String> {
        self.capture_into(&self.redo_root(), tag)
    }

    /// Restore the newest snapshot and save the current workspace on the
    /// redo stack. The restored snapshot is popped so repeated undo walks
    /// backwards through turns.
    pub fn undo_last(&self) -> io::Result<String> {
        let ids = self.list();
        let Some(id) = ids.first().cloned() else {
            return Err(io::Error::other("no snapshots to restore"));
        };
        let snap = self.project_root().join(&id);
        let redo_id = self.capture_redo("undo")?;
        if let Err(e) = self.restore_from(&snap) {
            let _ = fs::remove_dir_all(self.redo_root().join(redo_id));
            return Err(e);
        }
        let _ = fs::remove_dir_all(&snap);
        Ok(id)
    }

    /// Reapply the most recently undone workspace state. The current
    /// workspace is saved back into the undo history first.
    pub fn redo_last(&self) -> io::Result<String> {
        let ids = Self::list_ids(&self.redo_root());
        let Some(id) = ids.first().cloned() else {
            return Err(io::Error::other("no redo states"));
        };
        let snap = self.redo_root().join(&id);
        let active_id = self.capture_into(&self.project_root(), "pre-redo")?;
        if let Err(e) = self.restore_from(&snap) {
            let _ = fs::remove_dir_all(self.project_root().join(active_id));
            return Err(e);
        }
        let _ = fs::remove_dir_all(&snap);
        Ok(id)
    }

    /// Restore one project-relative file from the newest snapshot.
    /// A file created since the snapshot is removed (per-file revert).
    pub fn restore_file(&self, rel: &Path) -> io::Result<String> {
        let ids = self.list();
        let Some(id) = ids.first() else {
            return Err(io::Error::other("no snapshots to restore from"));
        };
        let src = self.project_root().join(id).join(rel);
        let dst = self.project.join(rel);
        // Mark before touching the file (held >=5s after this returns).
        let _mark = try_mark_file_for_restore(&self.rambo_home(), &dst)
            .ok_or_else(|| io::Error::other("file is marked by another Rambo instance"))?;
        if src.is_file() {
            if let Some(p) = dst.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(&src, &dst)?;
        } else if dst.is_file() {
            fs::remove_file(&dst)?;
        } else {
            return Err(io::Error::other("file not in project or snapshot"));
        }
        Ok(id.clone())
    }
}

fn copy_tree(src: &Path, dest: &Path, root: &Path, bytes: &mut u64) -> io::Result<()> {
    for e in fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let from = e.path();
        let rel = from.strip_prefix(root).unwrap_or(&from);
        let to = dest.join(rel);
        let ft = e.file_type()?;
        if ft.is_dir() {
            fs::create_dir_all(&to)?;
            copy_tree(&from, dest, root, bytes)?;
        } else if ft.is_file() {
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            if *bytes + len > MAX_BYTES {
                continue;
            }
            *bytes += len;
            if let Some(p) = to.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn remove_extra(project: &Path, snap: &Path, root: &Path, home: &Path) -> io::Result<()> {
    for e in fs::read_dir(project)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap_or(&p);
        let target = snap.join(rel);
        if e.file_type()?.is_dir() {
            if target.is_dir() {
                remove_extra(&p, snap, root, home)?;
            } else if let Some(mark) = try_mark_file_for_restore(home, &p) {
                let res = fs::remove_dir_all(&p);
                mark.release_now();
                res?;
            }
        } else if !target.exists() {
            if let Some(mark) = try_mark_file_for_restore(home, &p) {
                let res = fs::remove_file(&p);
                mark.release_now();
                res?;
            }
        }
    }
    Ok(())
}

fn copy_back(snap: &Path, project: &Path, home: &Path) {
    let Ok(rd) = fs::read_dir(snap) else { return };
    for e in rd.flatten() {
        let from = e.path();
        let rel = from.strip_prefix(snap).unwrap_or(&from);
        let to = project.join(rel);
        if from.is_dir() {
            let _ = fs::create_dir_all(&to);
            copy_back(&from, &to, home);
        } else if from.is_file() {
            // Skip files another Rambo instance currently holds marked.
            let Some(mark) = try_mark_file_for_restore(home, &to) else { continue };
            if let Some(p) = to.parent() {
                let _ = fs::create_dir_all(p);
            }
            let _ = fs::copy(&from, &to);
            mark.release_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_and_undo() {
        let base = std::env::temp_dir().join(format!("rambo-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj = base.join("proj");
        let home = base.join("home");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("a.txt"), "v1").unwrap();
        let store = SnapshotStore::new(&home, &proj);
        store.snapshot("run1").unwrap();
        fs::write(proj.join("a.txt"), "v2").unwrap();
        fs::write(proj.join("new.txt"), "new").unwrap();
        let id = store.undo_last().unwrap();
        assert!(id.ends_with("-run1"));
        assert_eq!(fs::read_to_string(proj.join("a.txt")).unwrap(), "v1");
        assert!(!proj.join("new.txt").exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn undo_and_redo_walk_turns() {
        let base = std::env::temp_dir().join(format!("rambo-snap-redo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj = base.join("proj");
        let home = base.join("home");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("a.txt"), "v0").unwrap();
        let store = SnapshotStore::new(&home, &proj);
        store.snapshot("turn1").unwrap();
        fs::write(proj.join("a.txt"), "v1").unwrap();
        store.snapshot("turn2").unwrap();
        fs::write(proj.join("a.txt"), "v2").unwrap();
        fs::write(proj.join("new.txt"), "new").unwrap();

        store.undo_last().unwrap();
        assert_eq!(fs::read_to_string(proj.join("a.txt")).unwrap(), "v1");
        assert!(!proj.join("new.txt").exists());
        store.undo_last().unwrap();
        assert_eq!(fs::read_to_string(proj.join("a.txt")).unwrap(), "v0");

        store.redo_last().unwrap();
        assert_eq!(fs::read_to_string(proj.join("a.txt")).unwrap(), "v1");
        store.redo_last().unwrap();
        assert_eq!(fs::read_to_string(proj.join("a.txt")).unwrap(), "v2");
        assert!(proj.join("new.txt").exists());
        assert!(store.redo_last().is_err());

        // New work discards the redo stack.
        store.undo_last().unwrap();
        assert!(store.redo_available());
        store.snapshot("new-turn").unwrap();
        assert!(!store.redo_available());
        assert!(store.redo_last().is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn undo_releases_own_deferred_marks() {
        let base = std::env::temp_dir().join(format!("rambo-snap-mark-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj = base.join("proj");
        let home = base.join("home");
        fs::create_dir_all(&proj).unwrap();
        let file = proj.join("a.txt");
        fs::write(&file, "v1").unwrap();
        let store = SnapshotStore::new(&home, &proj);
        store.snapshot("run1").unwrap();
        {
            let _mark = rambo_tools::filelock::try_mark_file(&home, &file).unwrap();
            fs::write(&file, "v2").unwrap();
        } // deferred own-process mark still active for ~5s
        store.undo_last().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "v1");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn restore_single_file() {
        let base = std::env::temp_dir().join(format!("rambo-snap-one-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj = base.join("proj");
        let home = base.join("home");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("a.txt"), "v1").unwrap();
        fs::write(proj.join("b.txt"), "v1").unwrap();
        let store = SnapshotStore::new(&home, &proj);
        store.snapshot("run1").unwrap();
        fs::write(proj.join("a.txt"), "v2").unwrap();
        fs::write(proj.join("b.txt"), "v2").unwrap();
        fs::write(proj.join("c.txt"), "new").unwrap();
        store.restore_file(Path::new("a.txt")).unwrap();
        assert_eq!(fs::read_to_string(proj.join("a.txt")).unwrap(), "v1");
        assert_eq!(fs::read_to_string(proj.join("b.txt")).unwrap(), "v2");
        store.restore_file(Path::new("c.txt")).unwrap();
        assert!(!proj.join("c.txt").exists());
        fs::remove_dir_all(base).unwrap();
    }
}
