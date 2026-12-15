//! `workflow check`: the standing milestone checks-next, which builds the
//! Checks workflow's lessons name. Each orchestrator that writes a workflow
//! Check adds it here; the one that adds the fifth starts the milestone.

use std::fs::File;
use std::path::PathBuf;

use crate::{exit, memcli, paths, warn};

/// The project whose lessons and roadmap hold the Checks.
const PROJECT: &str = "workflow";
/// The standing milestone, a roadmap line and a stored plan.
pub const SLUG: &str = "checks-next";
/// How many Checks start it, and the most it holds.
pub const FULL: usize = 5;

/// What an empty checks-next starts from: the plan the orchestrator reads.
const HEAD: &str = "# plan: checks-next

Goal: each workflow Check below goes red on the mistake its lesson names, and its lesson then reads `Check: enforced by <path>`.
Show: for each Check, the test, lint or hook named in its section refuses the old mistake and passes the fix.

## Behaviours
";

/// `workflow check add <heading>`: append the Check of the lesson under that
/// heading on workflow's lessons page to checks-next.
pub fn cmd_check_add(heading: &str) -> i32 {
    let heading = heading.trim().trim_start_matches("## ").trim();
    // Two orchestrators adding at once each read the plan, then write it
    // back: without the lock the later write drops the earlier Check.
    let _lock = match lock() {
        Ok(file) => file,
        Err(e) => {
            warn(format!("check add: cannot take the checks-next lock: {e}"));
            return exit::FAILED;
        }
    };
    let Some(lessons) = memcli::wiki(PROJECT, "lessons") else {
        warn("check add: mem cannot read workflow's lessons page");
        return exit::FAILED;
    };
    let Some(check) = unenforced_check(&lessons, heading) else {
        warn(format!(
            "check add: no unenforced Check with that heading on workflow's lessons page: {heading}"
        ));
        return exit::USAGE;
    };
    let plan = match memcli::stored_plan(PROJECT, SLUG) {
        Ok(plan) => plan.unwrap_or_else(|| HEAD.to_string()),
        Err(e) => {
            warn(format!("check add: mem cannot read the plan {SLUG}: {e}"));
            return exit::FAILED;
        }
    };
    let held = behaviours(&plan);
    if held.contains(&heading) {
        println!("already in {SLUG}");
        return exit::OK;
    }
    if held.len() >= FULL {
        warn(format!("check add: {SLUG} is full ({FULL}); it runs first"));
        return exit::USAGE;
    }
    let n = held.len() + 1;
    let mut text = plan.clone();
    append(&mut text, n, heading, check);
    store(&text, n, "check add")
}

/// `workflow check refill`: a landed checks-next opens again, its plan the
/// oldest unenforced Checks left on the lessons page, at most 5. Its
/// orchestrator runs it after the tick, once the Checks it built read
/// `Check: enforced by`.
pub fn cmd_check_refill() -> i32 {
    let _lock = match lock() {
        Ok(file) => file,
        Err(e) => {
            warn(format!(
                "check refill: cannot take the checks-next lock: {e}"
            ));
            return exit::FAILED;
        }
    };
    let Some(roadmap) = memcli::roadmap(PROJECT) else {
        warn("check refill: mem cannot read workflow's roadmap");
        return exit::FAILED;
    };
    let line = roadmap.lines().find_map(|line| {
        let (done, rest) = match line.strip_prefix("- [ ] ") {
            Some(rest) => (false, rest),
            None => (true, line.strip_prefix("- [x] ")?),
        };
        (rest.split_whitespace().next() == Some(SLUG)).then_some(done)
    });
    match line {
        None => {
            warn(format!(
                "check refill: no {SLUG} line on workflow's roadmap"
            ));
            return exit::USAGE;
        }
        Some(false) => {
            warn(format!(
                "check refill: {SLUG} has not landed; tick it first, then refill"
            ));
            return exit::USAGE;
        }
        Some(true) => {}
    }
    let Some(lessons) = memcli::wiki(PROJECT, "lessons") else {
        warn("check refill: mem cannot read workflow's lessons page");
        return exit::FAILED;
    };
    // The page runs newest first, so the oldest are at its end.
    let checks = unenforced(&lessons);
    let mut text = HEAD.to_string();
    let oldest = checks.iter().rev().take(FULL);
    let n = oldest.len();
    for (i, (heading, check)) in oldest.enumerate() {
        append(&mut text, i + 1, heading, check);
    }
    // The new plan goes in before the line opens: an open line over the old
    // plan, whose Checks are built, reads as full and would start again.
    if let Err(e) = memcli::set_stored_plan(PROJECT, SLUG, &text) {
        warn(format!("check refill: mem refused the plan {SLUG}: {e}"));
        return exit::FAILED;
    }
    if !memcli::untick_milestone(PROJECT, SLUG) {
        warn(format!(
            "check refill: the plan {SLUG} is stored, but mem would not open its line again"
        ));
        return exit::FAILED;
    }
    said(n);
    exit::OK
}

