//! A commit whose subject is too long passes the pre-commit hook and is
//! refused only by the message lint after it: palmshop m52's green
//! 25-minute gate was thrown away for an 82-character subject. The guard
//! measures the subject before any hook runs.

use std::path::Path;

use super::Call;
use super::cd::resolve;
use super::suite::git_call;
use crate::hygiene::SUBJECT_MAX;
use crate::shell::{argv, program_name};

pub fn refusal(call: &Call) -> Option<String> {
    for command in call.commands {
        let argv = argv(&command.words);
        if argv.first().map(|w| program_name(w)) != Some("git") {
            continue;
        }
        let Some(("commit", at)) = git_call(call.cwd, argv) else {
            continue;
        };
        let after = argv
            .iter()
            .position(|w| w == "commit")
            .map_or(argv.len(), |at| at + 1);
        let Some(subject) = subject(&argv[after..], &at, command.heredoc.as_deref()) else {
            continue;
        };
        let count = subject.chars().count();
        if count > SUBJECT_MAX {
            return Some(format!(
                "workflow guard refused this on purpose: this commit's subject has {count} characters, {SUBJECT_MAX} at most, and the hook runs before the message is read.\n\
                 Shorten its first line to {SUBJECT_MAX} characters or fewer, then commit."
            ));
        }
    }
    None
}

/// The first line of the message `args`, a commit's words after `commit`,
/// give with their first `-m` or `-F`: `-F -` reads `stdin`, a heredoc's
/// body. None when they give none, or one the guard cannot read.
fn subject(args: &[String], at: &Path, stdin: Option<&str>) -> Option<String> {
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word == "--" {
            break;
        }
        let (flag, value) = if let Some(value) = word.strip_prefix("--message=") {
            ('m', Some(value.to_string()))
        } else if let Some(value) = word.strip_prefix("--file=") {
            ('F', Some(value.to_string()))
        } else if word == "--message" {
            ('m', words.next().cloned())
        } else if word == "--file" {
            ('F', words.next().cloned())
        } else if let Some(cluster) = word.strip_prefix('-').filter(|c| !c.starts_with('-')) {
            // The short options that take a value end the cluster: the rest
            // of it is the value, or the next word is.
            let Some((at, flag)) = cluster.char_indices().find(|(_, c)| "mFcCt".contains(*c))
            else {
                continue;
            };
            let rest = &cluster[at + 1..];
            let value = if rest.is_empty() {
                words.next().cloned()
            } else {
                Some(rest.to_string())
            };
            (flag, value)
        } else {
            continue;
        };
        let text = match flag {
            'm' => value?,
            'F' => match value?.as_str() {
                "-" => stdin?.to_string(),
                file => std::fs::read_to_string(resolve(at, file)).ok()?,
            },
            // -c, -C and -t take a commit or a template, not the message.
            _ => continue,
        };
        return Some(first_line(&text).to_string());
    }
    None
}

/// The subject of a message: its first line that is not blank, which git
/// keeps after it strips the blank ones before it. A `"$(cat <<'EOF'`
/// message's subject is the heredoc's first line.
fn first_line(text: &str) -> &str {
    let mut lines = text.lines().skip_while(|line| line.trim().is_empty());
    let first = lines.next().unwrap_or_default();
    if first.starts_with("$(cat <<") {
        lines.next().unwrap_or_default()
    } else {
        first
    }
}
