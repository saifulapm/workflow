//! The staged JS/TS lint. A pipe through `tail` once cut a linter's errors and
//! a commit landed with four of them, so hygiene runs the app's own linter over
//! the staged files and prints everything it says.
//!
//! It lints the work-tree files, not the staged blobs, because a linter reads
//! its config beside the files. It runs from the app's folder (the nearest one
//! above a file with the linter in `node_modules/.bin`) and fails open: no
//! linter, or one that cannot start, means no check.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::gitcmd::Git;
use crate::{exit, warn};

const EXTENSIONS: [&str; 9] = ["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "vue"];

/// The linters, in the order one folder prefers them, with the arguments that
/// go before the files.
const LINTERS: [(&str, &[&str]); 3] = [("oxlint", &[]), ("eslint", &[]), ("biome", &["lint"])];

/// Lint the staged JS/TS files under `spec` (a pathspec, or none). Returns
/// `exit::FAILED` when a linter reports errors, else `exit::OK`.
pub fn check_staged(git: &Git, top: &Path, spec: &[String]) -> i32 {
    let mut args = vec![
        "diff",
        "--cached",
        "--name-only",
        "--diff-filter=ACMR",
        "-z",
    ];
    if !spec.is_empty() {
        args.push("--");
        args.extend(spec.iter().map(String::as_str));
    }
    let names = git.bytes(&args);
    let mut apps: BTreeMap<PathBuf, (usize, Vec<String>)> = BTreeMap::new();
    for name in names.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let Ok(rel) = std::str::from_utf8(name) else {
            continue;
        };
        let wanted = rel
            .rsplit_once('.')
            .is_some_and(|(_, ext)| EXTENSIONS.contains(&ext));
        if !wanted {
            continue;
        }
        if let Some((dir, tool)) = app_of(top, rel) {
            let inside = Path::new(rel).strip_prefix(dir.strip_prefix(top).unwrap());
            let file = inside.unwrap_or(Path::new(rel)).display().to_string();
            apps.entry(dir).or_insert((tool, Vec::new())).1.push(file);
        }
    }
    let mut failed = false;
    for (dir, (tool, files)) in &apps {
        failed |= lint(dir, LINTERS[*tool], files);
    }
    if failed { exit::FAILED } else { exit::OK }
}

/// The folder of the nearest `node_modules/.bin` linter above `rel` and the
/// index of the linter in `LINTERS`.
fn app_of(top: &Path, rel: &str) -> Option<(PathBuf, usize)> {
    let mut dir = top.join(rel);
    while dir.pop() && dir.starts_with(top) {
        let bin = dir.join("node_modules/.bin");
        if let Some(i) = LINTERS
            .iter()
            .position(|(name, _)| bin.join(name).is_file())
        {
            return Some((dir, i));
        }
    }
    None
}

/// Run one linter over `files` from `dir`. True when it exits non-zero.
fn lint(dir: &Path, (name, lead): (&str, &[&str]), files: &[String]) -> bool {
    let out = Command::new(format!("node_modules/.bin/{name}"))
        .args(lead)
        .args(files)
        .current_dir(dir)
        .output();
    let out = match out {
        Ok(out) => out,
        Err(e) => {
            warn(format!(
                "hygiene: cannot run {name} in {}: {e}",
                dir.display()
            ));
            return false;
        }
    };
    if out.status.success() {
        return false;
    }
    print!("{}", String::from_utf8_lossy(&out.stdout));
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    // Each of the three exits 1 on lint errors; eslint exits 2 on a config
    // it cannot read, a broken install that must not block a commit.
    if out.status.code() != Some(1) {
        warn(format!(
            "hygiene: {name} could not lint in {}; not checked",
            dir.display()
        ));
        return false;
    }
    warn(format!(
        "hygiene: {name} found errors in staged files ({})",
        dir.display()
    ));
    true
}
