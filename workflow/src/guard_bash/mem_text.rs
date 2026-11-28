//! A mem text in double quotes that holds a backtick or `$(`: bash runs the
//! command in it before mem stores the text (lareys-trendsi m59: a handoff
//! named a deploy in backticks, and a Worker went live 6 days early).

use super::Call;
use crate::shell::{argv, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: bash runs a backtick or $( ) in a double-quoted mem text before mem stores it.\n\
Write the text to a file with a quoted heredoc (<<'EOF') and pass \"$(cat file)\".";

/// The flags of mem and of `mem log` that take a value as the next word.
const VALUED: &[&str] = &[
    "--project",
    "--scope",
    "--limit",
    "--since",
    "--kind",
    "--type",
];

pub fn refusal(call: &Call) -> Option<&'static str> {
    call.commands
        .iter()
        .any(|command| {
            let argv = argv(&command.words);
            let expands = &command.expands[command.words.len() - argv.len()..];
            argv.first().is_some_and(|w| program_name(w) == "mem")
                && writes(argv)
                && argv
                    .iter()
                    .zip(expands)
                    .any(|(word, &expands)| expands && !is_cat(word))
        })
        .then_some(REFUSAL)
}

/// A mem command that stores text. `mem log` with no text lists entries,
/// and `mem handoff` or `mem brief` without `--set` prints one.
fn writes(argv: &[String]) -> bool {
    let mut words = argv[1..].iter().map(String::as_str);
    let mut positional = Vec::new();
    while let Some(word) = words.next() {
        if VALUED.contains(&word) {
            words.next();
        } else if !word.starts_with('-') {
            positional.push(word);
        }
    }
    match positional.first() {
        Some(&("save" | "ask" | "decide" | "idea" | "tell")) => true,
        Some(&("handoff" | "brief")) => {
            argv.iter().any(|w| w == "--set" || w.starts_with("--set="))
        }
        Some(&"log") => positional.len() > 1,
        _ => false,
    }
}

/// `$(cat <file>)`, the one substitution a mem text may hold: it reads a file
/// a quoted heredoc wrote, and runs nothing in it. A `$d` in the path is
/// a variable, which runs nothing either.
fn is_cat(word: &str) -> bool {
    word.strip_prefix("$(cat ")
        .and_then(|rest| rest.strip_suffix(')'))
        .is_some_and(|path| {
            !path.is_empty()
                && !path.contains("$(")
                && !path.contains(|c: char| c.is_whitespace() || "`;|&()<>".contains(c))
        })
}
