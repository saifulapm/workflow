//! A test run while the user's quota on /tmp is nearly used up. Its writes
//! fail with EDQUOT, which a test shows as SQLITE_IOERR_WRITE, an abort or an
//! empty log, so a suite that had passed read like twelve broken tests, three
//! times. The run goes ahead: what fills the quota is often another session's
//! and not this one's to delete. The agent reads this beside its result.

use std::path::{Path, PathBuf};

use super::Call;
use super::checks::runs_tests;
use crate::room::{self, GB};
use crate::shell::argv;

const TMP: &str = "/tmp";
const NEEDED: u64 = 2;
/// How many folders it names.
const NAMED: usize = 3;

pub fn warning(call: &Call) -> Option<String> {
    let mut given = std::env::var("TMPDIR").ok();
    let mut held = false;
    for command in call.commands {
        let argv = argv(&command.words);
        let exports = argv.first().is_some_and(|w| w == "export");
        let own = command
            .words
            .iter()
            .find_map(|w| w.strip_prefix("TMPDIR="))
            .map(String::from);
        if exports {
            given = own.or(given);
        } else if runs_tests(argv) {
            let dir = own.or_else(|| given.clone());
            held |= dir.is_none_or(|dir| Path::new(&dir).starts_with(TMP));
        }
    }
    if !held {
        return None;
    }
    let (left, limit) = room::quota_left(Path::new(TMP))?;
    if left >= NEEDED * GB {
        return None;
    }
    let shown = |kb: u64| format!("{:.1} GB", kb as f64 / GB as f64);
    let largest: Vec<String> = largest()
        .into_iter()
        .map(|(kb, folder)| format!("{} {}", shown(kb), folder.display()))
        .collect();
    Some(format!(
        "workflow guard: your quota on /tmp has {} of {} left, and df does not show it. A test \
         that fails here with SQLITE_IOERR_WRITE, EDQUOT, an abort or an empty log may have met \
         that and no bug. Largest: {}. Delete only what is yours, or run the tests with TMPDIR in \
         a folder of their own under ~/.cache, removed after.",
        shown(left),
        shown(limit),
        largest.join(", ")
    ))
}

/// The largest folders right under /tmp, with each project's own in place of
/// the one Claude Code keeps every session's scratch in.
fn largest() -> Vec<(u64, PathBuf)> {
    let claude = |folder: &Path| {
        folder
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("claude-"))
    };
    let mut found: Vec<(u64, PathBuf)> = room::folder_sizes(Path::new(TMP))
        .into_iter()
        .filter(|(_, folder)| {
            folder.parent().is_some_and(|parent| {
                parent == Path::new(TMP) && !claude(folder)
                    || parent.parent() == Some(Path::new(TMP)) && claude(parent)
            })
        })
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.truncate(NAMED);
    found
}
