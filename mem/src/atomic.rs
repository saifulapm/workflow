//! Atomic file replacement: same-directory dot-temp → fsync(file) → rename →
//! fsync(dir). A reader either sees the previous file or the new one,
//! never a partial write, and the rename is durable across a crash.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use anyhow::{Context, Result, anyhow};
use ulid::Ulid;

/// Steps a write took, recorded only while a `TraceGuard` is alive. This is
/// the test seam that makes the durability sequence observable rather than
/// merely claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Temp(PathBuf),
    SyncFile,
    Rename { from: PathBuf, to: PathBuf },
    SyncDir(PathBuf),
}

struct TraceState {
    /// The thread being traced, so a write on an unrelated thread — another
    /// test in the same binary — cannot land in this trace.
    active: Option<std::thread::ThreadId>,
    steps: Vec<Step>,
}

fn trace_state() -> &'static Mutex<TraceState> {
    static STATE: OnceLock<Mutex<TraceState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(TraceState {
            active: None,
            steps: Vec::new(),
        })
    })
}

fn exclusive() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct TraceGuard {
    _exclusive: MutexGuard<'static, ()>,
}

impl TraceGuard {
    pub fn steps(&self) -> Vec<Step> {
        lock(trace_state()).steps.clone()
    }
}

impl Drop for TraceGuard {
    fn drop(&mut self) {
        let mut s = lock(trace_state());
        s.active = None;
        s.steps.clear();
    }
}

/// Starts recording write steps. Concurrent tracers serialise on one lock, so
/// a trace only ever sees its own writes.
pub fn trace() -> TraceGuard {
    let guard = lock(exclusive());
    let mut s = lock(trace_state());
    s.active = Some(std::thread::current().id());
    s.steps.clear();
    drop(s);
    TraceGuard { _exclusive: guard }
}

fn record(step: Step) {
    let mut s = lock(trace_state());
    if s.active == Some(std::thread::current().id()) {
        s.steps.push(step);
    }
}

/// A dot-prefixed temp name in the same directory: excluded from sync by the
/// unit's filters and from indexing by the strict filename check.
pub fn temp_path(dir: &Path) -> PathBuf {
    dir.join(format!(".tmp-{}-{}", std::process::id(), Ulid::generate()))
}

/// The directory of a file, held against every other process that holds it,
/// so what was read of the file is still there when the change is written.
///
/// The lock is a flock on the directory itself: a lock file would sync with
/// the store. The kernel frees it when its holder dies. A directory that
/// cannot be locked is written without, as before there was a lock.
///
/// A second `hold` of one directory in one process would wait for the first
/// for ever, so whoever has one writes through it, never through
/// `write_atomic_cas` or `remove_file`.
pub struct Held {
    lock: Option<File>,
    shared: bool,
}

/// Waits for the directory `path` is in, and holds it until the result drops.
pub fn hold(path: &Path) -> Held {
    let lock = path
        .parent()
        .and_then(|dir| File::open(dir).ok())
        .filter(|dir| dir.lock().is_ok());
    Held {
        lock,
        shared: false,
    }
}

impl Held {
    /// Replaces a file, putting the write in the sharing outbox first when
    /// its project shares.
    pub fn write(&mut self, path: &Path, bytes: &[u8]) -> Result<()> {
        let shared = crate::share::before_write(path, Some(bytes))?;
        write_replica(path, bytes)?;
        self.shared |= shared;
        Ok(())
    }

    /// Replaces a file only if it is still the one `expected` was read from.
    /// Another machine's write lands without holding the directory, so even
    /// here the compare can fail.
    pub fn swap(&mut self, path: &Path, bytes: &[u8], expected: Option<Seen>) -> Result<bool> {
        if read_mtime(path) != expected {
            return Ok(false);
        }
        self.write(path, bytes)?;
        Ok(true)
    }
}

impl Drop for Held {
    /// The hub is told last: it may take 200 ms to answer, and the next
    /// writer need not wait for that.
    fn drop(&mut self) {
        drop(self.lock.take());
        if self.shared {
            crate::share::kick();
        }
    }
}

/// Replaces a store file whatever it holds, and waits for no other writer:
/// for a file only one process writes, or one written whole each time.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut unheld = Held {
        lock: None,
        shared: false,
    };
    unheld.write(path, bytes)
}

/// Removes a store file, sharing the removal like a write. It waits for a
/// writer that has read the file, whose write would bring it back.
pub fn remove_file(path: &Path) -> Result<()> {
    let mut held = hold(path);
    if !path.exists() {
        return Ok(());
    }
    let shared = crate::share::before_write(path, None)?;
    fs::remove_file(path).with_context(|| format!("removing {}", path.display()))?;
    held.shared = shared;
    Ok(())
}

/// The atomic replace itself, with no sharing: what a write arriving from
/// another machine lands through.
pub fn write_replica(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = replace_unsynced(path, bytes)?;
    sync_dir(&dir)
}

/// `write_replica` but for its last step: the file is whole on disk and in
/// place, and the rename is durable once `sync_dir` has run on the returned
/// directory. A batch that lands many files in one directory syncs it once.
pub fn replace_unsynced(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let dir = path
        .parent()
        .ok_or_else(|| anyhow!("{} has no parent directory", path.display()))?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let tmp = temp_path(dir);
    record(Step::Temp(tmp.clone()));
    let result = (|| -> Result<()> {
        {
            let mut f =
                File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
            f.write_all(bytes)
                .with_context(|| format!("writing {}", tmp.display()))?;
            f.sync_all()
                .with_context(|| format!("fsync {}", tmp.display()))?;
            record(Step::SyncFile);
        }
        fs::rename(&tmp, path)
            .with_context(|| format!("renaming {} to {}", tmp.display(), path.display()))?;
        record(Step::Rename {
            from: tmp.clone(),
            to: path.to_path_buf(),
        });
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|()| dir.to_path_buf())
}

/// Makes the renames in `dir` durable: they live in its directory entry.
pub fn sync_dir(dir: &Path) -> Result<()> {
    File::open(dir)
        .and_then(|d| d.sync_all())
        .with_context(|| format!("fsync {}", dir.display()))?;
    record(Step::SyncDir(dir.to_path_buf()));
    Ok(())
}

/// Replaces a file only if it has not changed since it was read, the
/// compare-and-swap every in-place file uses. `expected` is what
/// `read_mtime` saw at read time, or None if the file was absent.
pub fn write_atomic_cas(path: &Path, bytes: &[u8], expected: Option<Seen>) -> Result<bool> {
    // Made here rather than by the write: the first file of a directory has
    // to be held too.
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    hold(path).swap(path, bytes, expected)
}

/// Which version of a file a reader saw. Two writes in one clock tick leave
/// one mtime, but each write renames a new file into place, so the inode
/// tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    modified: std::time::SystemTime,
    inode: u64,
}

pub fn read_mtime(path: &Path) -> Option<Seen> {
    let meta = fs::metadata(path).ok()?;
    Some(Seen {
        modified: meta.modified().ok()?,
        inode: std::os::unix::fs::MetadataExt::ino(&meta),
    })
}
