//! A subagent's command that reads a folder of Saiful's keys. studio m13's
//! walker proved that a pull copies any file by pulling his real SSH key
//! into its temp folder (lesson 2026-11-29). A public key, and a program
//! that uses a key or looks at its name without printing it, pass.

use super::Call;
use crate::paths;
use crate::shell::{self, Simple, argv, handed_line, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: a subagent never reads ~/.ssh, ~/.gnupg or ~/.password-store, whose secrets would leave the folder that guards them.\n\
Prove a file read with a file you make yourself under your scratchpad.";

const FOLDERS: &[&str] = &[".ssh", ".gnupg", ".password-store"];

/// Programs that use a key, or show a file's name and not its content.
const NO_READ: &[&str] = &[
    "ssh",
    "ssh-add",
    "ssh-keygen",
    "ls",
    "stat",
    "test",
    "[",
    "[[",
];

pub fn refusal(call: &Call) -> Option<&'static str> {
    call.agent?;
    let home = paths::home()?;
    reads_keys(call.commands, &home.to_string_lossy()).then_some(REFUSAL)
}

fn reads_keys(commands: &[Simple], home: &str) -> bool {
    commands.iter().any(|command| {
        let argv = argv(&command.words);
        if let Some(line) = handed_line(argv).and_then(shell::commands) {
            return reads_keys(&line, home);
        }
        let reads = argv
            .first()
            .is_none_or(|w| !NO_READ.contains(&program_name(w)));
        reads && command.words.iter().any(|w| in_key_folder(w, home))
    })
}

/// Whether `word` holds a path in a key folder: under the home folder in any
/// spelling, also after a prefix such as `<`, `@` or `file://`, or relative,
/// as after a `cd ~`. A word with a space in it is text.
fn in_key_folder(word: &str, home: &str) -> bool {
    if word.contains(char::is_whitespace) || word.ends_with(".pub") {
        return false;
    }
    let path = word
        .replace("${HOME}", home)
        .replace("$HOME", home)
        .replace("~/", &format!("{home}/"));
    let under = |text: &str, folder: &str| {
        text.strip_prefix(folder)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    FOLDERS.iter().any(|folder| {
        let full = format!("{home}/{folder}");
        under(&path, folder)
            || path
                .match_indices(&full)
                .any(|(at, _)| under(&path[at..], &full))
    })
}
