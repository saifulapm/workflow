//! One whole suite at a time on a machine, and only with room for it: two
//! at once, a suite beside a walk, or one with too little memory or /tmp
//! starved each other's timed tests and turned waves red (lessons of
//! 2026-11-21, 12-06, 12-08 and 12-11). A targeted run is never held, and a
//! walker is held only by a suite.
//!
//! The machine is read through seams a test can point elsewhere: those of
//! [`crate::room`], and HOME for ~/.cache. What cannot be read holds nothing
//! back.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::Call;
use super::checks::{Process, is_whole_suite, parent, processes};
use super::env::past_redirections;
use super::walks::is_walker;
use crate::room::{self, GB};
use crate::shell::{self, Simple, argv, handed_line, program_name};

const MEMORY_NEEDED: u64 = 3;
const TMP_NEEDED: u64 = 2;
/// A walk log written in this long is a walk under way.
const WALK_QUIET: Duration = Duration::from_secs(10 * 60);

pub fn refusal(call: &Call) -> Option<String> {
    if !call.commands.iter().any(|c| runs_a_suite(&c.words)) {
        return None;
    }
    let why = other_suite(&room::proc())
        .or_else(short_memory)
        .or_else(short_tmp)
        .or_else(walking)?;
    Some(format!(
        "workflow guard refused this on purpose: a whole suite needs a quiet machine, and {why}.\n\
         Run the test files you touched by path meanwhile; start the whole suite once that is over."
    ))
}

/// A walker's launch while a whole suite runs: a suite waits for a walk, and
/// a walk for a suite, since each slows the other's timings.
pub fn walker_refusal(tool: &Value) -> Option<String> {
    if !is_walker(tool["subagent_type"].as_str(), tool["prompt"].as_str()?) {
        return None;
    }
    let why = other_suite(&room::proc())?;
    Some(format!(
        "workflow guard refused this on purpose: a walk needs a machine with no whole suite on it, and {why}.\n\
         Start the walker once that has ended."
    ))
}

/// Whether `words` run a whole suite now or further on: by themselves, or in
/// the line they hand to a shell or to `eval`, as Claude Code's own shell
/// does. A suite's build is a part of it, and no test process shows then.
fn runs_a_suite(words: &[String]) -> bool {
    let (words, _) = past_redirections(words);
    let argv = argv(&words);
    let line = match argv {
        [eval, line, ..] if eval == "eval" => Some(line.as_str()),
        _ => handed_line(argv),
    };
    is_whole_suite(argv)
        || verifies_a_turn(argv)
        || line
            .and_then(shell::commands)
            .is_some_and(|commands| starts_a_suite(&commands))
}

/// Whether a shell given `commands` runs a whole suite, as far as its text can
/// say. One that waits for another run's end must not hold that run back, and
/// a run cut short by a `$( )` may name files. Either shows as a process of
/// its own once it starts.
fn starts_a_suite(commands: &[Simple]) -> bool {
    !commands.iter().any(|c| waits(&c.words))
        && commands
            .iter()
            .any(|c| !c.substitutes && runs_a_suite(&c.words))
}

/// Whether `words` sit out a time or another process, by themselves or in
/// the line they hand to a shell.
fn waits(words: &[String]) -> bool {
    let argv = argv(words);
    let Some(program) = argv.first().map(|p| program_name(p)) else {
        return false;
    };
    program == "sleep"
        || program == "tail" && argv.iter().any(|w| w.starts_with("--pid"))
        || handed_line(argv)
            .and_then(shell::commands)
            .is_some_and(|commands| commands.iter().any(|c| waits(&c.words)))
}

/// `workflow turn verify` runs the project's whole suite below it.
fn verifies_a_turn(argv: &[String]) -> bool {
    argv.first().is_some_and(|p| program_name(p) == "workflow") && argv[1..] == ["turn", "verify"]
}

/// Another whole suite, from any checkout: its id and folder.
fn other_suite(proc: &Path) -> Option<String> {
    let all = processes(proc);
    let above = above(proc);
    let found = all
        .iter()
        .find(|p| !is_own(p, &all, &above) && runs_a_suite(&p.argv))?;
    Some(format!(
        "one already runs: pid {} in {}",
        found.pid,
        found.cwd.display()
    ))
}

/// The processes this one runs below. tests/suite.sh asks the guard from
/// inside its own run, so these may be a suite, and never another one.
fn above(proc: &Path) -> Vec<String> {
    let first = std::os::unix::process::parent_id().to_string();
    std::iter::successors(Some(first), |pid| parent(proc, pid))
        .take_while(|pid| pid != "0")
        .collect()
}

/// One of the processes `above`, or the copy bash makes of a shell among
/// them for a second job, which shows the same text.
fn is_own(process: &Process, all: &[Process], above: &[String]) -> bool {
    above.contains(&process.pid)
        || process.parent.as_ref().is_some_and(|parent| {
            above.contains(parent)
                && all
                    .iter()
                    .any(|p| p.pid == *parent && p.argv == process.argv)
        })
}

fn short_memory() -> Option<String> {
    let kb = room::available_memory()?;
    (kb < MEMORY_NEEDED * GB).then(|| {
        format!(
            "{:.1} GB available, {MEMORY_NEEDED} GB needed",
            kb as f64 / GB as f64
        )
    })
}

fn short_tmp() -> Option<String> {
    let kb = room::free_disk(Path::new("/tmp"))?;
    (kb < TMP_NEEDED * GB).then(|| {
        format!(
            "{:.1} GB free in /tmp, {TMP_NEEDED} GB needed",
            kb as f64 / GB as f64
        )
    })
}

/// A `walk.log` of a run under ~/.cache, or in a walk's own folder in it,
/// written in the last 10 minutes and not ended.
fn walking() -> Option<String> {
    let cache = PathBuf::from(std::env::var_os("HOME")?).join(".cache");
    let folders = |of: &Path| {
        let entries = std::fs::read_dir(of).into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).collect::<Vec<_>>()
    };
    folders(&cache)
        .into_iter()
        .flat_map(|run| std::iter::once(run.clone()).chain(folders(&run)))
        .map(|folder| folder.join("walk.log"))
        .find(|log| under_way(log))
        .map(|log| {
            format!(
                "a walk is under way: {} changed in the last 10 minutes",
                log.display()
            )
        })
}

/// The log of a walk that is over ends in a line `walk ended`, a time after
/// it or none; one that died leaves no such line and counts as quiet later.
fn under_way(log: &Path) -> bool {
    let fresh = std::fs::metadata(log)
        .and_then(|m| m.modified())
        .is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() < WALK_QUIET);
    fresh
        && std::fs::read(log).is_ok_and(|text| {
            !String::from_utf8_lossy(&text)
                .trim_end()
                .lines()
                .next_back()
                .is_some_and(|last| last.starts_with("walk ended"))
        })
}
