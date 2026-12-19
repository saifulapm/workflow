//! `workflow go` in a project set parallel (`mem project set parallel on`):
//! several milestones of it run at once, each claimed on origin. Every other
//! project goes through [`crate::go`] as before.

use std::path::Path;

use crate::gitcmd::Git;
use crate::go::{self, Options, Start};
use crate::memcli::{self, ProjectRow};
use crate::{check, claim, exit, machine, warn};

/// A milestone line of a roadmap: `- [ ] <slug> <title>  [after: <slugs>]`.
struct Line<'a> {
    slug: &'a str,
    done: bool,
    after: Vec<&'a str>,
}

fn lines(roadmap: &str) -> Vec<Line<'_>> {
    roadmap
        .lines()
        .filter_map(|line| {
            let (rest, done) = match line.strip_prefix("- [ ] ") {
                Some(rest) => (rest, false),
                None => (
                    line.strip_prefix("- [x] ")
                        .or_else(|| line.strip_prefix("- [X] "))?,
                    true,
                ),
            };
            let after = rest
                .rfind("[after:")
                .and_then(|at| rest[at + "[after:".len()..].split(']').next())
                .unwrap_or_default();
            Some(Line {
                slug: rest.split_whitespace().next()?,
                done,
                after: after
                    .split(',')
                    .map(str::trim)
                    .filter(|slug| !slug.is_empty())
                    .collect(),
            })
        })
        .collect()
}

/// The slug up to its first dash: `m55` of `m55-navigationb`.
fn group(slug: &str) -> &str {
    slug.split('-').next().unwrap_or(slug)
}

/// What an open milestone still waits on: each slug of its `[after:]` that is
/// not ticked.
fn waits_on<'a>(line: &Line<'a>, all: &[Line]) -> Vec<&'a str> {
    line.after
        .iter()
        .filter(|slug| !all.iter().any(|l| l.slug == **slug && l.done))
        .copied()
        .collect()
}

fn waiting(line: &Line, all: &[Line]) -> String {
    format!("{} waits on {}", line.slug, waits_on(line, all).join(", "))
}

#[derive(Debug, PartialEq)]
enum Pick {
    Start(String),
    /// Nothing can start, and what each open milestone nobody runs waits on.
    Nothing(Vec<String>),
    /// Every milestone is ticked.
    Done,
}

/// The first milestone in roadmap order that is open, unclaimed and waits on
/// nothing, from a group no claimed milestone is in when there is one.
fn pick(roadmap: &str, claimed: &[String]) -> Pick {
    let all = lines(roadmap);
    if all.iter().all(|line| line.done) {
        return Pick::Done;
    }
    let runs = |line: &Line| !line.done && claimed.iter().any(|slug| slug == line.slug);
    let free = || all.iter().filter(|line| !line.done && !runs(line));
    let ready: Vec<&Line> = free()
        .filter(|line| waits_on(line, &all).is_empty())
        .collect();
    let busy = |line: &Line| {
        all.iter()
            .any(|other| runs(other) && group(other.slug) == group(line.slug))
    };
    match ready.iter().find(|line| !busy(line)).or(ready.first()) {
        Some(line) => Pick::Start(line.slug.to_string()),
        None => Pick::Nothing(free().map(|line| waiting(line, &all)).collect()),
    }
}

/// Why `slug`, asked for by name, cannot start, if it cannot.
fn named_refusal(roadmap: &str, slug: &str) -> Option<String> {
    let all = lines(roadmap);
    match all.iter().find(|line| line.slug == slug) {
        None => Some(format!("the roadmap holds no {slug}")),
        Some(line) if line.done => Some(format!("{slug} is ticked already")),
        Some(line) if !waits_on(line, &all).is_empty() => Some(waiting(line, &all)),
        Some(_) => None,
    }
}

/// The roadmap as a start reads it: checks-next first once it is full, and
/// left out while it waits for its fifth Check.
fn roadmap(project: &str) -> Option<String> {
    let text = memcli::roadmap(project)?;
    if !go::open(&text, check::SLUG) {
        return Some(text);
    }
    let held = check::held(project).ok()?;
    Some(go::place_checks_next(&text, held >= check::FULL))
}

