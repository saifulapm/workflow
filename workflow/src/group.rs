//! The milestones one orchestrator built side by side and merged onto one
//! branch, the first one's, as `workflow land` reads them from the project's
//! log. The orchestrator logs `merged <milestone> at <sha> from <sha>`, the
//! commits it brought onto the branch. A landing logs `landing <milestone> at
//! <sha>` right before its push, so one that died on the way is told from one
//! that never pushed, and `landed <milestone> at <sha>` once nothing of it
//! is left to do, which closes every line before it: a milestone opened again starts afresh.

use crate::gitcmd::Git;
use crate::memcli::{self, LogLine, ProjectRow};
use crate::{go, parallel, walked};

/// What the log says of the group whose branch a landing stands on.
pub enum Group {
    /// Nothing was merged here: the branch holds its own milestone alone.
    Alone,
    /// These land together, in the roadmap's order.
    Land(Vec<String>),
    /// A landing that died put these on the trunk at this sha, and what is
    /// left is to tick them and to give up their claims.
    Pushed(Vec<String>, String),
    /// Why nothing lands, a line for each milestone in the way.
    Refused(Vec<String>),
}

/// A milestone's merge onto the group's branch: the commits after `from`, up
/// to `at`.
struct Merge<'a> {
    at: &'a str,
    from: &'a str,
    logged: Option<jiff::Timestamp>,
}

/// The newest line of `slug` that starts with `word`, up to its `landed` line,
/// with what follows ` at `. `lines` are newest first.
fn since_landed<'a>(
    lines: &'a [LogLine],
    word: &str,
    slug: &str,
) -> Option<(&'a LogLine, &'a str)> {
    let [wanted, landed] = [word, "landed"].map(|word| format!("{word} {slug} at "));
    lines
        .iter()
        .take_while(|line| !line.title.starts_with(&landed))
        .find_map(|line| Some((line, line.title.strip_prefix(&wanted)?)))
}

/// Log that `slugs` are about to reach the trunk at `sha`.
pub fn landing(project: &str, slugs: &[String], sha: &str) -> bool {
    slugs
        .iter()
        .all(|slug| memcli::log(project, &format!("landing {slug} at {sha}")))
}

/// Log that `slug`, ticked and claimed no more, is on the trunk at `sha`.
pub fn landed(project: &str, slug: &str, sha: &str) -> bool {
    memcli::log(project, &format!("landed {slug} at {sha}"))
}

fn merge<'a>(lines: &'a [LogLine], slug: &str) -> Option<Merge<'a>> {
    let (line, shas) = since_landed(lines, "merged", slug)?;
    let (at, from) = shas.split_once(" from ")?;
    let from = from.split_whitespace().next()?;
    let logged = memcli::ulid_time(&line.id);
    Some(Merge { at, from, logged })
}

/// Whether `slug` waits for Saiful since `merge`, when it was merged at all.
/// It then stays open, and its commits stay off the trunk.
fn parked(row: &ProjectRow, slug: &str, merge: Option<&Merge>) -> bool {
    parallel::parked(row, slug)
        && merge.is_none_or(|merge| {
            memcli::milestone_handoff_at(&row.name, slug)
                .is_some_and(|(at, _)| merge.logged.is_some_and(|logged| at > logged))
        })
}

/// The group of the run that stands on the branch of `on`. `trunk` is the ref
/// it lands on, as origin last had it. `Err` when mem, amx or origin cannot
/// say.
pub fn read(git: &Git, row: &ProjectRow, on: &str, trunk: &str) -> Result<Group, String> {
    let project = row.name.as_str();
    let lines = memcli::log_lines(project).ok_or("mem cannot list this project's log")?;
    let run = parallel::run_of(git, project, on);
    // Most runs have one milestone, which lands also when amx is silent.
    if !lines.iter().any(|line| line.title.starts_with("merged "))
        && !run.as_ref().is_ok_and(|run| run.slugs.len() > 1)
    {
        return Ok(Group::Alone);
    }
    let run = run?;
    let roadmap = memcli::roadmap(project).ok_or("mem cannot read the roadmap")?;
    let on_trunk = |sha: &str| git.quiet(&["merge-base", "--is-ancestor", sha, trunk]);
    let pushed: Vec<(String, &str)> = parallel::slugs(&roadmap)
        .into_iter()
        .filter_map(|slug| {
            let (_, sha) = since_landed(&lines, "landing", &slug)?;
            on_trunk(sha).then_some((slug, sha))
        })
        .collect();
    // A landing that died is finished by the run that still claims one of its
    // milestones. One that built on is not finishing it.
    let own = pushed.iter().find(|(slug, _)| run.slugs.contains(slug));
    if let Some((_, sha)) = own
        && on_trunk("HEAD")
    {
        let of_it = pushed.iter().filter(|(_, at)| at == sha);
        return Ok(Group::Pushed(
            of_it.map(|(slug, _)| slug.clone()).collect(),
            sha.to_string(),
        ));
    }
    let (open, others): (Vec<String>, Vec<String>) = parallel::slugs(&roadmap)
        .into_iter()
        .filter(|slug| go::open(&roadmap, slug))
        .partition(|slug| run.slugs.contains(slug));
    if !open.iter().any(|slug| merge(&lines, slug).is_some()) {
        if run.given.len() > 1 && !open.is_empty() && open.iter().all(|s| parked(row, s, None)) {
            // It landed what it could, and was cut off before the next start.
            let landed = run.given.iter().filter(|slug| !go::open(&roadmap, slug));
            let sha = git.out(&["rev-parse", trunk]).unwrap_or_default();
            return Ok(Group::Pushed(landed.cloned().collect(), sha));
        }
        if open.len() < 2 {
            return Ok(Group::Alone);
        }
    }
    let here = walked::patches(git, "HEAD", trunk);
    let on_branch = |merge: &Merge| {
        walked::patches(git, merge.at, merge.from)
            .iter()
            .any(|(patch, _)| here.iter().any(|(p, _)| p == patch))
    };
    let mut lands = Vec::new();
    let mut refused: Vec<String> = others
        .iter()
        .filter(|slug| merge(&lines, slug).is_some_and(|merge| on_branch(&merge)))
        .map(|slug| {
            format!(
                "{slug} is not this run's, but its commits are on this branch; make it again without them"
            )
        })
        .collect();
    for slug in open {
        let merge = merge(&lines, &slug);
        let is_here = merge.as_ref().is_some_and(on_branch);
        if parked(row, &slug, merge.as_ref()) {
            if is_here {
                refused.push(format!(
                    "{slug} is parked, but its commits are on this branch; make it again without them"
                ));
            }
            continue;
        }
        let Some(merge) = merge else {
            refused.push(format!(
                "{slug} is not merged onto this branch; build it and log 'merged {slug} at <sha> from <sha>', park it, or run workflow claim give {slug}"
            ));
            continue;
        };
        if !is_here {
            refused.push(format!(
                "none of the commits of {slug}, merged at {}, is on this branch; log its merge again",
                merge.at
            ));
            continue;
        }
        if since_landed(&lines, "reviewed", &slug).is_none() {
            refused.push(format!(
                "no review line for {slug}; review it, or log 'reviewed {slug} at <sha>' if it was"
            ));
        }
        if let Err(why) = walked::check_in(git, &lines, &slug, trunk, trunk, true) {
            refused.push(format!("{slug}: {why}"));
        }
        lands.push(slug);
    }
    Ok(match refused.is_empty() {
        true => Group::Land(lands),
        false => Group::Refused(refused),
    })
}
