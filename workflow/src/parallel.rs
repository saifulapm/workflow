//! `workflow go` in a project set parallel (`mem project set parallel on`):
//! several milestones of it run at once, each claimed on origin and built in
//! a worktree of its own. Every other project goes through [`crate::go`] as
//! before.

use std::path::{Path, PathBuf};

use crate::claim::Claim;
use crate::gitcmd::Git;
use crate::go::{self, AmxRow, Options, Start};
use crate::memcli::{self, ProjectRow};
use crate::room::{self, GB};
use crate::{check, claim, cloud, exit, group, land, landed, machine, paths, warn, worktree};

/// The free home disk any milestone needs, in GB: its worktree, its build
/// folders and its walk's copies.
const DISK_NEEDED: u64 = 30;
/// The available memory a milestone needs beside another one, in GB.
const MEMORY_NEEDED: u64 = 6;
/// The most milestones one orchestrator is given.
const GROUP_MOST: usize = 5;

/// A milestone line of a roadmap: `- [ ] <slug> <title>  [after: <slugs>]`,
/// with `[solo]` at its end, on either side of the `[after:]`, for one that
/// shares no orchestrator.
struct Line<'a> {
    slug: &'a str,
    done: bool,
    solo: bool,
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
            let marks = rest.rfind("[after:");
            let after = marks
                .and_then(|at| rest[at + "[after:".len()..].split(']').next())
                .unwrap_or_default();
            let title = &rest[..marks.unwrap_or(rest.len())];
            Some(Line {
                slug: rest.split_whitespace().next()?,
                done,
                solo: [title, rest]
                    .iter()
                    .any(|text| text.trim_end().ends_with("[solo]")),
                after: after
                    .split(',')
                    .map(str::trim)
                    .filter(|slug| !slug.is_empty())
                    .collect(),
            })
        })
        .collect()
}