pub fn cmd_go(opts: &Options, dry_run: bool, row: &ProjectRow) -> i32 {
    let project = row.name.as_str();
    let refuse = |why: String| {
        warn(format!("go: {why}"));
        exit::USAGE
    };
    let fail = |why: String| {
        warn(format!("go: {why}"));
        exit::FAILED
    };
    if row.paused.is_some() {
        println!("{project}: paused");
        return exit::USAGE;
    }
    if row.roadmap_status.as_deref() != Some("approved") {
        return refuse(format!(
            "{project}: the roadmap is not approved (status: {})",
            row.roadmap_status.as_deref().unwrap_or("none")
        ));
    }
    let Some(dir) = row.checkouts.iter().find(|dir| Path::new(dir).is_dir()) else {
        return refuse(format!("{project} has no checkout on this machine"));
    };
    let Some(machine) = machine::name() else {
        return refuse("cannot tell this machine's tailnet name; set WORKFLOW_MACHINE".into());
    };
    let Some(roadmap) = roadmap(project) else {
        return fail(format!("cannot read the roadmap of {project}"));
    };
    let git = Git::at(dir);

    loop {
        let claims = match claim::list(&git, project) {
            Ok(claims) => claims,
            Err(why) => return fail(format!("cannot read {project}'s claims on origin: {why}")),
        };
        let slug = match opts.milestone {
            Some(slug) => {
                if let Some(why) = named_refusal(&roadmap, slug) {
                    return refuse(why);
                }
                if let Some(held) = claims.iter().find(|c| c.milestone == slug) {
                    let by = claim::holder(&git, project, held).map_or_else(
                        || "a run its claim does not name".to_string(),
                        |by| format!("{} on {}", by.run, by.machine),
                    );
                    return refuse(format!("{slug} is claimed by {by}"));
                }
                slug.to_string()
            }
            None => {
                let claimed: Vec<String> = claims.into_iter().map(|c| c.milestone).collect();
                match pick(&roadmap, &claimed) {
                    Pick::Start(slug) => slug,
                    Pick::Done => {
                        println!("{project}: the roadmap is done");
                        return exit::OK;
                    }
                    Pick::Nothing(waits) if waits.is_empty() => {
                        println!("nothing ready: each open milestone of {project} runs");
                        return exit::OK;
                    }
                    Pick::Nothing(waits) => {
                        for wait in waits {
                            println!("nothing ready: {wait}");
                        }
                        return exit::OK;
                    }
                }
            }
        };
        // It builds on the milestones it comes after, so their walk fixes
        // land first.
        for before in lines(&roadmap)
            .iter()
            .filter(|line| line.slug == slug)
            .flat_map(|line| &line.after)
        {
            match memcli::open_findings(project, before) {
                Err(why) => return fail(why),
                Ok(open) if !open.is_empty() => {
                    return refuse(format!(
                        "{project}: {before} still has open findings ({}); fix each and close \
it with mem finding close <id> --by <commit>, then run workflow go again",
                        open.join(", ")
                    ));
                }
                Ok(_) => {}
            }
        }
        let start = Start::parallel(opts, project, &slug, dir);
        if dry_run {
            println!(
                "{}",
                go::shell_line(&go::amx_bin(), &start.args(&start.name))
            );
            return exit::OK;
        }
        let sha = match claim::take(&git, project, &slug, &machine, &start.name) {
            Ok(Some(sha)) => sha,
            // Another run was first: the next ready one, or the refusal that
            // names that run.
            Ok(None) => continue,
            Err(why) => return fail(format!("cannot claim {slug} on origin: {why}")),
        };
        return match go::launch(&start, go::amx_new) {
            Ok(name) => {
                if !memcli::set_milestone_runner(project, &machine, &name, &slug) {
                    warn(format!(
                        "go: started {name}, but mem would not record {machine} as the runner of {slug}"
                    ));
                }
                println!("{name}");
                exit::OK
            }
            Err(why) => {
                if let Err(kept) = claim::drop(&git, project, &slug, &sha) {
                    warn(format!("go: the claim on {slug} stays on origin: {kept}"));
                }
                fail(why)
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(roadmap: &str, claimed: &[&str]) -> Pick {
        let claimed: Vec<String> = claimed.iter().map(|s| s.to_string()).collect();
        pick(roadmap, &claimed)
    }

    #[test]
    fn a_milestone_is_ready_once_each_slug_it_comes_after_is_ticked() {
        let roadmap = "- [x] m1-a One\n- [ ] m1-b Two\n- [ ] m2-a Three  [after: m1-a, m1-b]\n";
        assert_eq!(picked(roadmap, &[]), Pick::Start("m1-b".into()));
        assert_eq!(
            picked(roadmap, &["m1-b"]),
            Pick::Nothing(vec!["m2-a waits on m1-b".into()])
        );
        let ticked = roadmap.replace("[ ] m1-b", "[x] m1-b");
        assert_eq!(picked(&ticked, &[]), Pick::Start("m2-a".into()));
    }

    #[test]
    fn a_claim_left_by_a_ticked_milestone_holds_no_group() {
        let roadmap = "- [x] m1-a One\n- [ ] m1-b Two\n- [ ] m2-a Three\n";
        assert_eq!(picked(roadmap, &["m1-a"]), Pick::Start("m1-b".into()));
    }

    #[test]
    fn a_roadmap_is_done_or_wholly_running() {
        assert_eq!(picked("- [x] m1-a One\n", &[]), Pick::Done);
        assert_eq!(
            picked("- [ ] m1-a One\n", &["m1-a"]),
            Pick::Nothing(Vec::new())
        );
    }
}
