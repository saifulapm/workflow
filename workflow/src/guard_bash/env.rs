//! A command that lists the whole environment. d1's dogfooder ran `export
//! -n` by mistake and its transcript took the messaging token and the
//! Google client secret. One variable by name passes, and so does a listing
//! sent to a file, which the transcript does not take.

use super::Call;
use crate::shell::{self, Simple, argv, handed_line, is_assignment, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: a listing of the whole environment puts every secret in it into the transcript.\n\
Print one variable with printenv <NAME>, or test it with [ -n \"$NAME\" ].";

pub fn refusal(call: &Call) -> Option<&'static str> {
    shows_environment(call.commands).then_some(REFUSAL)
}

fn shows_environment(commands: &[Simple]) -> bool {
    commands.iter().any(|command| {
        let (words, to_file) = past_redirections(&command.words);
        (!to_file && lists_environment(&words))
            || command.words.iter().any(|w| is_environ_file(w))
            || handed_line(argv(&command.words))
                .and_then(shell::commands)
                .is_some_and(|line| shows_environment(&line))
    })
}

/// `words` without their redirections, which are no names, and whether one
/// of them sends stdout to a file.
pub(super) fn past_redirections(words: &[String]) -> (Vec<String>, bool) {
    let mut kept = Vec::new();
    let mut to_file = false;
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let op = word.trim_start_matches(|c: char| c.is_ascii_digit());
        let fd = &word[..word.len() - op.len()];
        let op = op.strip_prefix('&').unwrap_or(op);
        if !op.starts_with(['>', '<']) {
            kept.push(word.clone());
            continue;
        }
        let mut target = op.trim_start_matches(['>', '<']);
        if target.is_empty() {
            target = words.next().map_or("", String::as_str);
        }
        to_file |= op.starts_with('>')
            && matches!(fd, "" | "1")
            && !target.starts_with('&')
            && (!target.starts_with("/dev/") || target == "/dev/null");
    }
    (kept, to_file)
}

/// `/proc/<pid>/environ`, with or without a `<` in front: the environment a
/// process started with.
fn is_environ_file(word: &str) -> bool {
    word.trim_start_matches('<')
        .strip_prefix("/proc/")
        .and_then(|rest| rest.strip_suffix("/environ"))
        .is_some_and(|pid| !pid.contains(char::is_whitespace))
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