/// Every milestone of a roadmap, in its order.
pub fn slugs(roadmap: &str) -> Vec<String> {
    let all = lines(roadmap);
    all.iter().map(|line| line.slug.to_string()).collect()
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
    let on: Vec<String> = waits_on(line, all)
        .into_iter()
        .map(|slug| match all.iter().any(|l| l.slug == slug) {
            true => slug.to_string(),
            false => format!("{slug} (not on the roadmap)"),
        })
        .collect();
    format!("{} waits on {}", line.slug, on.join(", "))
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

/// The milestones one orchestrator is given, in an order they can be built
/// in: `first`, then each open one that `free` lets in and that waits on
/// nothing but members before it, those of the first one's slug group ahead of
/// the rest. A `[solo]` milestone shares with none.
fn members(roadmap: &str, first: &str, free: impl Fn(&str) -> bool) -> Vec<String> {
    let all = lines(roadmap);
    let mut members = vec![first];
    if all.iter().any(|line| line.slug == first && line.solo) {
        return vec![first.to_string()];
    }
    while members.len() < GROUP_MOST {
        let mut next = all.iter().filter(|line| {
            !line.done
                && !line.solo
                && !members.contains(&line.slug)
                && free(line.slug)
                && waits_on(line, &all).iter().all(|on| members.contains(on))
        });
        let of_group = next.clone().find(|line| group(line.slug) == group(first));
        let Some(line) = of_group.or_else(|| next.next()) else {
            break;
        };
        members.push(line.slug);
    }
    members.into_iter().map(str::to_string).collect()
}

/// The milestones of `slugs`, which one dead run claims, as one orchestrator
/// is given them again; none when each waits on another run's.
fn again(roadmap: &str, slugs: &[&str]) -> Vec<String> {
    let all = lines(roadmap);
    all.iter()
        .find(|line| slugs.contains(&line.slug) && waits_on(line, &all).is_empty())
        .map(|first| members(roadmap, first.slug, |slug| slugs.contains(&slug)))
        .unwrap_or_default()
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

/// The live orchestrator of `project` on this device that still has open
/// milestones, and those. One whose milestones are all ticked idles after it
/// started the next.
fn beside<'a>(rows: &'a [AmxRow], project: &str, roadmap: &str) -> Option<(&'a str, Vec<&'a str>)> {
    rows.iter().filter(|row| go::live(row)).find_map(|row| {
        let goal = row.task.as_deref()?;
        let mut slugs = go::goal_slugs(goal);
        slugs.retain(|slug| go::open(roadmap, slug));
        (go::orchestrates(goal) == Some(project) && !slugs.is_empty())
            .then_some((row.id.as_str(), slugs))
    })
}

/// The run that `claim` names, when it is one of this device's that is gone:
/// a go killed before its agent started, or an orchestrator that died. The
/// caller holds the start lock, so no other go here is between its claim and
/// its agent.
fn dead_run(
    git: &Git,
    project: &str,
    claim: &Claim,
    machine: &str,
    rows: &[AmxRow],
) -> Option<String> {
    if go::running(rows, project, &claim.milestone, None).is_some() {
        return None;
    }
    claim::holder(git, project, claim)
        .filter(|by| by.machine == machine)
        .map(|by| by.run)
}

/// Keep the claim of `slug`, left by a dead run whose name another run has
/// now, under a run name of its own, and record no agent for it.
fn set_apart(git: &Git, project: &str, slug: &str, machine: &str, claims: &[Claim]) {
    let over = claims.iter().find(|claim| claim.milestone == slug);
    let own = go::amx_name(&format!("{project}-{slug}"));
    if let Err(why) = claim::take(git, project, slug, machine, &own, over) {
        warn(format!("go: the claim on {slug} keeps its old run: {why}"));
    }
    memcli::unset_milestone_runner(project, slug);
}

/// What a thread of the project's Claude Project does next.
pub enum CloudPick {
    /// Run this milestone.
    Take(String),
    /// The thread's own milestone has landed.
    Landed,
    /// Every milestone is ticked.
    Done,
    /// Not now, and why.
    Refuse(String, i32),
}

/// The milestone for the thread `me` of the parallel project `row`, or for
/// the prompt a machine prints when there is none: its own, then the one a
/// thread before it left, then the first ready one nobody claims. One thread
/// runs the project at a time, whatever the devices build.
pub fn pick_for_thread(git: &Git, opts: &Options, row: &ProjectRow, me: Option<&str>) -> CloudPick {
    let project = row.name.as_str();
    let refuse = |why: String| CloudPick::Refuse(why, exit::USAGE);
    let fail = |why: String| CloudPick::Refuse(why, exit::FAILED);
    if row.roadmap_status.as_deref() != Some("approved") {
        return refuse(format!(
            "{project}: the roadmap is not approved (status: {})",
            row.roadmap_status.as_deref().unwrap_or("none")
        ));
    }
    let claims = match claim::list(git, project) {
        Ok(claims) => claims,
        Err(why) => return fail(format!("cannot read {project}'s claims on origin: {why}")),
    };
    if let Err(why) = landed::arrived(git, project) {
        return fail(format!(
            "a milestone may have landed that this machine has not seen: {why}"
        ));
    }
    let Some(roadmap) = roadmap(project) else {
        return fail(format!("cannot read the roadmap of {project}"));
    };
    let runs: Vec<(&str, &memcli::Runner)> = row
        .runners
        .iter()
        .filter(|run| run.machine == "cloud")
        .filter_map(|run| Some((run.milestone.as_deref()?, run)))
        .collect();
    let mine = |run: &memcli::Runner| {
        me.is_some_and(|me| run.id == me || run.earlier.iter().any(|id| id == me))
    };
    let unlanded = |slug: &str| go::open(&roadmap, slug);
    if let Some((slug, _)) = runs.iter().find(|(slug, run)| mine(run) && unlanded(slug)) {
        return CloudPick::Take(slug.to_string());
    }
    if runs.iter().any(|(_, run)| mine(run)) {
        return CloudPick::Landed;
    }
    let mut left = None;
    for (slug, _) in runs.iter().filter(|(slug, _)| unlanded(slug)) {
        if let Some(why) = cloud::held(&row.as_cloud_run(slug), me, jiff::Timestamp::now()) {
            return refuse(why);
        }
        left.get_or_insert(slug.to_string());
    }
    // A thread records its run before it reads its prompt, so a claim whose
    // thread left no record started nothing.
    let unrecorded = |claim: &Claim| {
        claim::holder(git, project, claim).is_some_and(|by| {
            by.machine == "cloud"
                && !runs
                    .iter()
                    .any(|(slug, run)| *slug == claim.milestone && run.id == by.run)
        })
    };
    let claimed: Vec<String> = claims
        .iter()
        .filter(|claim| unlanded(&claim.milestone) && !unrecorded(claim))
        .map(|claim| claim.milestone.clone())
        .collect();
    let slug = match (opts.milestone, left) {
        (Some(slug), left) => {
            if let Some(why) = named_refusal(&roadmap, slug) {
                return refuse(why);
            }
            if left.as_deref() != Some(slug) && claimed.iter().any(|held| held == slug) {
                return refuse(format!("{slug} is claimed by another run"));
            }
            slug.to_string()
        }
        (None, Some(left)) => left,
        (None, None) => match pick(&roadmap, &claimed) {
            Pick::Start(slug) => slug,
            Pick::Done => return CloudPick::Done,
            Pick::Nothing(waits) => return refuse(nothing(project, &waits)),
        },
    };
    CloudPick::Take(slug)
}

/// A claim a thread took, and the run of the thread it took it over from.
pub struct Taken {
    claim: Claim,
    from: Option<String>,
}

impl Taken {
    /// Leave origin as it was before: the store refused this run's record, so
    /// the thread the claim was taken from may be the one that runs.
    pub fn give_back(&self, git: &Git, project: &str) -> Result<(), String> {
        let slug = &self.claim.milestone;
        match &self.from {
            Some(run) => {
                claim::take(git, project, slug, "cloud", run, Some(&self.claim)).map(|_| ())
            }
            None => claim::drop(git, project, slug, &self.claim.sha),
        }
    }
}

/// Claim `slug` for the thread `me`, over a claim an earlier thread left:
/// the claim it took, or none when it was the thread's already. The outer
/// `None` says a device holds it.
pub fn claim_for_thread(
    git: &Git,
    project: &str,
    slug: &str,
    me: &str,
) -> Result<Option<Option<Taken>>, String> {
    let cannot = |why: String| format!("cannot claim {slug} on origin: {why}");
    let claims = claim::list(git, project).map_err(cannot)?;
    let over = claims.iter().find(|claim| claim.milestone == slug);
    let mut from = None;
    if let Some(held) = over {
        let by = claim::holder(git, project, held)
            .ok_or_else(|| cannot("the claim there names no run".to_string()))?;
        if by.machine != "cloud" {
            return Ok(None);
        }
        if by.run == me {
            return Ok(Some(None));
        }
        from = Some(by.run);
    }
    let taken = claim::take(git, project, slug, "cloud", me, over).map_err(cannot)?;
    Ok(taken.map(|sha| {
        let milestone = slug.to_string();
        Some(Taken {
            claim: Claim { milestone, sha },
            from,
        })
    }))
}

/// Whether the run of `slug` ended its session to wait for an answer, which
/// then wakes it. A run stopped at its last hour waits for nothing, and one
/// recorded again since, as the hub does when it resumes it, had its answer.
pub fn parked(row: &ProjectRow, slug: &str) -> bool {
    let run = row
        .runners
        .iter()
        .find(|run| run.milestone.as_deref() == Some(slug));
    let time = |at: &Option<String>| at.as_deref()?.parse::<jiff::Timestamp>().ok();
    if let Some(run) = run
        && let (Some(at), Some(since)) = (time(&run.handoff_at), time(&run.since))
        && at <= since
    {
        return false;
    }
    memcli::milestone_handoff(&row.name, slug).is_some_and(|text| {
        let why = text.trim_start().strip_prefix("parked:");
        why.is_some_and(|why| !out_of_hours(why))
    })
}

/// ` <n>-hour stop`, as the handoff of a run at the end of its hours says.
fn out_of_hours(why: &str) -> bool {
    why.trim_start()
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .starts_with("-hour stop")
}

/// The folder of one milestone's run on this device: its worktree in `tree`,
/// and beside it the logs and images its walk leaves.
pub fn run_folder(project: &str, slug: &str) -> Option<PathBuf> {
    Some(paths::home()?.join(format!(".cache/{project}-{slug}")))
}

/// What [`make_tree`] made, which a start that fails takes back.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Made {
    /// Nothing: the worktree of an earlier run stands.
    Nothing,
    /// The worktree, on a branch that holds commits origin lacks.
    Tree,
    /// The worktree and its branch, which holds only what origin has.
    TreeAndBranch,
}

