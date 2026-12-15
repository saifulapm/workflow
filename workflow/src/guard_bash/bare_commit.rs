//! A `git commit` with no `-- <paths>` takes everything staged: an
//! orchestrator staged its own paths, ran a bare commit, and took the 16
//! files another session in the same checkout had staged. Linux only: a
//! machine without /proc refuses nothing.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::Call;
use super::suite::{checkout, git_call};
use crate::shell::{argv, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: another Claude session uses this checkout, and a bare commit takes its staged files too.\n\
Commit only your own paths: git commit -m \"<message>\" -- <paths>";

pub fn refusal(call: &Call) -> Option<&'static str> {
    for command in call.commands {
        let argv = argv(&command.words);
        if argv.first().map(|w| program_name(w)) == Some("git")
            && let Some(("commit", at)) = git_call(call.cwd, argv)
            && !names_paths(argv)
            && other_session_in(&at)
        {
            return Some(REFUSAL);
        }
    }
    None
}

/// A `--` with at least one path after it.
fn names_paths(argv: &[String]) -> bool {
    argv.iter()
        .position(|w| w == "--")
        .is_some_and(|at| at + 1 < argv.len())
}

/// A process named `claude` whose cwd is in the checkout of `dir`, other
/// than the claude that runs this hook, which is one of its ancestors.
fn other_session_in(dir: &Path) -> bool {
    let Some(root) = checkout(dir) else {
        return false;
    };
    let Ok(procs) = fs::read_dir("/proc") else {
        return false;
    };
    let own = ancestors();
    procs.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
            return false;
        };
        let proc = entry.path();
        !own.contains(&pid)
            && fs::read_to_string(proc.join("comm")).is_ok_and(|c| c.trim_end() == "claude")
            && fs::read_link(proc.join("cwd"))
                .is_ok_and(|cwd| checkout(&cwd).as_deref() == Some(&root))
    })
}

/// This process and every parent up its PPid chain.
fn ancestors() -> HashSet<u32> {
    let mut seen = HashSet::new();
    let mut pid = std::process::id();
    while pid != 0 && seen.insert(pid) {
        pid = fs::read_to_string(format!("/proc/{pid}/status"))
            .ok()
            .and_then(|status| {
                status
                    .lines()
                    .find_map(|l| l.strip_prefix("PPid:"))
                    .and_then(|p| p.trim().parse().ok())
            })
            .unwrap_or(0);
    }
    seen
}
