//! Per-file edit marks: one Rambo instance edits a given file at a time.
//!
//! Before any tool (or the GUI editor) writes a file it takes a mark:
//! an in-process registry entry plus an exclusively-created lock file
//! under `<rambo_home>/locks/` naming pid/token/target. The mark is
//! held for at least [`MIN_HOLD`] (5 seconds) and only then released —
//! on drop, a detached thread sleeps out the remainder and removes the
//! lock, so tool results are not delayed but the next editor (in this
//! or another Rambo process) still waits/contends correctly.
//! `mark_file` (async, for agent tools) polls up to 30 s for the lock;
//! `try_mark_file` (sync, for GUI save / snapshot restore) fails fast.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MIN_HOLD: Duration = Duration::from_secs(5);
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(30);
const STALE_AGE: Duration = Duration::from_secs(120);

#[derive(Clone)]
struct HeldMark {
    token: String,
    lock_file: Option<PathBuf>,
}

static HELD: OnceLock<Mutex<HashMap<PathBuf, HeldMark>>> = OnceLock::new();
static COUNTER: AtomicU64 = AtomicU64::new(1);

fn registry() -> &'static Mutex<HashMap<PathBuf, HeldMark>> {
    HELD.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remove_registry_if_token(target: &Path, token: &str) {
    if let Ok(mut held) = registry().lock() {
        if held.get(target).map(|h| h.token == token).unwrap_or(false) {
            held.remove(target);
        }
    }
}

/// Drop any mark owned by this process for `target` immediately. Deferred
/// release threads will not clobber a newer mark thanks to token checks.
fn force_release_own_mark(target: &Path) -> bool {
    let entry = registry().lock().ok().and_then(|mut held| held.remove(target));
    if let Some(h) = entry {
        if let Some(lock_file) = h.lock_file {
            remove_lock_file(&lock_file, &h.token);
        }
        true
    } else {
        false
    }
}