/// A file in a worktree's git dir: `workflow-filling` while a go brings in
/// what no commit holds, `workflow-filled` once everything is there.
fn mark(tree: &Path, name: &str) -> Option<PathBuf> {
    Git::at(tree)
        .out(&["rev-parse", "--path-format=absolute", "--git-dir"])
        .map(|dir| Path::new(&dir).join(name))
}

/// Whether an unfilled worktree holds someone's work. A go killed on the way
/// leaves one no agent ever ran in: git writes the index last, and go marks
/// what it fills. Any other was made by hand, as an orchestrator makes those
/// of its later milestones.
fn worked_in(tree: &Path) -> bool {
    let is = |name| mark(tree, name).is_some_and(|mark| mark.exists());
    is("index")
        && !is("workflow-filling")
        && Git::at(tree)
            .out(&["status", "--porcelain"])
            .is_none_or(|changed| !changed.is_empty())
}

/// The worktree of `slug` at `tree`, on the milestone's branch. It starts
/// where the branch is on origin, when a run pushed work there that has not
/// landed, else at origin's trunk. A branch here with commits origin lacks is
/// kept as it is.
fn make_tree(repo: &Path, project: &str, slug: &str, tree: &Path) -> Result<Made, String> {
    let branch = cloud::branch(project, slug);
    let git = Git::at(repo);
    if tree.join(".git").exists() {
        let on = Git::at(tree).out(&["branch", "--show-current"]);
        if on.as_deref() != Some(branch.as_str()) {
            return Err(format!(
                "{} is on {}, not {branch}",
                tree.display(),
                on.as_deref().unwrap_or("no branch")
            ));
        }
        if mark(tree, "workflow-filled").is_some_and(|mark| mark.exists()) || worked_in(tree) {
            return Ok(Made::Nothing);
        }
        git.quiet(&["worktree", "remove", "--force", &tree.to_string_lossy()]);
    }
    let said = |stderr: &[u8]| String::from_utf8_lossy(stderr).trim().to_string();
    let fetched = git.capture(&["fetch", "-q", "--prune", "origin"]);
    if !fetched.ok {
        return Err(said(&fetched.stderr));
    }
    let pushed = format!("refs/remotes/origin/{branch}");
    let trunk = format!("origin/{}", cloud::trunk(project, &repo.to_string_lossy()));
    // A milestone opened again finds the branch it landed from, which the
    // trunk holds already.
    let base = if git.quiet(&["rev-parse", "-q", "--verify", &pushed])
        && !git.quiet(&["merge-base", "--is-ancestor", &pushed, &trunk])
    {
        format!("origin/{branch}")
    } else {
        trunk
    };
    // A folder deleted by hand leaves its entry, which holds the branch.
    git.quiet(&["worktree", "prune"]);
    let here = format!("refs/heads/{branch}");
    let ahead = git.quiet(&["rev-parse", "-q", "--verify", &here])
        && !git.quiet(&["merge-base", "--is-ancestor", &here, &base]);
    let at = tree.to_string_lossy();
    let added = if ahead {
        git.capture(&["worktree", "add", "-q", &at, &branch])
    } else {
        git.capture(&[
            "worktree",
            "add",
            "-q",
            "--no-track",
            "-B",
            &branch,
            &at,
            &base,
        ])
    };
    if !added.ok {
        return Err(said(&added.stderr));
    }
    let set = |name| {
        if let Some(mark) = mark(tree, name)
            && let Err(why) = std::fs::write(&mark, "")
        {
            warn(format!("go: {}: {why}", mark.display()));
        }
    };
    set("workflow-filling");
    worktree::fill_trunk(repo, tree);
    set("workflow-filled");
    Ok(if ahead {
        Made::Tree
    } else {
        Made::TreeAndBranch
    })
}

