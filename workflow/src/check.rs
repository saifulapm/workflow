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
    let mut text = plan.trim_end().to_string();
    text.push_str(&format!("\n\n### {n}. {heading}\n{check}\nAfter: none\n"));
    if let Err(e) = memcli::set_stored_plan(PROJECT, SLUG, &text) {
        warn(format!("check add: mem refused the plan {SLUG}: {e}"));
        return exit::FAILED;
    }
    println!("{SLUG} holds {n}");
    if n == FULL {
        println!("run: workflow go {PROJECT} --milestone {SLUG}");
    }
    exit::OK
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
    let mut lines = lessons.lines();
    lines.find(|line| line.strip_prefix("## ").map(str::trim) == Some(heading))?;
    lines
        .take_while(|line| !line.starts_with("## "))
        .find(|line| line.starts_with("Check: unenforced"))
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
