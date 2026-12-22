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
const EXTENSIONS: &[&str] = &["ts", "mts", "js", "mjs", "cjs", "sh", "py"];
const RUNNERS: &[&str] = &[
    "node", "tsx", "bun", "deno", "pnpm", "npm", "yarn", "bash", "sh", "python3",
];

pub fn refusal(call: &Call) -> Option<String> {
    if call.agent.is_some() {
        return None;
    }
    // The changes this call stages before the commit.
    let mut added: Vec<PathBuf> = Vec::new();
    for (here, argv) in placed(call) {
        if argv.first().map(|w| program_name(w)) != Some("git") {
            continue;
        }
        let Some((sub, at)) = git_call(&here, argv) else {
            continue;
        };
        if sub == "add" {
            added.extend(changed(&at, &added_paths(argv), true));
        }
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
        let newest = committed(&at, argv, &added)
            .iter()
            .filter(|path| path.starts_with(&top))
            .filter_map(|path| changed_at(path))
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
        let runner = argv
            .first()
            .is_some_and(|w| RUNNERS.contains(&program_name(w)));
        // The script is any word of a runner's, past its options and their
        // values, or the program itself.
        for word in argv.iter().take(if runner { argv.len() } else { 1 }) {
            let path = resolve(&here, word);
            if let Some(top) = path.parent().and_then(Path::parent)
                && script_of(top).is_some_and(|script| top.join(script) == path)
                && let Some(stamp) = stamp(top)
            {
                // Some bytes: an empty file written empty may keep its time.
                let _ = std::fs::write(stamp, "ran\n");
            }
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
        .filter_map(|entry| entry.file_name().into_string().ok())
        .find(|name| {
            name.split_once('.')
                .is_some_and(|(stem, ext)| stem == SCRIPT && EXTENSIONS.contains(&ext))
        })
        .map(|name| format!("scripts/{name}"))
}

fn stamp(top: &Path) -> Option<PathBuf> {
    let git = Git::at(top).out(&["rev-parse", "--absolute-git-dir"])?;
    Some(Path::new(git.trim()).join(STAMP))
}

/// What the commit `argv` takes in `at`: the paths it names, or what is
/// staged and what the call `added` before it, and with `-a` every change of
/// a tracked file.
fn committed(at: &Path, argv: &[String], added: &[PathBuf]) -> Vec<PathBuf> {
    let end = argv.iter().position(|w| w == "--").unwrap_or(argv.len());
    let named = paths(argv.get(end + 1..).unwrap_or_default());
    if !named.is_empty() {
        return changed(at, &named, true);
    }
    let staged = Git::at(at).bytes(&["diff", "--cached", "--name-only", "-z", "--no-renames"]);
    let mut taken = from_top(at, &staged, 0);
    taken.extend(added.iter().cloned());
    if argv[..end].iter().any(|w| w == "--all" || takes_all(w)) {
        taken.extend(changed(at, &[], false));
    }
    taken
}

/// The changed files under `paths` in `at`, or everywhere without one.
fn changed(at: &Path, paths: &[&str], untracked: bool) -> Vec<PathBuf> {
    let mut args = vec![
        "--no-optional-locks",
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        if untracked {
            "--untracked-files=all"
        } else {
            "--untracked-files=no"
        },
        "--",
    ];
    args.extend(paths);
    // Each path stands after its two status letters and a space.
    from_top(at, &Git::at(at).bytes(&args), 3)
}

/// The paths of git's `-z` output, each after `before` bytes, from the
/// checkout's top.
fn from_top(at: &Path, listed: &[u8], before: usize) -> Vec<PathBuf> {
    let Some(top) = checkout(at) else {
        return Vec::new();
    };
    listed
        .split(|b| *b == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok()?.get(before..))
        .filter(|path| !path.is_empty())
        .map(|path| top.join(path))
        .collect()
}

/// The paths `git add` names, none when it takes every change.
fn added_paths(argv: &[String]) -> Vec<&str> {
    let all = ["-A", "--all", "-u", "--update"];
    let after = argv.iter().position(|w| w == "add").map_or(0, |at| at + 1);
    match argv.iter().any(|w| all.contains(&w.as_str())) {
        true => Vec::new(),
        false => paths(&argv[after..]),
    }
}

/// The paths among `words`, up to a redirection: git's own options and the
/// file its output goes to are none.
fn paths(words: &[String]) -> Vec<&str> {
    words
        .iter()
        .map(String::as_str)
        .take_while(|w| {
            !w.trim_start_matches(|c: char| c.is_ascii_digit())
                .starts_with(['>', '<', '&'])
        })
        .filter(|w| !w.starts_with('-'))
        .collect()
}

/// Whether a bundle of short flags holds `-a`, as `-am` does, before a flag
/// whose value is the rest of the word, as in `-mAdd`.
fn takes_all(word: &str) -> bool {
    word.starts_with('-')
        && !word.starts_with("--")
        && word
            .chars()
            .take_while(|c| !matches!(c, 'm' | 'F' | 'C' | 'c' | 't' | 'S' | 'u'))
            .any(|c| c == 'a')
}

/// When `path` last changed; for one that is gone, when its folder did.
fn changed_at(path: &Path) -> Option<SystemTime> {
    path.ancestors()
        .find_map(|p| std::fs::symlink_metadata(p).ok())
        .and_then(|m| m.modified().ok())
}