/// Take back what [`make_tree`] made for a run that never started, but never
/// a branch whose commits are nowhere else.
fn unmake_tree(repo: &Path, project: &str, slug: &str, tree: &Path, made: Made) {
    let git = Git::at(repo);
    if made != Made::Nothing {
        git.quiet(&["worktree", "remove", "--force", &tree.to_string_lossy()]);
    }
    if made == Made::TreeAndBranch {
        git.quiet(&["branch", "-D", &cloud::branch(project, slug)]);
    }
}

/// The open milestone that `branch`, `cloud/<project>-<slug>`, builds.
pub fn open_on(roadmap: &str, project: &str, branch: &str) -> Option<String> {
    let slug = branch.strip_prefix(&cloud::branch(project, ""))?;
    go::open(roadmap, slug).then(|| slug.to_string())
}

/// Give up the claims of `slugs`, which landed from the branch of `on`, and
/// that run's turn. The claims go only once the store has the ticks and origin
/// says which write they are: a machine that saw neither would build the
/// milestones again.
pub fn release(git: &Git, project: &str, slugs: &[String], on: &str) {
    let dropped = memcli::in_step().and_then(|reached| {
        if let Some(tick) = reached.top.or(reached.seq) {
            landed::record(git, project, tick)?;
        }
        claim::list(git, project)
    });
    match dropped {
        Ok(claims) => {
            for held in claims.iter().filter(|c| slugs.contains(&c.milestone)) {
                let slug = &held.milestone;
                if let Err(why) = claim::drop(git, project, slug, &held.sha) {
                    warn(format!("land: the claim on {slug} stays on origin: {why}"));
                }
            }
        }
        Err(why) => warn(format!(
            "land: the claim on {} stays on origin: {why}",
            slugs.join(", ")
        )),
    }
    land::end_turn(git, project, on);
}

/// Why no milestone of `project` can start now, when none can.
pub fn nothing_ready(git: &Git, project: &str) -> Option<String> {
    let claimed: Vec<String> = claim::list(git, project)
        .ok()?
        .into_iter()
        .map(|claim| claim.milestone)
        .collect();
    match pick(&roadmap(project)?, &claimed) {
        Pick::Nothing(waits) => Some(nothing(project, &waits)),
        _ => None,
    }
}

