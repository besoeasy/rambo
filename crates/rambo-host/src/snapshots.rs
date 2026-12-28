//! Lightweight per-turn filesystem snapshots (shadow copies under
//! ~/.rambo/snapshots/<project-key>/<timestamp>/). Used for "Undo turn".

use rambo_tools::filelock::try_mark_file;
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

    /// Rambo home (parent of snapshots/): file marks live under it.
    fn rambo_home(&self) -> PathBuf {
        self.root.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| self.root.clone())
    }

    /// Snapshot the project before a turn. Returns the snapshot id (timestamp).
    pub fn snapshot(&self, tag: &str) -> io::Result<String> {
        let id = format!(
            "{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            tag
        );
        let dest = self.project_root().join(&id);
        fs::create_dir_all(&dest)?;
        let mut copied: u64 = 0;
        copy_tree(&self.project, &dest, &self.project, &mut copied)?;
        Ok(id)
    }

    pub fn list(&self) -> Vec<String> {
        let Ok(rd) = fs::read_dir(self.project_root()) else {
            return Vec::new();
        };
        let mut ids: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        ids.sort();
        ids.reverse();
        ids
    }

    /// Restore the newest snapshot (removes files created since, restores modified/deleted).
    pub fn undo_last(&self) -> io::Result<String> {
        let ids = self.list();
        let Some(id) = ids.first() else {
            return Err(io::Error::other("no snapshots to restore"));
        };
        let snap = self.project_root().join(id);
        let home = self.rambo_home();
        // Remove files in project that don't exist in snapshot.
        remove_extra(&self.project, &snap, &self.project, &home)?;
        // Copy snapshot files back preserving content.
        copy_back(&snap, &self.project, &home);
        // Restore editor snapshots too? handled by caller refreshing.
        Ok(id.clone())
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
        let _mark = try_mark_file(&self.rambo_home(), &dst).map_err(io::Error::other)?;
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
            } else if try_mark_file(home, &p).is_ok() {
                fs::remove_dir_all(&p)?;
            }
        } else if !target.exists() && try_mark_file(home, &p).is_ok() {
            fs::remove_file(&p)?;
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
            let Ok(_mark) = try_mark_file(home, &to) else { continue };
            if let Some(p) = to.parent() {
                let _ = fs::create_dir_all(p);
            }
            let _ = fs::copy(&from, &to);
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
