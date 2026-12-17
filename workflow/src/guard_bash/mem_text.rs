//! A mem text that holds a backtick or `$(` in double quotes, bare, or in an
//! unquoted heredoc's body: bash runs the command in it before mem stores
//! the text (lareys-trendsi m59: a handoff
//! named a deploy in backticks, and a Worker went live 6 days early).

use super::Call;
use crate::shell::{argv, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: bash runs a backtick or $( ) in a mem text or an unquoted heredoc before mem stores it.\n\
Write the text to a file with a quoted heredoc (<<'EOF') and pass \"$(cat file)\".";

/// The flags of mem and of `mem log` that take a value as the next word.
pub(super) const VALUED: &[&str] = &[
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
                && writes(argv, command.substitutes)
                && (command.substitutes
                    || argv
                        .iter()
                        .zip(expands)
                        .any(|(word, &expands)| expands && !is_cat(word)))
        })
        .then_some(REFUSAL)
}

/// A mem command that may store text: every subcommand but the ones that
/// store none. `mem log` with no text lists entries, and `wiki`, `plan`,
/// `roadmap`, `handoff` and `brief` print a page unless a flag replaces it.
/// An unquoted substitution that cut `argv` short is one more word.
fn writes(argv: &[String], substitutes: bool) -> bool {
    let mut words = argv[1..]
        .iter()
        .map(String::as_str)
        .chain(substitutes.then_some("$()"));
    let mut positional = Vec::new();
    while let Some(word) = words.next() {
        if VALUED.contains(&word) {
            words.next();
        } else if !word.starts_with('-') {
            positional.push(word);
        }
    }
    let flag = |names: &[&str]| {
        argv.iter().any(|w| {
            let name = w.split_once('=').map_or(w.as_str(), |(name, _)| name);
            names.contains(&name)
        })
    };
    match positional.first() {
        None
        | Some(
            &("context" | "precompact" | "stop-hook" | "search" | "show" | "projects"
            | "questions" | "reindex" | "snapshot" | "sync" | "share" | "doctor" | "prune"),
        ) => false,
        Some(&"log") => positional.len() > 1,
        Some(&("finding" | "evidence" | "project")) => {
            !matches!(positional.get(1), Some(&("list" | "cat" | "current")))
        }
        Some(&("wiki" | "plan" | "roadmap" | "handoff" | "brief")) => flag(&[
            "--set",
            "--set-file",
            "--stdin",
            "--clear",
            "--tick",
            "--rebuild",
        ]),
        _ => true,
    }
}

/// `$(cat <file>)`, the one substitution a mem text may hold: it reads a file
/// a quoted heredoc wrote, and runs nothing in it. A `$d` in the path is
/// a variable, which runs nothing either.
fn is_cat(word: &str) -> bool {
    cat_path(word).is_some()
}

/// The file of a `$(cat <file>)` word, as `is_cat` takes it.
pub(super) fn cat_path(word: &str) -> Option<&str> {
    word.strip_prefix("$(cat ")
        .and_then(|rest| rest.strip_suffix(')'))
        .filter(|path| {
            !path.is_empty()
                && !path.contains("$(")
                && !path.contains(|c: char| c.is_whitespace() || "`;|&()<>".contains(c))
        })
}
