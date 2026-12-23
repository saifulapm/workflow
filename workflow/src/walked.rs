//! The walk line `workflow land` reads before it rebases: a milestone lands
//! only on code its walk saw. A passing walk ends with `walked <milestone> at
//! <sha>`, and a milestone with nothing to open logs `no walk: <why>`. A
//! change after the walk that only test files carry lands, and so does one a
//! `tests-only after <sha>: <why>` line lets through. A refusal is the
//! orchestrator's to clear, never a question to Saiful.

use crate::gitcmd::Git;
use crate::memcli::{self, LogLine};

/// A milestone's newest walk line.
#[derive(Debug, PartialEq)]
pub enum Walk {
    None,
    NoWalk,
    At(String),
}

/// Ok when `slug` may land from HEAD, Err with the reason it may not, None
/// when mem cannot list `project`'s log. `trunk` is the ref the milestone
/// lands on, as origin last had it, and `start` the ref the milestone's own
/// commits are not on yet: the trunk, or main once a landing that asked has
/// put them on an app's trunk already.
pub fn check(
    git: &Git,
    project: &str,
    slug: &str,
    trunk: &str,
    start: &str,
) -> Option<Result<(), String>> {
    let lines = memcli::log_lines(project)?;
    Some(check_in(git, &lines, slug, trunk, start, false))
}

/// [`check`] on log lines already read. For a milestone that lands with
/// `others`, a `no walk:` line, and what a `tests-only after` line says after
/// its sha, count only when they start with its name.
pub fn check_in(
    git: &Git,
    lines: &[LogLine],
    slug: &str,
    trunk: &str,
    start: &str,
    others: bool,
) -> Result<(), String> {
    let name = if others { slug } else { "" };
    let why = match others {
        true => format!("{slug} <why>"),
        false => "<why>".to_string(),
    };
    let sha = match newest(lines, slug, name, first_commit(git, start)) {
        Walk::None => {
            return Err(format!(
                "no walk line for {slug}; walk it, or log 'no walk: {why}'"
            ));
        }
        Walk::NoWalk => return Ok(()),
        Walk::At(sha) => sha,
    };
    let Some(walked) = commit(git, &sha) else {
        return Err(format!(
            "the walk at {sha} names no commit here; walk {slug} again"
        ));
    };
    let files = unreviewed(git, lines, &walked, trunk, name);
    if files.is_empty() {
        return Ok(());
    }
    let they = touches(&files);
    Err(format!(
        "{} changed after the walk at {sha}; re-walk the steps {they}, or log 'tests-only after {sha}: {why}'",
        files.join(", ")
    ))
}

/// The files changed after `reviewed` that count: not tests, not the outbox,
/// and none that a `tests-only after` line naming `reviewed` cleared. Such a
/// line clears only commits authored at or before its own time, to the
/// second, so a later commit makes its files stale again. With `name`, the
/// milestone that lands with others, only a line for it clears any, and what
/// left the branch since counts too.
fn unreviewed(
    git: &Git,
    lines: &[LogLine],
    reviewed: &str,
    trunk: &str,
    name: &str,
) -> Vec<String> {
    let cleared_until = lines
        .iter()
        .filter_map(|line| {
            let (sha, why) = line
                .title
                .strip_prefix("tests-only after ")?
                .split_once(':')?;
            if !is_for(why, name) || commit(git, sha.trim()).as_deref() != Some(reviewed) {
                return None;
            }
            memcli::ulid_time(&line.id).map(|at| at.as_second())
        })
        .max();
    changed_after(git, reviewed, trunk, !name.is_empty())
        .into_iter()
        .filter(|(file, at)| {
            file != memcli::OUTBOX_FILE
                && !is_test_file(file)
                && cleared_until.is_none_or(|until| *at > until)
        })
        .map(|(file, _)| file)
        .collect()
}

/// Whether the reason a line gives is for the milestone `name`, which it then
/// starts with. Any is when there is only one, and `name` is empty.
fn is_for(why: &str, name: &str) -> bool {
    name.is_empty() || why.split_whitespace().next() == Some(name)
}

fn touches(files: &[String]) -> &'static str {
    if files.len() == 1 {
        "it touches"
    } else {
        "they touch"
    }
}

/// The shas `tests-only after <sha>: <why>` lines name.
pub fn tests_only(lines: &[LogLine]) -> Vec<&str> {
    lines
        .iter()
        .filter_map(|line| {
            line.title
                .strip_prefix("tests-only after ")?
                .split_once(':')
        })
        .map(|(sha, _)| sha.trim())
        .collect()
}

/// A path segment `test` or `tests`, or a name holding `.test.` or `.spec.`.
pub fn is_test_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.split('/').any(|s| s == "test" || s == "tests")
        || name.contains(".test.")
        || name.contains(".spec.")
}

/// The full sha of the commit `sha` names, None when it names none here.
fn commit(git: &Git, sha: &str) -> Option<String> {
    git.out(&["rev-parse", "-q", "--verify", &format!("{sha}^{{commit}}")])
}

