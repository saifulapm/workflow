//! How much memory and disk this machine has left, in the kB that
//! /proc/meminfo, df, quota and du count in. Each is read through a seam a
//! test can point elsewhere: `WORKFLOW_PROC` for /proc, and `WORKFLOW_DF`,
//! `WORKFLOW_QUOTA` and `WORKFLOW_DU` for the three tools.
//! `None` is a machine that does not say, which holds nothing back.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A gigabyte in kB.
pub const GB: u64 = 1024 * 1024;

pub fn proc() -> PathBuf {
    std::env::var_os("WORKFLOW_PROC").map_or_else(|| PathBuf::from("/proc"), PathBuf::from)
}

pub fn available_memory() -> Option<u64> {
    let meminfo = std::fs::read_to_string(proc().join("meminfo")).ok()?;
    meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// What is free on the disk that holds `path`.
pub fn free_disk(path: &Path) -> Option<u64> {
    printed("WORKFLOW_DF", "df", &["-Pk"], path)?
        .lines()
        .nth(1)?
        .split_whitespace()
        .nth(3)?
        .parse()
        .ok()
}

/// What this user may still write under `mount`, and the most they may hold
/// there. df does not know it: it shows a tmpfs with room to a user whose
/// next write fails.
pub fn quota_left(mount: &Path) -> Option<(u64, u64)> {
    let shown = printed("WORKFLOW_QUOTA", "quota", &["-wp", "-f"], mount)?;
    // Two heading lines, then device, blocks, soft limit and hard limit. The
    // blocks carry a star once they are over.
    let mut row = shown.lines().nth(2)?.split_whitespace().skip(1);
    let used: u64 = row.next()?.trim_end_matches('*').parse().ok()?;
    let limit: u64 = row.nth(1)?.parse().ok()?;
    (limit > 0).then(|| (limit.saturating_sub(used), limit))
}

/// Each folder up to two levels under `path` with what it holds.
pub fn folder_sizes(path: &Path) -> Vec<(u64, PathBuf)> {
    printed("WORKFLOW_DU", "du", &["-xk", "--max-depth=2"], path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter_map(|(kb, folder)| Some((kb.parse().ok()?, PathBuf::from(folder))))
        .collect()
}

/// What the tool named by `seam`, or else `tool`, prints about `path`. Its
/// exit code says nothing: quota's is 1 over the limit, and du's when one
/// folder is closed to it.
fn printed(seam: &str, tool: &str, args: &[&str], path: &Path) -> Option<String> {
    let out = Command::new(std::env::var_os(seam).unwrap_or_else(|| tool.into()))
        .args(args)
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}
