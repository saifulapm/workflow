//! `workflow watch --quiet <duration> <path>...`: exits once no named path has
//! changed for that long. The orchestrator starts it in the background beside
//! a reviewer or a walker, so a hung one is noticed when the watch exits.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::exit;

/// A number with `s`, `m` or `h`, as the seconds it is and the way it is
/// printed back: `2 s`, `10 min`, `1 h`.
fn parse(text: &str) -> Option<(u64, String)> {
    let (n, unit) = text.split_at(text.len().checked_sub(1)?);
    let n: u64 = n.parse().ok().filter(|n| *n > 0)?;
    let (secs, name) = match unit {
        "s" => (n, "s"),
        "m" => (n.checked_mul(60)?, "min"),
        "h" => (n.checked_mul(3600)?, "h"),
        _ => return None,
    };
    Some((secs, format!("{n} {name}")))
}

/// The newest mtime of a path: a file's own, or for a folder the newest of
/// itself and everything under it. A new file changes only its folder's mtime
/// and an edit deep in the tree only the file's, so both are read. A named
/// path is followed through a link, as an agent's output file links to its
/// transcript; links inside a folder are not, so a loop cannot hold it.
fn newest(path: &Path, follow: bool) -> Option<SystemTime> {
    let meta = if follow {
        fs::metadata(path)
    } else {
        fs::symlink_metadata(path)
    }
    .ok()?;
    let mut latest = meta.modified().ok();
    if meta.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            latest = latest.max(newest(&entry.path(), false));
        }
    }
    latest
}

pub fn cmd_watch(quiet: &str, paths: &[String]) -> i32 {
    let Some((secs, shown)) = parse(quiet) else {
        crate::warn(format!(
            "watch: bad duration: {quiet} (a number and s, m or h)"
        ));
        return exit::USAGE;
    };
    for p in paths {
        if fs::symlink_metadata(p).is_err() {
            eprintln!("watch: no such path: {p}");
            return exit::USAGE;
        }
    }
    let limit = Duration::from_secs(secs);
    let poll = (limit / 10).clamp(Duration::from_millis(50), Duration::from_secs(1));
    let snapshot = || {
        paths
            .iter()
            .map(|p| newest(Path::new(p), true))
            .collect::<Vec<_>>()
    };

    let mut seen = snapshot();
    let mut since = Instant::now();
    while since.elapsed() < limit {
        thread::sleep(poll);
        let now = snapshot();
        if now != seen {
            seen = now;
            since = Instant::now();
        }
    }
    println!("quiet {shown}: {}", paths.join(" "));
    exit::OK
}