fn nothing(project: &str, waits: &[String]) -> String {
    if waits.is_empty() {
        format!("nothing ready: each open milestone of {project} runs")
    } else {
        format!("nothing ready: {}", waits.join("; "))
    }
}

/// An orchestrator of this device, as its claims tell it.
pub struct Run {
    /// The milestone whose folder it stands in, the first it was given.
    first: String,
    /// Every milestone it claims, in the roadmap's order.
    pub slugs: Vec<String>,
    /// Every milestone its goal names, the ones it landed or gave back too.
    pub given: Vec<String>,
}

/// The run that stands on the branch of `slug`: this one by its amx id, or the
/// live one whose goal names `slug`, or the one of `slug` alone. A start
/// claims each milestone of a group under the name of its first, so one it
/// handed back is not among them. `Err` when it cannot be told.
pub fn run_of(git: &Git, project: &str, slug: &str) -> Result<Run, String> {
    let rows = go::amx_agents()?;
    let me = std::env::var("AMX_ID").unwrap_or_default();
    let names = |row: &&AmxRow| go::goal_names(row, project, slug);
    let given = rows
        .iter()
        .filter(names)
        .find(|row| row.id == me)
        .or_else(|| rows.iter().filter(names).find(|row| go::live(row)))
        .and_then(|row| Some(go::goal_slugs(row.task.as_deref()?)))
        .unwrap_or_else(|| vec![slug]);
    let first = given.first().copied().unwrap_or(slug);
    let machine = machine::name().ok_or("cannot tell this machine's tailnet name")?;
    let name = go::amx_name(&format!("{project}-{first}"));
    let claims = claim::list(git, project)?;
    let mine = |slug: &str| {
        claims.iter().any(|claim| {
            claim.milestone == slug
                && claim::holder(git, project, claim)
                    .is_some_and(|by| by.machine == machine && by.run == name)
        })
    };
    let roadmap = memcli::roadmap(project).ok_or("mem cannot read the roadmap")?;
    Ok(Run {
        first: first.to_string(),
        slugs: lines(&roadmap)
            .iter()
            .filter(|line| mine(line.slug))
            .map(|line| line.slug.to_string())
            .collect(),
        given: given.into_iter().map(str::to_string).collect(),
    })
}

/// `workflow claim give <slug>`: this run gives up a milestone it was given
/// with others and has not built, so that any other run may start it.
pub fn cmd_claim_give(slug: &str) -> i32 {
    let refuse = |why: String| {
        warn(format!("claim: {why}"));
        exit::USAGE
    };
    let Some(project) = memcli::project_current().map(|here| here.name) else {
        return refuse("this directory is in no project mem knows".to_string());
    };
    let git = Git::here();
    let on = git.out(&["branch", "--show-current"]).unwrap_or_default();
    let Some(on) = on.strip_prefix(&cloud::branch(&project, "")) else {
        return refuse(format!(
            "no milestone runs here; stand in its worktree, on {}",
            cloud::branch(&project, "<milestone>")
        ));
    };
    let run = match run_of(&git, &project, on) {
        Ok(run) => run,
        Err(why) => {
            warn(format!("claim: cannot tell what this run claims: {why}"));
            return exit::FAILED;
        }
    };
    if !run.slugs.iter().any(|mine| mine == slug) {
        return refuse(format!("{slug} is not claimed by this run"));
    }
    if slug == run.first {
        return refuse(format!(
            "this session stands in the folder of {slug}, where another run of it would start; \
give the others back instead"
        ));
    }
    let given = claim::list(&git, &project).and_then(|claims| {
        match claims.iter().find(|claim| claim.milestone == slug) {
            Some(held) => claim::drop(&git, &project, slug, &held.sha),
            None => Ok(()),
        }
    });
    if let Err(why) = given {
        warn(format!("claim: the claim on {slug} stays on origin: {why}"));
        return exit::FAILED;
    }
    if !memcli::unset_milestone_runner(&project, slug) {
        warn(format!("claim: mem would not clear the runner of {slug}"));
    }
    println!("claim: {slug} of {project} is given back");
    exit::OK
}

/// What a landing leaves its orchestrator with.
struct Rest {
    /// The other milestones it still has to land.
    left: Vec<String>,
    /// The ones that wait for Saiful, which hold nothing back.
    parked: Vec<String>,
    /// The folder it stands in is that of this milestone, its first.
    first: String,
    /// Whether that one is still open, which it is once handed back.
    first_open: bool,
}