/// `plan` with the behaviour `n`, a lesson's Check, after its last line.
fn append(plan: &mut String, n: usize, heading: &str, check: &str) {
    let kept = plan.trim_end().len();
    plan.truncate(kept);
    plan.push_str(&format!("\n\n### {n}. {heading}\n{check}\nAfter: none\n"));
}

/// Store checks-next's plan, holding `n` Checks, and say so; at 5 name the
/// line that starts it.
fn store(text: &str, n: usize, verb: &str) -> i32 {
    if let Err(e) = memcli::set_stored_plan(PROJECT, SLUG, text) {
        warn(format!("{verb}: mem refused the plan {SLUG}: {e}"));
        return exit::FAILED;
    }
    said(n);
    exit::OK
}

/// How many Checks checks-next holds; at 5, the line that starts it.
fn said(n: usize) {
    println!("{SLUG} holds {n}");
    if n == FULL {
        println!("run: workflow go {PROJECT} --milestone {SLUG}");
    }
}

/// How many Checks `project`'s checks-next holds: 0 with no stored plan,
/// `Err` when mem cannot say.
pub fn held(project: &str) -> Result<usize, String> {
    let plan = memcli::stored_plan(project, SLUG)?;
    Ok(plan.as_deref().map_or(0, |plan| behaviours(plan).len()))
}

/// The `Check: unenforced` line of the lesson under `## <heading>`, or None
/// when the page has no such lesson or its Check is enforced already.
fn unenforced_check<'a>(lessons: &'a str, heading: &str) -> Option<&'a str> {
    unenforced(lessons)
        .into_iter()
        .find(|(h, _)| *h == heading)
        .map(|(_, check)| check)
}

/// Each lesson whose Check is unenforced, as its heading and that Check
/// line, in the page's order.
fn unenforced(lessons: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut heading = None;
    for line in lessons.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            heading = Some(rest.trim());
        } else if line.starts_with("Check: unenforced")
            && let Some(h) = heading.take()
        {
            found.push((h, line));
        }
    }
    found
}

/// The headings a plan's behaviours carry, each `### <n>. <heading>`.
pub fn behaviours(plan: &str) -> Vec<&str> {
    plan.lines()
        .filter_map(|line| line.strip_prefix("### "))
        .map(|rest| match rest.split_once(". ") {
            Some((n, heading)) if n.chars().all(|c| c.is_ascii_digit()) => heading.trim(),
            _ => rest.trim(),
        })
        .collect()
}

/// The machine-wide lock every `check add` holds while it reads and writes
/// the plan, released when the file closes.
fn lock() -> std::io::Result<File> {
    let dir = match std::env::var_os("XDG_STATE_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => paths::home()
            .ok_or_else(|| std::io::Error::other("HOME is not set"))?
            .join(".local/state"),
    }
    .join("workflow");
    std::fs::create_dir_all(&dir)?;
    let file = File::create(dir.join("checks-next.lock"))?;
    file.lock()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_behaviour_heading_loses_its_number() {
        let plan = "# plan: checks-next\n\n### 1. 2026-12-14: one. two\n### 2. b\n#### not\n";
        assert_eq!(behaviours(plan), ["2026-12-14: one. two", "b"]);
    }

    #[test]
    fn the_check_comes_from_its_own_lesson_only() {
        let page = "## a\nJudgement: x\n\n## b\nCheck: unenforced, so b\n";
        assert_eq!(unenforced_check(page, "a"), None);
        assert_eq!(unenforced_check(page, "b"), Some("Check: unenforced, so b"));
    }
}
