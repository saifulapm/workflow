//! How much memory and disk this machine has left, in the kB that
//! /proc/meminfo and df count in. Both are read through seams a test can
//! point elsewhere: `WORKFLOW_PROC` for /proc and `WORKFLOW_DF` for df.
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
    let df = std::env::var_os("WORKFLOW_DF").unwrap_or_else(|| "df".into());
    let out = Command::new(df)
        .arg("-Pk")
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .nth(1)?
        .split_whitespace()
        .nth(3)?
        .parse()
        .ok()
}