/// The files HEAD's own commits, those not on `trunk`, change after
/// `walked`, sorted, each with the author time of the newest commit that
/// changed it: the commits of walked..HEAD. On a second call of land,
/// after its first rebased and pushed the branch, `walked` is on the branch
/// no more, and its commits are found again by patch: HEAD's commits whose
/// patch is not one of `walked`'s own. Merges bring no file in, and a rename
/// names the path it left too. With `dropped`, the commits of `walked` that
/// HEAD has no more count too, as those of a milestone taken off a group's
/// branch do.
fn changed_after(git: &Git, walked: &str, trunk: &str, dropped: bool) -> Vec<(String, i64)> {
    let after: Vec<String> = if git.quiet(&["merge-base", "--is-ancestor", walked, "HEAD"]) {
        git.out(&[
            "log",
            "--no-merges",
            "--format=%H",
            &format!("{walked}..HEAD"),
            "--not",
            trunk,
        ])
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
    } else {
        let seen = patches(git, walked, trunk);
        let here = patches(git, "HEAD", trunk);
        let lacks = |of: &[(String, String)], patch| !of.iter().any(|(p, _)| p == patch);
        let new = here.iter().filter(|(patch, _)| lacks(&seen, patch));
        let gone = seen
            .iter()
            .filter(|(patch, _)| dropped && lacks(&here, patch));
        new.chain(gone).map(|(_, commit)| commit.clone()).collect()
    };
    if after.is_empty() {
        return Vec::new();
    }
    // Each commit prints a \x01 line with its author time, then its files.
    let mut args = vec!["show", "--no-renames", "--name-only", "--format=%x01%at"];
    args.extend(after.iter().map(String::as_str));
    let shown = git.out(&args).unwrap_or_default();
    let mut newest: Vec<(String, i64)> = Vec::new();
    let mut at = 0;
    for line in shown.lines().filter(|line| !line.is_empty()) {
        if let Some(time) = line.strip_prefix('\x01') {
            at = time.parse().unwrap_or(0);
        } else if let Some(entry) = newest.iter_mut().find(|(file, _)| file == line) {
            entry.1 = entry.1.max(at);
        } else {
            newest.push((line.to_string(), at));
        }
    }
    newest.sort();
    newest
}

/// Each commit of `tip` not on `trunk`, merges left out, as its patch id and
/// its sha. The patch has no context lines, so a rebase over a trunk that
/// edited lines next to a change keeps its id.
pub fn patches(git: &Git, tip: &str, trunk: &str) -> Vec<(String, String)> {
    let log = git.bytes(&[
        "log",
        "-p",
        "-U0",
        "--no-merges",
        "--no-renames",
        "--no-ext-diff",
        "--no-color",
        tip,
        "--not",
        trunk,
    ]);
    git.feed(&["patch-id", "--stable"], &log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(patch, commit)| (patch.to_string(), commit.to_string()))
        .collect()
}

/// The milestone's newest walk line in `lines`, newest first. A `no walk:`
/// line names no milestone, so it counts only once logged at or after
/// `since`, the milestone's first commit: an earlier milestone's never lands
/// this one. Nor does one whose first word is not `name`, when that is set.
pub fn newest(lines: &[LogLine], slug: &str, name: &str, since: Option<jiff::Timestamp>) -> Walk {
    let walked = format!("walked {slug} at ");
    for line in lines {
        if let Some(rest) = line.title.strip_prefix(&walked)
            && let Some(sha) = rest.split_whitespace().next()
        {
            return Walk::At(sha.to_string());
        }
        if let Some(why) = line.title.strip_prefix("no walk:")
            && is_for(why, name)
            && since.is_none_or(|since| memcli::ulid_time(&line.id).is_some_and(|at| at >= since))
        {
            return Walk::NoWalk;
        }
    }
    Walk::None
}

/// When the branch's oldest commit not on `trunk` was authored, to the
/// second: the milestone's start. None when it has no such commit.
fn first_commit(git: &Git, trunk: &str) -> Option<jiff::Timestamp> {
    git.out(&["log", "--format=%at", &format!("{trunk}..HEAD")])?
        .lines()
        .filter_map(|s| s.parse::<i64>().ok())
        .min()
        .and_then(|s| jiff::Timestamp::from_second(s).ok())
}

#[cfg(test)]
mod tests {
    use super::is_test_file;

    #[test]
    fn a_test_file_is_named_by_a_segment_or_its_name() {
        for path in [
            "tests/app.rs",
            "test/a.py",
            "apps/web/tests/e2e/x.ts",
            "src/a.test.ts",
            "web/b.spec.ts",
        ] {
            assert!(is_test_file(path), "{path}");
        }
        for path in [
            "src/app.rs",
            "contest/a.rs",
            "src/latest.rs",
            "src/tests.rs",
            "src/test_helpers/x.rs",
            "src/spec.ts",
        ] {
            assert!(!is_test_file(path), "{path}");
        }
    }
}