/// What the run that landed `slugs` from the branch of `on` has beside them.
/// Read while its claims stand.
fn rest(git: &Git, row: &ProjectRow, slugs: &[String], on: &str) -> Result<Rest, String> {
    let project = row.name.as_str();
    let Run {
        first,
        slugs: mut left,
        ..
    } = run_of(git, project, on)?;
    let roadmap = memcli::roadmap(project).ok_or("mem cannot read the roadmap")?;
    left.retain(|slug| !slugs.contains(slug) && go::open(&roadmap, slug));
    let first_open = !slugs.contains(&first) && go::open(&roadmap, &first);
    let (parked, left) = left.into_iter().partition(|slug| parked(row, slug));
    Ok(Rest {
        left,
        parked,
        first,
        first_open,
    })
}

/// What is left once `slugs` are on the trunk and ticked, landed from the
/// branch of `on` at `sha`: their claims and runners go, then their worktrees on this
/// device, and the next ready milestone starts in their place. An orchestrator
/// with more of its group to build goes on with that instead, in the folder of
/// its first milestone, which stays until its last one landed; one with only
/// parked milestones left ends its session, so the next ones start beside it.
/// None of it undoes the landing, so a step that fails is said and the rest go on. `dir`
/// is the worktree that landed, where the caller may stand, so each step runs
/// from the main checkout.
pub fn after_landing(row: &ProjectRow, slugs: &[String], on: &str, dir: &Path, sha: &str) -> i32 {
    let project = row.name.as_str();
    let Some(repo) = worktree::main_checkout(&Git::at(dir)) else {
        warn(format!("land: {} has no main checkout", dir.display()));
        return exit::FAILED;
    };
    if let Err(why) = std::env::set_current_dir(&repo) {
        warn(format!("land: cannot enter {}: {why}", repo.display()));
        return exit::FAILED;
    }
    let git = Git::at(&repo);
    let rest = rest(&git, row, slugs, on);
    release(&git, project, slugs, on);
    for slug in slugs {
        if !memcli::unset_milestone_runner(project, slug) {
            warn(format!("land: mem would not clear the runner of {slug}"));
        }
        if !group::landed(project, slug, sha) {
            warn(format!("land: mem would not log that {slug} landed"));
        }
        println!("landed: {slug} of {project}");
    }
    let Rest {
        left,
        parked,
        first,
        first_open,
    } = match rest {
        Ok(rest) => rest,
        Err(why) => {
            warn(format!(
                "land: cannot tell whether this orchestrator has more to land, so its folder stays \
and nothing starts; run workflow go {project} once it has none: {why}"
            ));
            return exit::OK;
        }
    };
    let mut cleared: Vec<&str> = slugs.iter().map(String::as_str).collect();
    if !slugs.contains(&first) && !first_open {
        cleared.push(&first);
    }
    if !left.is_empty() || !parked.is_empty() {
        cleared.retain(|slug| *slug != first);
    }
    for kept in cleared
        .into_iter()
        .flat_map(|slug| clear_trees(&git, project, slug))
    {
        println!("land: kept {}", kept.display());
    }
    if !parked.is_empty() {
        println!("land: parked, so still open: {}", parked.join(", "));
    }
    if !left.is_empty() {
        println!("land: this orchestrator goes on with {}", left.join(", "));
        return exit::OK;
    }
    // It takes the landed one's place, so another that still builds here does
    // not hold it back.
    let opts = Options {
        project: Some(project),
        milestone: None,
        model: go::DEFAULT_MODEL,
        effort: go::DEFAULT_EFFORT,
        beside: true,
        wide: false,
    };
    match memcli::projects().and_then(|rows| rows.into_iter().find(|r| r.name == project)) {
        Some(row) => {
            cmd_go(&opts, false, &row);
        }
        None => warn("land: mem cannot list its projects; run workflow go yourself"),
    }
    exit::OK
}

