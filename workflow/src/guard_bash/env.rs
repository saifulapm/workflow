//! A command that lists the whole environment. d1's dogfooder ran `export
//! -n` by mistake and its transcript took the messaging token and the
//! Google client secret. One variable by name passes.

use super::Call;
use crate::shell::{is_assignment, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: a listing of the whole environment puts every secret in it into the transcript.\n\
Print one variable with printenv <NAME>, or test it with [ -n \"$NAME\" ].";

pub fn refusal(call: &Call) -> Option<&'static str> {
    call.commands
        .iter()
        .any(|command| lists_environment(&command.words))
        .then_some(REFUSAL)
}

/// Whether `words` list every variable: `env`, `printenv` or `export` with
/// no name, `set` with no word at all, `declare` or `typeset` with no name.
/// `env` and the wrappers before it are read past to the command they run.
fn lists_environment(words: &[String]) -> bool {
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let rest = &words[at + 1..];
        let names = || rest.iter().any(|w| !w.starts_with('-'));
        match program_name(word) {
            _ if is_assignment(word)
                || matches!(word.as_str(), "!" | "{" | "if" | "then" | "do") =>
            {
                at += 1
            }
            "env" => {
                let skip = env_options(rest);
                if rest[skip..].iter().all(|w| is_assignment(w)) {
                    return true;
                }
                at += 1 + skip;
            }
            "sudo" | "nohup" | "time" | "nice" | "exec" => {
                at += 1 + rest.iter().take_while(|w| w.starts_with('-')).count()
            }
            "timeout" => {
                let flags = rest.iter().take_while(|w| w.starts_with('-')).count();
                at += 2 + flags;
            }
            "printenv" | "export" | "declare" | "typeset" => return !names(),
            "set" => return rest.is_empty(),
            _ => return false,
        }
    }
    false
}

/// How many of `rest`'s first words are env's options, the values of
/// `-u` and `-C` among them.
fn env_options(rest: &[String]) -> usize {
    let mut n = 0;
    while let Some(word) = rest.get(n) {
        if !word.starts_with('-') || word == "-" {
            break;
        }
        n += if matches!(word.as_str(), "-u" | "--unset" | "-C" | "--chdir") {
            2
        } else {
            1
        };
    }
    n.min(rest.len())
}
