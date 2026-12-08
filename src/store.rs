//! `<git-dir>/discuss/` storage: an append-only `events.jsonl`, blob-named text
//! snapshots and the refreshed SARIF preview. An exclusive `flock` on `.lock` serialises writers
//! (std's `File::lock`/`unlock`, Rust ≥ 1.89).

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::git::Repo;
use crate::model::Event;

pub const DIR_NAME: &str = "discuss";
const EVENTS_FILE: &str = "events.jsonl";
const SNAPSHOTS_DIR: &str = "snapshots";
const SARIF_FILE: &str = "preview.sarif";
const LOCK_FILE: &str = ".lock";

pub struct Store {
    pub dir: PathBuf,
    /// Held exclusively for the lifetime of the store; None when nothing exists yet (read-only mode).
    lock: Option<File>,
}

impl Store {
    /// Open the store of `repo`. With `create` the directories are made and the lock is always taken.
    pub fn open(repo: &Repo, create: bool) -> Result<Store> {
        let dir = repo.discuss_dir();
        if create {
            fs::create_dir_all(dir.join(SNAPSHOTS_DIR))?;
        }
        let lock = if dir.is_dir() {
            let f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(dir.join(LOCK_FILE))?;
            lock_with_timeout(&f, lock_timeout())?;
            Some(f)
        } else {
            None
        };
        Ok(Store { dir, lock })
    }

    pub fn exists(&self) -> bool {
        self.lock.is_some()
    }

    pub fn events_path(&self) -> PathBuf {
        self.dir.join(EVENTS_FILE)
    }

    pub fn sarif_path(&self) -> PathBuf {
        self.dir.join(SARIF_FILE)
    }

    pub fn snapshot_path(&self, blob: &str) -> PathBuf {
        self.dir.join(SNAPSHOTS_DIR).join(blob)
    }

    fn writable(&self) -> Result<()> {
        if self.lock.is_some() {
            Ok(())
        } else {
            Err(Error::new(
                "discuss store does not exist (run `git discuss init` or add a thread)",
            ))
        }
    }

    /// Parse the whole event log. Blank lines are skipped; corrupt lines abort with their number.
    pub fn read_events(&self) -> Result<Vec<Event>> {
        let path = self.events_path();
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut events = Vec::new();
        for (idx, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let ev: Event = serde_json::from_str(line).map_err(|e| {
                Error::new(format!(
                    "{}:{}: corrupt event: {e}",
                    path.display(),
                    idx + 1
                ))
            })?;
            events.push(ev);
        }
        Ok(events)
    }

    /// Append events as JSON lines in a single write (O_APPEND keeps concurrent writers from interleaving).
    pub fn append(&self, events: &[Event]) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        self.writable()?;
        let mut buf = String::new();
        for ev in events {
            buf.push_str(&serde_json::to_string(ev)?);
            buf.push('\n');
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.events_path())?;
        f.write_all(buf.as_bytes())?;
        f.flush()?;
        Ok(())
    }

    /// Store the text of a blob (idempotent, atomic).
    pub fn put_snapshot(&self, blob: &str, content: &[u8]) -> Result<()> {
        self.writable()?;
        let path = self.snapshot_path(blob);
        if path.exists() {
            return Ok(());
        }
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        fs::write(&tmp, content)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn get_snapshot(&self, blob: &str) -> Option<Vec<u8>> {
        fs::read(self.snapshot_path(blob)).ok()
    }

    /// Write the SARIF preview if its content changed; returns whether it was rewritten.
    pub fn write_sarif(&self, content: &str) -> Result<bool> {
        if !self.exists() {
            return Ok(false);
        }
        if fs::read_to_string(self.sarif_path()).ok().as_deref() == Some(content) {
            return Ok(false);
        }
        let tmp = self
            .dir
            .join(format!("{SARIF_FILE}.tmp-{}", std::process::id()));
        fs::write(&tmp, content)?;
        fs::rename(&tmp, self.sarif_path())?;
        Ok(true)
    }
}

/// How long to wait for the store lock: `GIT_DISCUSS_LOCK_TIMEOUT_MS` (default 10 s). Hooks
/// should fail open rather than stall a commit, so tests and hooks can lower this.
fn lock_timeout() -> Duration {
    const DEFAULT_MS: u64 = 10_000;
    let ms = std::env::var("GIT_DISCUSS_LOCK_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_MS);
    Duration::from_millis(ms)
}

/// `flock` with a deadline: contention (another writer, or — defensively — a second store for the
/// same git dir inside one process) must surface as an error instead of hanging a git hook.
fn lock_with_timeout(f: &File, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) => {
                if start.elapsed() >= timeout {
                    return Err(Error::new(format!(
                        "discuss store is locked by another git-discuss process (waited {} ms)",
                        timeout.as_millis()
                    )));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Some(f) = &self.lock {
            let _ = f.unlock();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_is_empty_without_directory() {
        let tmp = std::env::temp_dir().join(format!("git-discuss-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let repo = Repo {
            git_dir: tmp.clone(),
            common_dir: tmp.clone(),
            work_tree: None,
            standalone: false,
        };
        let s = Store::open(&repo, false).unwrap();
        assert!(!s.exists());
        assert!(s.read_events().unwrap().is_empty());
        assert!(!s.write_sarif("{}").unwrap());
        let s = Store::open(&repo, true).unwrap();
        assert!(s.exists());
        assert!(s.dir.join(SNAPSHOTS_DIR).is_dir());
        let _ = fs::remove_dir_all(&tmp);
    }
}
