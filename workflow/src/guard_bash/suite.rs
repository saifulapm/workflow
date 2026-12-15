//! A commit, merge, rebase or branch checkout while a test, typecheck or
//! lint runs from the same checkout moves HEAD under it: the hub version
//! test read a HEAD that changed under it, three times. Linux only: a
//! machine without /proc refuses nothing.

use std::fs;
use std::path::{Path, PathBuf};

use super::Call;
use super::cd::resolve;
use super::checks::{is_check, processes};
use crate::shell::{Op, Simple, argv, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: a commit, merge, rebase or branch checkout while a test, typecheck or lint runs from this checkout moves HEAD under the tests.\n\
Wait for its exit line, then run this in a call of its own.";

const EDIT_REFUSAL: &str = "workflow guard refused this on purpose: an edit while this checkout's suite runs turns it red on a change it never meant to test.\n\
Wait for the suite's exit line; write the next change in a scratch file meanwhile.";

/// An edit of `file` while its checkout's suite runs. A file not made yet
/// is judged by the nearest folder that is there.
pub fn edit_refusal(file: &Path) -> Option<&'static str> {
    let dir = file.ancestors().skip(1).find(|d| d.is_dir())?;
    suite_running_in(dir).then_some(EDIT_REFUSAL)
}

const WRITE_REFUSAL: &str = "workflow guard refused this on purpose: a write into this checkout while its suite runs turns it red on a change it never meant to test.\n\
Wait for the suite's exit line; write the next change in a scratch file meanwhile.";

pub fn refusal(call: &Call) -> Option<&'static str> {
    // The folder each subshell depth is in, as the line's `cd`s move it.
    let mut dirs = vec![call.cwd.to_path_buf()];
    for (at, command) in call.commands.iter().enumerate() {
        dirs.truncate(command.depth + 1);
        while dirs.len() <= command.depth {
            dirs.push(dirs[dirs.len() - 1].clone());
        }
        let here = &dirs[command.depth];
        let argv = argv(&command.words);
        if written_paths(here, command, call.commands.get(at + 1), argv)
            .iter()
            .any(|path| write_held(path))
        {
            return Some(WRITE_REFUSAL);
        }
        match argv.first().map(|w| program_name(w)) {
            Some("cd" | "pushd") => {
                if let Some(to) = argv
                    .get(1)
                    .filter(|t| !t.starts_with('-') && !t.contains('$'))
                {
                    dirs[command.depth] = resolve(here, to);
                }
            }
            Some("git") => {
                if let Some((sub, at)) = git_call(here, argv)
                    && moves_head(sub, argv)
                    && (suite_running_in(&at) || check_running_in(&at))
                {
                    return Some(REFUSAL);
                }
            }
            _ => {}
        }
    }
    None
}

/// The paths a simple command writes, as far as its words show: the targets
/// of `>`, `>>`, `>|`, `&>` (the lexer leaves them in the words, quotes off),
/// the files of `sed -i`, and the folder of `python -`, whose script the
/// guard cannot read. A target with a `$`, a backtick or a `&` (`2>&1`) is
/// unknown and left out, as is anything under /dev/.
fn written_paths(
    here: &Path,
    command: &Simple,
    after: Option<&Simple>,
    argv: &[String],
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut targets = Vec::new();
    let mut next = command.words.iter();
    while let Some(word) = next.next() {
        let Some(rest) = word
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim_start_matches('&')
            .strip_prefix('>')
        else {
            continue;
        };
        let rest = rest.strip_prefix('>').unwrap_or(rest);
        if !rest.is_empty() {
            targets.push(rest.to_string());
        } else if let Some(target) = next.next() {
            targets.push(target.clone());
        } else if command.then == Op::Pipe
            && let Some(target) = after.and_then(|c| c.words.first())
        {
            // `>|` reads as `>` and a pipe: the target heads the next command.
            targets.push(target.clone());
        }
    }
    match argv.first().map(|w| program_name(w)) {
        Some("sed")
            if argv
                .iter()
                .any(|a| a.starts_with("-i") || a.starts_with("--in-place")) =>
        {
            // The first plain word is the script, unless -e or -f gave it.
            let mut script_given = false;
            let mut plain = Vec::new();
            let mut args = argv[1..].iter();
            while let Some(arg) = args.next() {
                if matches!(arg.as_str(), "-e" | "-f") {
                    script_given = true;
                    args.next();
                } else if arg.starts_with("--expression") || arg.starts_with("--file") {
                    script_given = true;
                } else if !arg.starts_with('-') {
                    plain.push(arg.clone());
                }
            }
            targets.extend(plain.into_iter().skip(usize::from(!script_given)));
        }
        Some(name) if name.starts_with("python") && argv.iter().any(|a| a == "-") => {
            paths.push(here.to_path_buf());
        }
        _ => {}
    }
    paths.extend(
        targets
            .iter()
            .filter(|t| !t.contains(['$', '`', '&']) && !t.starts_with("/dev/"))
            .map(|t| resolve(here, t)),
    );
    paths
}

