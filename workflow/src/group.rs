//! The milestones one orchestrator built side by side and merged onto one
//! branch, the first one's, as `workflow land` reads them from the project's
//! log. The orchestrator logs `merged <milestone> at <sha> from <sha>`, the
//! commits it brought onto the branch. A landing logs `landing <milestone> at
//! <sha>` right before its push, so one that died on the way is told from one
//! that never pushed, and `landed <milestone> at <sha>` once nothing of it
//! is left to do, which closes every line before it: a milestone opened again starts afresh.

use crate::gitcmd::Git;
use crate::memcli::{self, LogLine};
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
}

/// The newest line of `slug` that starts with `word`, up to its `landed` line,
/// as what follows ` at `. `lines` are newest first.
fn since_landed<'a>(lines: &'a [LogLine], word: &str, slug: &str) -> Option<&'a str> {
    let [wanted, landed] = [word, "landed"].map(|word| format!("{word} {slug} at "));
    lines
        .iter()
        .take_while(|line| !line.title.starts_with(&landed))
        .find_map(|line| line.title.strip_prefix(&wanted))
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
    let (at, from) = since_landed(lines, "merged", slug)?.split_once(" from ")?;
    let from = from.split_whitespace().next()?;
    Some(Merge { at, from })
}

/// The group of the run that stands on the branch of `on`. `trunk` is the ref
/// it lands on, as origin last had it. `Err` when mem, amx or origin cannot
/// say.
pub fn read(git: &Git, project: &str, on: &str, trunk: &str) -> Result<Group, String> {
    let lines = memcli::log_lines(project).ok_or("mem cannot list this project's log")?;
    if !lines.iter().any(|line| line.title.starts_with("merged ")) {
        return Ok(Group::Alone);
    }
    let roadmap = memcli::roadmap(project).ok_or("mem cannot read the roadmap")?;
    let run = parallel::run_of(git, project, on)?;
    let on_trunk = |sha: &str| git.quiet(&["merge-base", "--is-ancestor", sha, trunk]);
    let pushed: Vec<(String, &str)> = parallel::slugs(&roadmap)
        .into_iter()
        // One that is open under another run's claim is that run's to finish.
        .filter(|slug| run.slugs.contains(slug) || !go::open(&roadmap, slug))
        .filter_map(|slug| {
            let sha = since_landed(&lines, "landing", &slug)?;
            on_trunk(sha).then_some((slug, sha))
        })
        .collect();
    if let Some((_, sha)) = pushed.first() {
        let sha = sha.to_string();
        return Ok(Group::Pushed(
            pushed.into_iter().map(|(slug, _)| slug).collect(),
            sha,
        ));
    }
    let mut open = run.slugs;
    open.retain(|slug| go::open(&roadmap, slug));
    if !open.iter().any(|slug| merge(&lines, slug).is_some()) {
        return Ok(Group::Alone);
    }
    let here = walked::patches(git, "HEAD", trunk);
    let mut refused = Vec::new();
    for slug in &open {
        let Some(merge) = merge(&lines, slug) else {
            refused.push(format!("{slug} is not merged onto this branch"));
            continue;
        };
        let own = walked::patches(git, merge.at, merge.from);
        if !own
            .iter()
            .any(|(patch, _)| here.iter().any(|(p, _)| p == patch))
        {
            refused.push(format!(
                "none of the commits of {slug}, merged at {}, is on this branch; log its merge again",
                merge.at
            ));
            continue;
        }
        if let Err(why) = walked::check_in(git, &lines, slug, trunk, trunk, true) {
            refused.push(format!("{slug}: {why}"));
        }
    }
    Ok(match refused.is_empty() {
        true => Group::Land(open),
        false => Group::Refused(refused),
    })
}
