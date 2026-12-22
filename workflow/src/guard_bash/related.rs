//! A project's own related-tests command prints the tests that read what a
//! change touches. The orchestrator's own commit skipped it and ran the tests
//! it thought of, so the one that pinned the old 404 page went red in the wave
//! run and held up the review (lareys m46). In a project that has the script,
//! a commit waits until it ran since the committed files last changed. A
//! subagent's commit does not: its branch is read and tested before it lands.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Call;
use super::cd::resolve;
use super::suite::{checkout, git_call};
use crate::gitcmd::Git;
use crate::shell::{argv, program_name};

/// The script's name, in the checkout's `scripts` folder, with any extension.
const SCRIPT: &str = "related-tests";
/// In the checkout's git folder, written when the script last ran.
const STAMP: &str = "related-tests-ran";
const RUNNERS: &[&str] = &["node", "tsx", "bun", "bash", "sh", "python3"];

pub fn refusal(call: &Call) -> Option<String> {
    if call.agent.is_some() {
        return None;
    }
    let mut added = false;
    for (here, argv) in placed(call) {
        if argv.first().map(|w| program_name(w)) != Some("git") {
            continue;
        }
        let Some((sub, at)) = git_call(&here, argv) else {
            continue;
        };
        added |= sub == "add";
        if sub != "commit" {
            continue;
        }
        let Some(top) = checkout(&at) else { continue };
        let Some(script) = script_of(&top) else {
            continue;
        };
        let ran = stamp(&top)
            .and_then(|stamp| std::fs::metadata(stamp).ok())
            .and_then(|m| m.modified().ok());
        let newest = committed(&at, argv, added)
            .iter()
            .filter_map(|path| changed_at(&top.join(path)))
            .max();
        if newest.is_some() && newest > ran {
            return Some(format!(
                "workflow guard refused this on purpose: {script} has not run since these files last changed, and a test that pins what they replace goes red only in the wave run.\n\
                 Run it on the change in a call of its own, then the test files it prints, then commit."
            ));
        }
    }
    None
}

/// Note each run of a project's script that `call` starts.
pub fn record(call: &Call) {
    for (here, argv) in placed(call) {
        let script = match argv {
            [runner, args @ ..] if RUNNERS.contains(&program_name(runner)) => {
                args.iter().find(|a| !a.starts_with('-'))
            }
            _ => argv.first(),
        };
        let Some(path) = script.map(|script| resolve(&here, script)) else {
            continue;
        };
        if let Some(top) = path.parent().and_then(Path::parent)
            && script_of(top).is_some_and(|script| top.join(script) == path)
            && let Some(stamp) = stamp(top)
        {
            let _ = std::fs::write(stamp, "");
        }
    }
}

/// Each command's words with the folder it runs in, as the line's `cd`s move
/// it.
fn placed<'a>(call: &'a Call) -> Vec<(PathBuf, &'a [String])> {
    let mut dirs = vec![call.cwd.to_path_buf()];
    let mut out = Vec::new();
    for command in call.commands {
        dirs.truncate(command.depth + 1);
        while dirs.len() <= command.depth {
            dirs.push(dirs[dirs.len() - 1].clone());
        }
        let argv = argv(&command.words);
        if argv.first().is_some_and(|w| w == "cd" || w == "pushd")
            && let Some(to) = argv.get(1)
            && !to.starts_with('-')
            && !to.contains('$')
        {
            dirs[command.depth] = resolve(&dirs[command.depth], to);
        }
        out.push((dirs[command.depth].clone(), argv));
    }
    out
}

/// `scripts/related-tests.<ext>` of the checkout at `top`, if it has one.
fn script_of(top: &Path) -> Option<String> {
    std::fs::read_dir(top.join("scripts"))
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_file())
        .find(|entry| entry.path().file_stem().is_some_and(|stem| stem == SCRIPT))
        .map(|entry| format!("scripts/{}", entry.file_name().to_string_lossy()))
}

fn stamp(top: &Path) -> Option<PathBuf> {
    let git = Git::at(top).out(&["rev-parse", "--absolute-git-dir"])?;
    Some(Path::new(git.trim()).join(STAMP))
}

/// What the commit `argv` takes in `at`, by path from the top: what is
/// staged, or every change with an `add` before it, or with `-a` or the paths
/// it names, the changes of tracked files there.
fn committed(at: &Path, argv: &[String], added: bool) -> Vec<String> {
    let end = argv.iter().position(|w| w == "--").unwrap_or(argv.len());
    let named = argv.get(end + 1..).unwrap_or_default();
    let all = argv[..end].iter().any(|w| w == "--all" || is_short(w, 'a'));
    let (mut args, before) = if added || all || !named.is_empty() {
        let untracked = match added {
            true => "--untracked-files=all",
            false => "--untracked-files=no",
        };
        // Each path stands after its two status letters and a space.
        let status = [
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            untracked,
        ];
        (status.to_vec(), 3)
    } else {
        let staged = ["diff", "--cached", "--name-only", "-z", "--no-renames"];
        (staged.to_vec(), 0)
    };
    if !added && !named.is_empty() {
        args.push("--");
        args.extend(named.iter().map(String::as_str));
    }
    Git::at(at)
        .bytes(&args)
        .split(|b| *b == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok()?.get(before..))
        .filter(|path| !path.is_empty())
        .map(String::from)
        .collect()
}

/// A bundle of short flags that holds `flag`, as `-am` holds `a`.
fn is_short(word: &str, flag: char) -> bool {
    word.starts_with('-') && !word.starts_with("--") && word.contains(flag)
}

/// When `path` last changed; for one that is gone, when its folder did.
fn changed_at(path: &Path) -> Option<SystemTime> {
    path.ancestors()
        .find_map(|p| std::fs::symlink_metadata(p).ok())
        .and_then(|m| m.modified().ok())
}
