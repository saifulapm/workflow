//! The staged format check. A commit that lands an unformatted file turns the
//! project's own format check red for whoever builds next, or a whole verify
//! after its last test. A new file is in no `git diff --name-only`, so a list
//! made by hand misses it: this reads what is staged.
//!
//! The staged text counts, not the file on disk, because the commit is made
//! of the index: a file formatted and not staged again still lands as it was.
//! rustfmt reads each staged blob (`git show :<path>`) in the crate's folder,
//! so a `rustfmt.toml` there applies. oxfmt checks everything else, only in a
//! package whose scripts check with it: one merely installed is no rule of
//! the project's. Both fail open: no formatter means no check.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::gitcmd::Git;
use crate::lint_staged::{inside, staged};
use crate::{exit, warn};

/// Check every staged file under `spec` (a pathspec, or none). Names each one
/// a formatter would change and returns `exit::FAILED`, or `exit::OK`.
pub fn check_staged(git: &Git, top: &Path, spec: &[String]) -> i32 {
    let mut failed = false;
    let staged = staged(git, spec);
    let mut packages: BTreeMap<PathBuf, Vec<&str>> = BTreeMap::new();
    for rel in &staged {
        if !rel.ends_with(".rs") {
            if let Some(dir) = checked_package(top, rel) {
                packages.entry(dir).or_default().push(rel);
            }
            continue;
        }
        let (dir, edition) = crate_of(top, rel);
        let mut rustfmt = Command::new("rustfmt");
        rustfmt.args(["--edition", &edition]).current_dir(&dir);
        if would_change(&mut rustfmt, blob(git, rel)) == Some(true) {
            warn(format!(
                "hygiene: {rel} is not rustfmt-clean; run cargo fmt --manifest-path {}/Cargo.toml",
                dir.display()
            ));
            failed = true;
        }
    }
    for (dir, files) in &packages {
        for file in oxfmt_would_change(git, top, dir, files) {
            warn(format!(
                "hygiene: {file} is not oxfmt-clean as staged; run oxfmt on it in {}, then git add it",
                dir.display()
            ));
            failed = true;
        }
    }
    if failed { exit::FAILED } else { exit::OK }
}

/// The text of `rel`, a path from the top, that the commit would take.
fn blob(git: &Git, rel: &str) -> Vec<u8> {
    git.bytes(&["show", &format!(":{rel}")])
}

/// Which of the staged `files` the oxfmt of the package in `dir` would change.
/// One run checks them all on disk; a file edited since it was staged is
/// judged alone, by its staged text.
fn oxfmt_would_change<'a>(git: &Git, top: &Path, dir: &Path, files: &[&'a str]) -> Vec<&'a str> {
    let Some(bin) = dir
        .ancestors()
        .take_while(|d| d.starts_with(top))
        .map(|d| d.join("node_modules/.bin/oxfmt"))
        .find(|bin| bin.is_file())
    else {
        return Vec::new();
    };
    let edited = git.bytes(&["diff", "--name-only", "-z"]);
    let edited: Vec<&[u8]> = edited.split(|b| *b == 0).collect();
    let (edited, same): (Vec<&str>, Vec<&str>) = files
        .iter()
        .partition(|file| edited.contains(&file.as_bytes()));
    let mut found: Vec<&str> = edited
        .into_iter()
        .filter(|file| {
            let mut oxfmt = Command::new(&bin);
            oxfmt
                .arg(format!("--stdin-filepath={}", inside(top, dir, file)))
                .current_dir(dir);
            would_change(&mut oxfmt, blob(git, file)) == Some(true)
        })
        .collect();
    if same.is_empty() {
        return found;
    }
    let out = Command::new(&bin)
        // A file the project's config ignores is no error.
        .args(["--check", "--no-error-on-unmatched-pattern"])
        .args(same.iter().map(|file| inside(top, dir, file)))
        .current_dir(dir)
        .output();
    let Ok(out) = out else { return found };
    if out.status.success() {
        return found;
    }
    // It names each file it would change, `<file> (<n>ms)`, and exits 1 as
    // well when it cannot load its config.
    let said = String::from_utf8_lossy(&out.stdout);
    let before = found.len();
    found.extend(same.into_iter().filter(|file| {
        let start = format!("{} (", inside(top, dir, file));
        said.lines().any(|line| line.starts_with(&start))
    }));
    if found.len() == before {
        print!("{said}");
        eprint!("{}", String::from_utf8_lossy(&out.stderr));
        warn(format!(
            "hygiene: oxfmt could not check {}; not checked",
            dir.display()
        ));
    }
    found
}

/// The folder of the nearest package.json above `rel` with a script that
/// checks with oxfmt: a package with a check of its own keeps its own config.
fn checked_package(top: &Path, rel: &str) -> Option<PathBuf> {
    top.join(rel)
        .ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(top))
        .find(|dir| {
            std::fs::read(dir.join("package.json"))
                .ok()
                .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
                .and_then(|package| package["scripts"].as_object().cloned())
                .is_some_and(|scripts| {
                    scripts
                        .values()
                        .filter_map(|script| script.as_str())
                        .any(|script| script.contains("oxfmt --check"))
                })
        })
        .map(Path::to_path_buf)
}

/// The folder of the nearest Cargo.toml above `rel` (the repo top when there is
/// none) and the edition it names, 2021 when it names none.
fn crate_of(top: &Path, rel: &str) -> (PathBuf, String) {
    let mut dir = top.join(rel);
    while dir.pop() {
        if let Ok(text) = std::fs::read_to_string(dir.join("Cargo.toml")) {
            return (dir, edition_in(&text).unwrap_or_else(|| "2021".into()));
        }
        if dir == top {
            break;
        }
    }
    (top.to_path_buf(), "2021".into())
}

/// The value of an `edition = "..."` line.
fn edition_in(manifest: &str) -> Option<String> {
    manifest.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("edition")?.trim_start();
        let value = rest.strip_prefix('=')?.trim();
        Some(value.trim_matches(['"', '\'']).to_string())
    })
}

/// Would the formatter `command` runs on stdin change `source`? `None` when it
/// cannot be run or cannot format it (a syntax error is the compiler's to
/// report). It compares the formatted text with the input because `rustfmt
/// --check` on stdin exits 0 even when it prints a diff.
fn would_change(command: &mut Command, source: Vec<u8>) -> Option<bool> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let input = source.clone();
    // A thread writes while this one reads, so a large file cannot fill both pipes.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let out = child.wait_with_output().ok()?;
    let _ = writer.join();
    out.status.success().then(|| out.stdout != source)
}
