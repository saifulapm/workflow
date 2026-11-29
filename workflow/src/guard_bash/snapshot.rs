//! Rule for reading a playwright-cli page snapshot into the transcript. A
//! snapshot lists every textbox value, so a settings page holds its client
//! secret in it (one grep on a saved snapshot printed a secret that then had
//! to be rotated). The read is safe only through `workflow mask`.

use super::Call;
use crate::shell::{Simple, argv, program_name, subcommand};

const SNAPSHOT_READ: &str = "workflow guard refused this on purpose: a page snapshot holds textbox values, a secret too, and this prints it.\n\
Pipe it through workflow mask, or read the page with run-code returning labels or lengths only.";

const READERS: [&str; 11] = [
    "cat", "grep", "rg", "sed", "head", "tail", "less", "more", "bat", "awk", "jq",
];

pub fn refusal(call: &Call) -> Option<&'static str> {
    let unmasked = call
        .commands
        .iter()
        .enumerate()
        .any(|(i, command)| prints_snapshot(command) && !piped_to_mask(&call.commands[i..]));
    unmasked.then_some(SNAPSHOT_READ)
}

/// A `playwright-cli snapshot` or `find` (which prints snapshot nodes)
/// whose output is neither saved by `--filename` nor redirected to a file,
/// or a reader given a snapshot file or the `.playwright-cli` folder.
fn prints_snapshot(command: &Simple) -> bool {
    let argv = argv(&command.words);
    let Some(program) = argv.first().map(|w| program_name(w)) else {
        return false;
    };
    if program == "playwright-cli" {
        return matches!(subcommand(argv), Some("snapshot" | "find"))
            && !argv
                .iter()
                .any(|w| w == "--filename" || w.starts_with("--filename=") || to_a_file(w));
    }
    READERS.contains(&program)
        && !counts_or_names_only(program, argv)
        && argv.iter().skip(1).any(|w| is_snapshot_path(w))
}

/// A grep or rg that prints only a count or the matching files' names.
fn counts_or_names_only(program: &str, argv: &[String]) -> bool {
    matches!(program, "grep" | "rg")
        && argv.iter().skip(1).any(|w| {
            matches!(
                w.as_str(),
                "--count" | "--files-with-matches" | "--files-without-match"
            ) || (w.starts_with('-')
                && !w.starts_with("--")
                && w[1..].chars().all(|c| c.is_ascii_alphabetic())
                && w[1..].contains(['c', 'l', 'L']))
        })
}

/// A redirection of stdout to a file: `>`, `>>` or `>file`, not `>&2`.
fn to_a_file(word: &str) -> bool {
    let word = word.strip_prefix('1').unwrap_or(word);
    word.starts_with('>') && !word.starts_with(">&")
}

/// The `.playwright-cli` folder or anything in it but a console log, a yml
/// or yaml file whose name says snapshot, or one named as playwright-cli
/// names its snapshots, `page-<time>.yml`.
fn is_snapshot_path(word: &str) -> bool {
    let name = word.rsplit('/').next().unwrap_or(word);
    if word.starts_with('-') || (name.starts_with("console-") && name.ends_with(".log")) {
        return false;
    }
    if word.split('/').any(|part| part == ".playwright-cli") {
        return true;
    }
    if !(word.ends_with(".yml") || word.ends_with(".yaml")) {
        return false;
    }
    name.contains("snapshot") || name.starts_with("page-")
}

/// Whether the pipe that starts at `pipeline[0]` ends in or passes through
/// `workflow mask`.
fn piped_to_mask(pipeline: &[Simple]) -> bool {
    pipeline
        .iter()
        .take_while(|c| c.then == crate::shell::Op::Pipe)
        .zip(&pipeline[1..])
        .any(|(_, next)| {
            let argv = argv(&next.words);
            argv.first().map(|w| program_name(w)) == Some("workflow")
                && subcommand(argv) == Some("mask")
        })
}
