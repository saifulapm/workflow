//! One whole suite at a time on a machine, and only with room for it: two
//! at once, a suite beside a walk, or one with too little memory or /tmp
//! starved each other's timed tests and turned waves red (lessons of
//! 2026-11-21, 12-06, 12-08 and 12-11). A targeted run is never held.
//!
//! The machine is read through seams a test can point elsewhere:
//! `WORKFLOW_PROC` for /proc, `WORKFLOW_DF` for df, and HOME for ~/.cache.
//! What cannot be read holds nothing back.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::Call;
use super::checks::{is_whole_suite, processes};
use crate::shell::argv;

/// A gigabyte in the kB that /proc/meminfo and df count in.
const GB: u64 = 1024 * 1024;
const MEMORY_NEEDED: u64 = 3;
const TMP_NEEDED: u64 = 2;
/// A walk log written in this long is a walk under way.
const WALK_QUIET: Duration = Duration::from_secs(10 * 60);

pub fn refusal(call: &Call) -> Option<String> {
    if !call.commands.iter().any(|c| is_whole_suite(argv(&c.words))) {
        return None;
    }
    let proc =
        std::env::var_os("WORKFLOW_PROC").map_or_else(|| PathBuf::from("/proc"), PathBuf::from);
    let why = other_suite(&proc)
        .or_else(|| short_memory(&proc))
        .or_else(short_tmp)
        .or_else(walking)?;
    Some(format!(
        "workflow guard refused this on purpose: a whole suite needs a quiet machine, and {why}.\n\
         Run the test files you touched by path meanwhile; start the whole suite once that is over."
    ))
}

/// Another whole suite, from any checkout: its id and folder.
fn other_suite(proc: &Path) -> Option<String> {
    let found = processes(proc)
        .into_iter()
        .find(|p| is_whole_suite(&p.argv))?;
    Some(format!(
        "one already runs: pid {} in {}",
        found.pid,
        found.cwd.display()
    ))
}

fn short_memory(proc: &Path) -> Option<String> {
    let meminfo = std::fs::read_to_string(proc.join("meminfo")).ok()?;
    let kb: u64 = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    (kb < MEMORY_NEEDED * GB).then(|| {
        format!(
            "{:.1} GB available, {MEMORY_NEEDED} GB needed",
            kb as f64 / GB as f64
        )
    })
}

fn short_tmp() -> Option<String> {
    let df = std::env::var_os("WORKFLOW_DF").unwrap_or_else(|| "df".into());
    let out = std::process::Command::new(df)
        .args(["-Pk", "/tmp"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let kb: u64 = text
        .lines()
        .nth(1)?
        .split_whitespace()
        .nth(3)?
        .parse()
        .ok()?;
    (kb < TMP_NEEDED * GB).then(|| {
        format!(
            "{:.1} GB free in /tmp, {TMP_NEEDED} GB needed",
            kb as f64 / GB as f64
        )
    })
}

/// A `walk.log` in a folder of ~/.cache written in the last 10 minutes.
fn walking() -> Option<String> {
    let cache = PathBuf::from(std::env::var_os("HOME")?).join(".cache");
    let now = SystemTime::now();
    std::fs::read_dir(cache)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("walk.log"))
        .find(|log| {
            std::fs::metadata(log)
                .and_then(|m| m.modified())
                .is_ok_and(|at| now.duration_since(at).unwrap_or_default() < WALK_QUIET)
        })
        .map(|log| {
            format!(
                "a walk is under way: {} changed in the last 10 minutes",
                log.display()
            )
        })
}
