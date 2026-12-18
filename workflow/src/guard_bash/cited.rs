//! An orchestrator's cleanup took a walk's cited screenshots: lathe m56's
//! resume ran `rm -rf .../shots-nova .../shots-lyra .../pw-*`, folders the
//! project's verify page names, and the 24 screenshots of the 2026-12-12
//! walk had to be walked again. No `rm` removes a folder the verify page
//! names, or one that holds it; what lies inside one may go.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::Call;
use super::cd::resolve;
use crate::shell::{argv, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: verify names this folder, and a walk's cited evidence lives in it.\n\
Give the next walk round a folder of its own name, and leave this one.";

pub fn refusal(call: &Call) -> Option<&'static str> {
    let targets: Vec<PathBuf> = call
        .commands
        .iter()
        .map(|command| argv(&command.words))
        .filter(|argv| argv.first().is_some_and(|w| program_name(w) == "rm"))
        .flat_map(|argv| argv[1..].iter())
        .filter_map(|word| target(call.cwd, word))
        .collect();
    if targets.is_empty() {
        return None;
    }
    let page = verify_page(call.cwd)?;
    let named = named_paths(&page);
    targets
        .iter()
        .any(|t| named.iter().any(|n| holds(t, n)))
        .then_some(REFUSAL)
}

/// An `rm` operand as a path: `$HOME/` reads as `~/`; an option, or a word
/// with any other variable, is no path this rule can know.
fn target(cwd: &Path, word: &str) -> Option<PathBuf> {
    if word.starts_with('-') {
        return None;
    }
    let word = home_tilde(word);
    (!word.contains('$')).then(|| resolve(cwd, &word))
}

pub(super) fn home_tilde(word: &str) -> String {
    for prefix in ["$HOME", "${HOME}"] {
        if let Some(rest) = word.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("~{rest}");
        }
    }
    word.to_string()
}

/// The project's verify page, read in the folder the call runs in; None
/// when there is none or mem cannot say, and then nothing is refused.
fn verify_page(cwd: &Path) -> Option<String> {
    let out = Command::new(crate::memcli::bin())
        .args(["wiki", "verify"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Each absolute or home path the page names, as `~/`, `$HOME/` or `/`
/// begins it. A path with a placeholder such as `<task>` names no folder.
fn named_paths(page: &str) -> Vec<PathBuf> {
    page.split(|c: char| c.is_whitespace() || "`\"'()[],;|".contains(c))
        .map(|word| word.trim_end_matches(['.', ':']))
        .map(home_tilde)
        .filter(|word| word.starts_with("~/") || word.starts_with('/'))
        .filter(|word| !word.contains(['<', '>', '$', '{', '}', '*', '?']))
        .map(|word| resolve(Path::new("/"), &word))
        .collect()
}

/// Whether removing `target` removes `named`: the same path or a folder
/// above it. A glob target holds what it, or a folder it matches, matches.
fn holds(target: &Path, named: &Path) -> bool {
    let pattern = target.to_string_lossy();
    if !pattern.contains(['*', '?']) {
        return named.starts_with(target);
    }
    named
        .ancestors()
        .any(|a| crate::hygiene::glob(pattern.as_bytes(), a.to_string_lossy().as_bytes()))
}
