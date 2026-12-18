//! A subagent's `rm` deleted folders it did not own: a walker's `rm -rf
//! tmp.??????????` took the orchestrator's scratch folders, `rm -f x/*`
//! after a `cd` did the same, and a cleanup took a walk's cited folder
//! (lessons 2026-12-05, 12-14). A subagent removes only by an exact path,
//! and recursively only under its own scratchpad or Agent worktree.

use std::path::Path;

use super::Call;
use super::cd::{resolve, worktree};
use super::cited::home_tilde;
use crate::shell::{argv, program_name};

const GLOB: &str = "workflow guard refused this on purpose: a subagent removes only its own folder by its exact path, never a glob.\n\
Run rm -rf <its folder>, spelled out in full.";

const NOT_OWN: &str = "workflow guard refused this on purpose: a subagent removes only folders under its own scratchpad or worktree.\n\
Leave this one to the orchestrator; make yours under your scratchpad and remove it by its path, spelled out.";

pub fn refusal(call: &Call) -> Option<&'static str> {
    call.agent?;
    let rms: Vec<&[String]> = call
        .commands
        .iter()
        .map(|command| argv(&command.words))
        .filter(|argv| argv.first().is_some_and(|w| program_name(w) == "rm"))
        .collect();
    if rms
        .iter()
        .any(|argv| argv[1..].iter().any(|w| !w.starts_with('-') && has_glob(w)))
    {
        return Some(GLOB);
    }
    rms.iter()
        .filter(|argv| recursive(argv))
        .flat_map(|argv| argv[1..].iter().filter(|w| !w.starts_with('-')))
        .any(|word| !owned(call, word))
        .then_some(NOT_OWN)
}

/// The lexer takes quotes off a word, so a quoted `'a*b'` reads as a glob
/// too. Refusing it is the safe side: the exact path needs no glob char.
fn has_glob(word: &str) -> bool {
    word.contains(['*', '?', '['])
}

/// `-r`, `-R`, `--recursive`, or a short-option cluster holding one.
fn recursive(argv: &[String]) -> bool {
    argv[1..].iter().any(|w| {
        w == "--recursive" || (w.starts_with('-') && !w.starts_with("--") && w.contains(['r', 'R']))
    })
}

/// Whether `word` lies inside the call's scratchpad or the Agent worktree it
/// runs in, never the folder itself: the session's agents share the
/// scratchpad. A word with a variable is no path the guard can place.
fn owned(call: &Call, word: &str) -> bool {
    let word = home_tilde(word);
    if word.contains('$') {
        return false;
    }
    let path = resolve(call.cwd, &word);
    let under = |dir: &Path| path.starts_with(dir) && path != dir;
    call.scratchpad.is_some_and(under) || worktree(call.cwd).is_some_and(|t| under(&t))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::shell::commands;

    fn refused(agent: Option<&str>, line: &str) -> bool {
        let commands = commands(line).unwrap();
        let call = Call {
            commands: &commands,
            cwd: Path::new("/repo"),
            agent,
            scratchpad: Some(Path::new("/pad")),
        };
        refusal(&call).is_some()
    }

    #[test]
    fn a_subagents_rm_of_a_glob_is_refused() {
        for line in [
            "rm -rf tmp.??????????",
            "cd d; rm -f x/*",
            "rm -rf /tmp/claude-1000/x/tmp.*",
            "rm -r build/[ab]",
            "/bin/rm -rf tmp.*",
            "\\rm -rf tmp.*",
        ] {
            assert!(refused(Some("dogfooder"), line), "{line}");
        }
    }

    #[test]
    fn the_sessions_own_agent_may_rm_a_glob() {
        for line in [
            "rm -rf tmp.??????????",
            "cd d; rm -f x/*",
            "rm -r build/[ab]",
        ] {
            assert!(!refused(None, line), "{line}");
        }
    }

    #[test]
    fn a_subagents_rm_of_an_exact_path_and_other_commands_run() {
        for line in [
            "rm -rf /pad/walk1",
            "echo 'rm -rf x*'",
            "git rm --cached x",
            "grep -r 'tmp.*' .",
        ] {
            assert!(!refused(Some("dogfooder"), line), "{line}");
        }
    }
}