fn epoch_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn make_token() -> String {
    format!(
        "{}-{}-{}",
        std::process::id(),
        epoch_millis(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Canonical identity of the mark target (parent canonicalised so
/// relative/`..`/symlinked spellings of one file share one lock).
pub fn canonical_target(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        let base = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        return base.join(name);
    }
    path.to_path_buf()
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

/// Lock file for a candidate slot (0 = primary) for `target` under `home`.
pub fn lock_path_for(home: &Path, target: &Path, slot: u32) -> PathBuf {
    let h = fnv1a64(target.to_string_lossy().as_bytes());
    let name = if slot == 0 {
        format!("{h:016x}.lock")
    } else {
        format!("{h:016x}-{slot}.lock")
    };
    home.join("locks").join(name)
}

struct LockInfo {
    pid: u32,
    token: String,
    created_millis: u128,
}

fn parse_lock(content: &str) -> Option<LockInfo> {
    let mut lines = content.lines();
    let pid: u32 = lines.next()?.trim().parse().ok()?;
    let token = lines.next()?.trim().to_string();
    let _path = lines.next()?;
    let created_millis: u128 = lines.next().and_then(|l| l.trim().parse().ok()).unwrap_or(0);
    Some(LockInfo { pid, token, created_millis })
}

fn is_stale(info: &LockInfo) -> bool {
    // Dead holder: steal immediately. Live holder: steal only after a
    // generous age (a crashed-but-reused pid, or a wedged process).
    if info.pid > 0 && !Path::new(&format!("/proc/{}", info.pid)).exists() {
        return true;
    }
    let age_millis = epoch_millis().saturating_sub(info.created_millis);
    Duration::from_millis(age_millis as u64) > STALE_AGE
}

fn remove_lock_file(lock_file: &Path, token: &str) {
    // Only ever remove a lock that still carries our token (a stale
    // steal by another instance must not be clobbered by our release).
    if let Ok(content) = fs::read_to_string(lock_file) {
        if let Some(info) = parse_lock(&content) {
            if info.token == token {
                let _ = fs::remove_file(lock_file);
            }
        }
    }
}

/// Handle to a held file mark. Dropping it releases the mark once the
/// 5-second minimum hold has elapsed (deferred via a detached thread
/// when dropped early).
pub struct FileMark {
    target: PathBuf,
    lock_file: PathBuf,
    token: String,
    started: Instant,
    released: bool,
}

impl FileMark {
    fn remove_files(&self) {
        remove_lock_file(&self.lock_file, &self.token);
        remove_registry_if_token(&self.target, &self.token);
    }

    /// Release immediately without waiting for the minimum hold. Used by
    /// synchronous snapshot restores so repeated undo/redo steps can touch
    /// the same file right away.
    pub fn release_now(mut self) {
        if !self.released {
            self.remove_files();
            self.released = true;
        }
    }
}

impl Drop for FileMark {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        let elapsed = self.started.elapsed();
        if elapsed >= MIN_HOLD {
            self.remove_files();
        } else {
            let lock_file = self.lock_file.clone();
            let token = self.token.clone();
            let target = self.target.clone();
            let remaining = MIN_HOLD - elapsed;
            std::thread::spawn(move || {
                std::thread::sleep(remaining);
                remove_lock_file(&lock_file, &token);
                remove_registry_if_token(&target, &token);
            });
        }
    }
}

enum AcquireError {
    Contended(String),
    Fatal(String),
}

fn fail_acquire(target: &Path, token: &str, e: AcquireError) -> AcquireError {
    remove_registry_if_token(target, token);
    e
}

fn try_acquire(home: &Path, target: &Path) -> Result<FileMark, AcquireError> {
    let token = make_token();
    {
        let mut held = registry().lock().unwrap();
        if held.contains_key(target) {
            return Err(AcquireError::Contended(format!(
                "{} is already being edited by this Rambo instance",
                target.display()
            )));
        }
        held.insert(
            target.to_path_buf(),
            HeldMark {
                token: token.clone(),
                lock_file: None,
            },
        );
    }
    let locks_dir = home.join("locks");
    if let Err(e) = fs::create_dir_all(&locks_dir) {
        return Err(fail_acquire(
            target,
            &token,
            AcquireError::Fatal(format!("create lock dir: {e}")),
        ));
    }
    for slot in 0..100u32 {
        let lock_file = lock_path_for(home, target, slot);
        match OpenOptions::new().write(true).create_new(true).open(&lock_file) {
            Ok(mut f) => {
                let body = format!(
                    "{}\n{}\n{}\n{}\n",
                    std::process::id(),
                    token,
                    target.display(),
                    epoch_millis()
                );
                if let Err(e) = f.write_all(body.as_bytes()) {
                    return Err(fail_acquire(
                        target,
                        &token,
                        AcquireError::Fatal(format!("write lock file: {e}")),
                    ));
                }
                if let Ok(mut held) = registry().lock() {
                    if let Some(entry) = held.get_mut(target) {
                        entry.lock_file = Some(lock_file.clone());
                    }
                }
                return Ok(FileMark {
                    target: target.to_path_buf(),
                    lock_file,
                    token,
                    started: Instant::now(),
                    released: false,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let Ok(content) = fs::read_to_string(&lock_file) else {
                    // Vanished between create attempt and read: retry slot.
                    continue;
                };
                let Some(info) = parse_lock(&content) else {
                    return Err(fail_acquire(
                        target,
                        &token,
                        AcquireError::Contended(format!(
                            "{} is marked (lock unreadable)",
                            target.display()
                        )),
                    ));
                };
                let existing_path = content.lines().nth(2).unwrap_or("").trim().to_string();
                if existing_path != target.display().to_string() {
                    // Hash collision with a different file: next slot.
                    continue;
                }
                if is_stale(&info) {
                    let _ = fs::remove_file(&lock_file);
                    continue; // retry same slot now that it is gone
                }
                return Err(fail_acquire(
                    target,
                    &token,
                    AcquireError::Contended(format!(
                        "{} is marked by Rambo instance pid {} — try again in a few seconds",
                        target.display(),
                        info.pid
                    )),
                ));
            }
            Err(e) => {
                return Err(fail_acquire(
                    target,
                    &token,
                    AcquireError::Fatal(format!("lock file: {e}")),
                ));
            }
        }
    }
    Err(fail_acquire(
        target,
        &token,
        AcquireError::Contended(format!(
            "{} is marked by another Rambo instance",
            target.display()
        )),
    ))
}

/// Wait (up to 30 s) for the mark on `file`, then hold it ≥5 s from now.
/// Used by agent edit tools before they touch the file.
pub async fn mark_file(home: &Path, file: &Path) -> Result<FileMark, String> {
    let target = canonical_target(file);
    let deadline = Instant::now() + ACQUIRE_TIMEOUT;
    loop {
        match try_acquire(home, &target) {
            Ok(mark) => return Ok(mark),
            Err(AcquireError::Fatal(e)) => return Err(e),
            Err(AcquireError::Contended(msg)) => {
                if Instant::now() >= deadline {
                    return Err(msg);
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

/// Single-attempt mark for synchronous callers (GUI save, snapshot
/// restore): Err(contended message) when another instance holds it.
pub fn try_mark_file(home: &Path, file: &Path) -> Result<FileMark, String> {
    let target = canonical_target(file);
    match try_acquire(home, &target) {
        Ok(mark) => Ok(mark),
        Err(AcquireError::Contended(m)) | Err(AcquireError::Fatal(m)) => Err(m),
    }
}

/// Mark a file for synchronous snapshot restore. Any deferred own-process
/// mark is released first so `/undo` right after an agent edit works; a
/// live mark from another Rambo instance is still respected.
pub fn try_mark_file_for_restore(home: &Path, file: &Path) -> Option<FileMark> {
    let target = canonical_target(file);
    force_release_own_mark(&target);
    try_mark_file(home, file).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn tmp_home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rambo-filelock-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("proj")).unwrap();
        d
    }

    #[tokio::test]
    async fn mark_releases_only_after_min_hold() {
        let home = tmp_home("hold");
        let file = home.join("proj/a.txt");
        fs::write(&file, "x").unwrap();
        let started = Instant::now();
        {
            let _mark = mark_file(&home, &file).await.unwrap();
        } // drop defers removal to a thread after MIN_HOLD
        // Immediately re-marking must contend (deferred release pending).
        assert!(try_mark_file(&home, &file).is_err());
        std::thread::sleep(MIN_HOLD);
        assert!(started.elapsed() >= MIN_HOLD);
        // Deferred-release thread wakes at ~MIN_HOLD after drop; poll
        // briefly instead of racing its exact wakeup boundary.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match try_mark_file(&home, &file) {
                Ok(_m) => break,
                Err(e) => {
                    assert!(Instant::now() < deadline, "mark never released: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn try_mark_fails_while_live_holder_exists() {
        let home = tmp_home("live");
        let file = home.join("proj/b.txt");
        fs::write(&file, "x").unwrap();
        let target = canonical_target(&file);
        let lf = lock_path_for(&home, &target, 0);
        fs::create_dir_all(lf.parent().unwrap()).unwrap();
        // Fresh lock owned by a live pid (ours) carrying a foreign token.
        fs::write(&lf, format!("{}\nforeign-token\n{}\n{}\n", std::process::id(), target.display(), epoch_millis())).unwrap();
        let err = match try_mark_file(&home, &file) {
            Ok(_) => panic!("expected contention error"),
            Err(e) => e,
        };
        assert!(err.contains("marked by"), "unexpected error: {err}");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn dead_holder_lock_is_stolen() {
        let home = tmp_home("dead");
        let file = home.join("proj/c.txt");
        fs::write(&file, "x").unwrap();
        let target = canonical_target(&file);
        let lf = lock_path_for(&home, &target, 0);
        fs::create_dir_all(lf.parent().unwrap()).unwrap();
        fs::write(&lf, format!("999999999\ndead-token\n{}\n1\n", target.display())).unwrap();
        let _mark = try_mark_file(&home, &file).unwrap();
        let _ = fs::remove_dir_all(&home);
    }
}
