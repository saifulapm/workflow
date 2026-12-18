//! A mem line that names a commit the repo does not hold sends the next
//! reader, a reviewer or a fresh orchestrator, looking for work that never
//! landed (lesson 2026-12-02). The guard asks git for each sha in a
//! `mem log`, a `mem decide` and a `mem finding close --by` before mem
//! stores it.

use std::path::Path;
use std::process::{Command, Stdio};

use super::Call;
use super::cd::resolve;
use super::mem_text::{VALUED, cat_path};
use crate::shell::{argv, program_name};

pub fn refusal(call: &Call) -> Option<String> {
    for command in call.commands {
        let argv = argv(&command.words);
        if argv.first().map(|w| program_name(w)) != Some("mem") {
            continue;
        }
        for word in texts(argv) {
            let text = match cat_path(word) {
                Some(file) => std::fs::read_to_string(resolve(call.cwd, file)).unwrap_or_default(),
                None => word.to_string(),
            };
            if let Some(sha) = shas(&text).find(|sha| missing(call.cwd, sha)) {
                return Some(format!(
                    "workflow guard refused this on purpose: {sha} is not a commit here, and a mem line must name only commits the repo holds.\n\
                     Name a commit of this repo, or write another repo's as <name>@{sha}."
                ));
            }
        }
    }
    None
}

/// The words of `mem log` and `mem decide` after their subcommand, and the
/// value of `mem finding close --by`; none for any other mem command.
fn texts(argv: &[String]) -> Vec<&str> {
    let mut positional = Vec::new();
    let mut words = argv.iter().enumerate().skip(1);
    while let Some((at, word)) = words.next() {
        if VALUED.contains(&word.as_str()) {
            words.next();
        } else if !word.starts_with('-') {
            positional.push((at, word.as_str()));
        }
    }
    match positional.as_slice() {
        [(at, "log" | "decide"), ..] => argv[at + 1..].iter().map(String::as_str).collect(),
        [(_, "finding"), (at, "close"), ..] => {
            let mut words = argv[at + 1..].iter();
            let mut by = Vec::new();
            while let Some(word) = words.next() {
                if word == "--by" {
                    by.extend(words.next().map(String::as_str));
                } else if let Some(value) = word.strip_prefix("--by=") {
                    by.push(value);
                }
            }
            by
        }
        _ => Vec::new(),
    }
}

/// Each word of `text` that is a sha: 7 to 40 lowercase hex characters with
/// a letter among them. A word runs between any characters but letters,
/// digits, `-`, `_`, `@` and `#`, so `worktree-agent-<hex>`, a uuid,
/// another repo's `<name>@<sha>` and a colour `#ffffff80` are no shas, and
/// neither is a mem id, which is upper case.
fn shas(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || "-_@#".contains(c)))
        .filter(|word| {
            (7..=40).contains(&word.len())
                && word.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                && word.bytes().any(|b| b.is_ascii_alphabetic())
        })
}

/// Whether git in `cwd` says `sha` names no commit. No repo, no git or any
/// other failure is not a missing commit.
fn missing(cwd: &Path, sha: &str) -> bool {
    Command::new("git")
        .args(["rev-parse", "-q", "--verify", &format!("{sha}^{{commit}}")])
        .current_dir(cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.code() == Some(1))
}
