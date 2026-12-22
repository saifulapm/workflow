//! The staged format check. A commit that lands an unformatted file turns the
//! project's own format check red for whoever builds next, or a whole verify
//! after its last test. A new file is in no `git diff --name-only`, so a list
//! made by hand misses it: this reads what is staged.
//!
//! Rust is read from the staged blob (`git show :<path>`), not the work tree,
//! because the commit is made of the index, and rustfmt runs from the crate's
//! folder so a `rustfmt.toml` there applies. Everything else goes to oxfmt as
//! work-tree files, which its config's ignore patterns name, and only in a
//! package whose scripts check with it: one merely installed is no rule of
//! the project's. Both fail open: no formatter means no check.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::gitcmd::Git;
use crate::lint_staged::{complains, inside, staged};
use crate::{exit, warn};

/// Check every staged file under `spec` (a pathspec, or none). Names each one
/// a formatter would change and returns `exit::FAILED`, or `exit::OK`.
pub fn check_staged(git: &Git, top: &Path, spec: &[String]) -> i32 {
    let mut failed = false;
    let mut packages: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for rel in &staged(git, spec) {
        if !rel.ends_with(".rs") {
            if let Some(dir) = checked_package(top, rel) {
                let file = inside(top, &dir, rel);
                packages.entry(dir).or_default().push(file);
            }
            continue;
        }
        let blob = git.bytes(&["show", &format!(":{rel}")]);
        let (dir, edition) = crate_of(top, rel);
        if unformatted(&blob, &dir, &edition) == Some(true) {
            warn(format!(
                "hygiene: {rel} is not rustfmt-clean; run cargo fmt --manifest-path {}/Cargo.toml",
                dir.display()
            ));
            failed = true;
        }
    }
    for (dir, files) in &packages {
        let Some(bin) = dir
            .ancestors()
            .take_while(|d| d.starts_with(top))
            .map(|d| d.join("node_modules/.bin/oxfmt"))
            .find(|bin| bin.is_file())
        else {
            continue;
        };
        // Files the project's config ignores are no error.
        let lead = ["--check", "--no-error-on-unmatched-pattern"];
        failed |= complains(dir, &bin, &lead, files, "would change staged files");
    }
    if failed { exit::FAILED } else { exit::OK }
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

/// Would rustfmt change `source`? `None` when rustfmt cannot be run or cannot
/// format it (a syntax error is the compiler's to report). It compares the
/// formatted text with the input because `rustfmt --check` on stdin exits 0
/// even when it prints a diff.
fn unformatted(source: &[u8], dir: &Path, edition: &str) -> Option<bool> {
    let mut child = Command::new("rustfmt")
        .args(["--edition", edition])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let input = source.to_vec();
    // A thread writes while this one reads, so a large file cannot fill both pipes.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let out = child.wait_with_output().ok()?;
    let _ = writer.join();
    out.status.success().then(|| out.stdout != source)
}