/// Remove each worktree under the run's folder that holds no uncommitted
/// file, and name the others. Walks keep their logs and images in plain
/// folders beside them, which stay.
fn clear_trees(git: &Git, project: &str, slug: &str) -> Vec<PathBuf> {
    let Some(run) = run_folder(project, slug).and_then(|run| run.canonicalize().ok()) else {
        return Vec::new();
    };
    let listed = git
        .out(&["worktree", "list", "--porcelain"])
        .unwrap_or_default();
    let mut kept: Vec<PathBuf> = listed
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .filter(|tree| tree.starts_with(&run))
        .collect();
    kept.retain(|tree| !worktree::remove_clean(git, tree));
    // Its commits are on the trunk. git keeps a branch that a kept worktree
    // is on.
    git.quiet(&["branch", "-D", &cloud::branch(project, slug)]);
    kept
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
    // While paused nothing new starts; a milestone parked before the pause,
    // named by what resumes it, carries on.
    let carries_on = || {
        let Some(slug) = opts.milestone else {
            return false;
        };
        // Any milestone its run has may be the one that waits.
        let run = row
            .runners
            .iter()
            .find(|run| run.milestone.as_deref() == Some(slug));
        let mates = row
            .runners
            .iter()
            .filter(|r| {
                !r.landed && run.is_some_and(|run| run.machine == r.machine && run.id == r.id)
            })
            .filter_map(|r| r.milestone.as_deref());
        std::iter::once(slug).chain(mates).any(|slug| {
            memcli::milestone_handoff(project, slug)
                .is_some_and(|text| text.trim_start().starts_with("parked:"))
        })
    };
    if row.paused.is_some() && !carries_on() {
        println!("{project}: paused");
        return exit::USAGE;
    }
    if row.roadmap_status.as_deref() != Some("approved") {
        return refuse(format!(
            "{project}: the roadmap is not approved (status: {})",
            row.roadmap_status.as_deref().unwrap_or("none")
        ));
    }
    // The main checkout, whichever worktree of it mem lists or go runs in.
    let Some(repo) = row
        .checkouts
        .iter()
        .find(|dir| Path::new(dir).is_dir())
        .and_then(|dir| worktree::main_checkout(&Git::at(dir)))
    else {
        return refuse(format!("{project} has no checkout on this machine"));
    };
    let Some(machine) = machine::name() else {
        return refuse("cannot tell this machine's tailnet name; set WORKFLOW_MACHINE".into());
    };
    if let Some(kb) = paths::home().and_then(|home| room::free_disk(&home))
        && kb < DISK_NEEDED * GB
    {
        return refuse(format!(
            "{} GB free, {DISK_NEEDED} GB needed on the home disk to start a milestone of {project}",
            kb / GB
        ));
    }
    let git = Git::at(&repo);
    // From the look at what runs here until the agent is there to be seen, so
    // two goes on one device see each other.
    let _lock = cloud::start_lock(&format!("go-{project}.lock"));
    let rows = match go::amx_agents() {
        Err(why) => return fail(why),
        Ok(rows) => rows,
    };

    loop {
        let claims = match claim::list(&git, project) {
            Ok(claims) => claims,
            Err(why) => return fail(format!("cannot read {project}'s claims on origin: {why}")),
        };
        // The roadmap after the claims, and once the ticks of every landing
        // are here: a landing gives its claim up after it recorded its tick,
        // so a milestone nobody claims is ticked in what is read now, or was
        // never built, or was opened again.
        if let Err(why) = landed::arrived(&git, project) {
            return fail(format!(
                "a milestone may have landed that this machine has not seen: {why}"
            ));
        }
        let Some(roadmap) = roadmap(project) else {
            return fail(format!("cannot read the roadmap of {project}"));
        };
        if let Some((id, slugs)) = beside(&rows, project, &roadmap) {
            if !opts.beside {
                return refuse(format!(
                    "{id} runs {} of {project} on this device; --beside starts a second one here",
                    slugs.join(", ")
                ));
            }
            if let Some(kb) = room::available_memory().filter(|kb| *kb < MEMORY_NEEDED * GB) {
                return refuse(format!(
                    "{:.1} GB available, {MEMORY_NEEDED} GB needed to start a milestone beside {id}",
                    kb as f64 / GB as f64
                ));
            }
        }
        // The claims on open milestones, each with its run when that is a dead
        // one of this device.
        let held: Vec<(&Claim, Option<String>)> = claims
            .iter()
            .filter(|c| go::open(&roadmap, &c.milestone))
            .map(|c| (c, dead_run(&git, project, c, &machine, &rows)))
            .collect();
        let of_run = |run: &str| -> Vec<&str> {
            held.iter()
                .filter(|(_, by)| by.as_deref() == Some(run))
                .map(|(c, _)| c.milestone.as_str())
                .collect()
        };
        let slugs = match opts.milestone {
            Some(slug) => 'named: {
                let claim = held.iter().find(|(c, _)| c.milestone == slug);
                // A dead run had every milestone it claims, and what starts it
                // again, a Resume or an answer, names only one of them.
                if let Some((_, Some(run))) = claim {
                    let slugs = again(&roadmap, &of_run(run));
                    if slugs.iter().any(|member| member == slug) {
                        break 'named slugs;
                    }
                }
                if let Some(why) = named_refusal(&roadmap, slug) {
                    return refuse(why);
                }
                if let Some((held, None)) = claim {
                    let by = claim::holder(&git, project, held).map_or_else(
                        || "a run its claim does not name".to_string(),
                        |by| format!("{} on {}", by.run, by.machine),
                    );
                    return refuse(format!("{slug} is claimed by {by}"));
                }
                vec![slug.to_string()]
            }
            None => {
                // A run parked on one milestone's question resumes with every
                // one it claims.
                let waiting: Vec<&str> = held
                    .iter()
                    .filter_map(|(c, run)| Some((c, run.as_deref()?)))
                    .filter(|(c, _)| parked(row, &c.milestone))
                    .map(|(_, run)| run)
                    .collect();
                let claimed: Vec<String> = held
                    .iter()
                    .filter(|(_, run)| run.as_deref().is_none_or(|run| waiting.contains(&run)))
                    .map(|(c, _)| c.milestone.clone())
                    .collect();
                let picked = pick(&roadmap, &claimed);
                if opts.wide && !dry_run && picked != Pick::Done && !memcli::set_wide(project) {
                    return fail(format!("mem would not record wide for {project}"));
                }
                match picked {
                    Pick::Start(slug) if opts.wide || row.wide => {
                        members(&roadmap, &slug, |slug| !claimed.iter().any(|c| c == slug))
                    }
                    Pick::Start(slug) => vec![slug],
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
        let slug = slugs[0].as_str();
        let Some(tree) = run_folder(project, slug).map(|run| run.join("tree")) else {
            return fail("HOME is not set".to_string());
        };
        let dir = match &row.subdir {
            Some(subdir) => tree.join(subdir),
            None => tree.clone(),
        };
        let start = Start::parallel(opts, project, &slugs, &repo, &dir);
        if dry_run {
            println!(
                "{}",
                go::shell_line(&go::amx_bin(), &start.args(&start.name))
            );
            return exit::OK;
        }
        let mut taken: Vec<(String, String)> = Vec::new();
        // A claim taken over goes back to the dead run that had it, whose
        // park or unpushed work still holds the milestone here.
        let unclaim = |taken: &[(String, String)]| {
            for (slug, sha) in taken {
                let claim = Claim {
                    milestone: slug.clone(),
                    sha: sha.clone(),
                };
                let was = held.iter().find(|(c, _)| c.milestone == *slug);
                let undone = match was.and_then(|(_, run)| run.as_deref()) {
                    Some(run) => {
                        claim::take(&git, project, slug, &machine, run, Some(&claim)).map(|_| ())
                    }
                    None => claim::drop(&git, project, slug, sha),
                };
                if let Err(kept) = undone {
                    warn(format!("go: the claim on {slug} stays on origin: {kept}"));
                }
            }
        };
        let all = lines(&roadmap);
        for slug in &slugs {
            let has = |on: &&str| taken.iter().any(|(slug, _)| slug == on);
            if !all
                .iter()
                .any(|line| line.slug == slug && waits_on(line, &all).iter().all(has))
            {
                continue;
            }
            // What still claims it is a dead run, or it would not be picked.
            let over = claims.iter().find(|c| c.milestone == *slug);
            match claim::take(&git, project, slug, &machine, &start.name, over) {
                Ok(Some(sha)) => taken.push((slug.clone(), sha)),
                // Another run was first.
                Ok(None) if taken.is_empty() => break,
                Ok(None) => {}
                Err(why) => {
                    unclaim(&taken);
                    return fail(format!("cannot claim {slug} on origin: {why}"));
                }
            }
        }
        // The first went to another run: the next ready one, or the refusal
        // that names that run.
        if taken.is_empty() {
            continue;
        }
        let slugs: Vec<String> = taken.iter().map(|(slug, _)| slug.clone()).collect();
        let start = Start::parallel(opts, project, &slugs, &repo, &dir);
        let made = match make_tree(&repo, project, slug, &tree) {
            Ok(made) => made,
            Err(why) => {
                unclaim(&taken);
                return fail(format!("cannot make {slug}'s worktree: {why}"));
            }
        };
        return match go::launch(&start, go::amx_new) {
            Ok(name) => {
                for slug in &slugs {
                    if !memcli::set_milestone_runner(project, &machine, &name, slug) {
                        warn(format!(
                            "go: started {name}, but mem would not record {machine} as the runner of {slug}"
                        ));
                    }
                }
                // A dead run of this name that had more than was taken: the
                // rest is no part of the run that has the name now.
                for slug in of_run(&start.name) {
                    if !slugs.iter().any(|taken| taken == slug) {
                        set_apart(&git, project, slug, &machine, &claims);
                    }
                }
                println!("{name}");
                exit::OK
            }
            Err(why) => {
                unmake_tree(&repo, project, slug, &tree, made);
                unclaim(&taken);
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
    fn a_slug_the_roadmap_lacks_is_named_and_never_ready() {
        let roadmap = "- [x] m1-a One\n- [ ] m1-b Two  [after: m1-a, m0-gone]\n";
        assert_eq!(
            picked(roadmap, &[]),
            Pick::Nothing(vec!["m1-b waits on m0-gone (not on the roadmap)".into()])
        );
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