/// A write to `path` that the checkout's running suite would read half done:
/// the path is in a checkout whose suite runs, under neither its `.git` nor
/// anything git ignores. A path not made yet is judged by the nearest folder
/// that is there.
fn write_held(path: &Path) -> bool {
    let Some(dir) = path.ancestors().find(|d| d.is_dir()) else {
        return false;
    };
    if !suite_running_in(dir) {
        return false;
    }
    let (Some(root), Ok(real)) = (checkout(dir), fs::canonicalize(dir)) else {
        return false;
    };
    let Ok(inside) = real
        .join(path.strip_prefix(dir).unwrap_or(Path::new("")))
        .strip_prefix(&root)
        .map(Path::to_path_buf)
    else {
        return false;
    };
    if inside.starts_with(".git") {
        return false;
    }
    let ignored = std::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["check-ignore", "-q", "--"])
        .arg(if inside.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &inside
        })
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    !ignored
}

/// git's subcommand and the folder it runs in, past `-C <dir>` and `-c <kv>`.
pub(super) fn git_call<'a>(here: &Path, argv: &'a [String]) -> Option<(&'a str, PathBuf)> {
    let mut words = argv[1..].iter().map(String::as_str);
    let mut at = here.to_path_buf();
    while let Some(word) = words.next() {
        match word {
            "-C" => at = resolve(&at, words.next()?),
            "-c" => {
                words.next();
            }
            _ if word.starts_with('-') => {}
            sub => return Some((sub, at)),
        }
    }
    None
}

/// Whether git's `sub` moves HEAD: a commit, a merge, a rebase, or a
/// checkout or switch with no `--`, which a checkout of files has.
fn moves_head(sub: &str, argv: &[String]) -> bool {
    match sub {
        "commit" | "merge" | "rebase" => true,
        "checkout" | "switch" => !argv.iter().any(|w| w == "--"),
        _ => false,
    }
}

/// Some process runs a test, typecheck or lint from the checkout of `dir`.
fn check_running_in(dir: &Path) -> bool {
    let Some(root) = checkout(dir) else {
        return false;
    };
    processes(Path::new("/proc"))
        .iter()
        .any(|p| is_check(&p.argv) && checkout(&p.cwd).as_deref() == Some(&root))
}

/// The nearest ancestor of `dir` holding a `.git` entry: a directory in a
/// main checkout, a file in a linked worktree.
pub(super) fn checkout(dir: &Path) -> Option<PathBuf> {
    let dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    dir.ancestors()
        .find(|d| d.join(".git").symlink_metadata().is_ok())
        .map(Path::to_path_buf)
}

/// Some other process runs `cargo test` or `tests/run.sh` in that checkout.
fn suite_running_in(dir: &Path) -> bool {
    let Some(root) = checkout(dir) else {
        return false;
    };
    let Ok(procs) = fs::read_dir("/proc") else {
        return false;
    };
    let me = std::process::id().to_string();
    procs.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            return false;
        };
        if pid == me {
            return false;
        }
        let proc = entry.path();
        let Ok(cmdline) = fs::read(proc.join("cmdline")) else {
            return false;
        };
        let line = String::from_utf8_lossy(&cmdline).replace('\0', " ");
        if !line.contains("cargo test") && !line.contains("tests/run.sh") {
            return false;
        }
        fs::read_link(proc.join("cwd")).is_ok_and(|cwd| checkout(&cwd).as_deref() == Some(&root))
    })
}
