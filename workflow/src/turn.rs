//! `workflow turn`: of the milestones of a project set parallel that run at
//! once, one at a time rebases, tests, deploys staging, walks and lands, so
//! staging is always the trunk plus one milestone. It holds the branch
//! `turn/<project>` on origin, made as a claim is: one commit on an empty
//! tree that names the run.

use std::path::Path;
use std::time::Duration;

use crate::claim;
use crate::gitcmd::Git;
use crate::{cloud, device, exit, go, land, machine, memcli, warn};

/// Origin's turn branch of `project`.
fn branch(project: &str) -> String {
    format!("refs/heads/turn/{project}")
}

/// A turn origin holds, and the run it names.
#[derive(Debug)]
pub struct Turn {
    /// The turn commit, which a change of it leases on.
    sha: String,
    machine: String,
    run: String,
    milestone: String,
    /// When it was taken, by the clock of the machine that took it.
    taken: jiff::Timestamp,
    /// The sha the project's tests last passed on in this turn.
    pub verified: Option<String>,
}

/// The run that asks, as its own turn names it.
struct Me {
    project: String,
    milestone: String,
    machine: String,
    run: String,
}

impl Me {
    /// The run of `milestone` that stands here: its amx id, its cloud session,
    /// or the name `workflow go` gives it.
    fn of(project: &str, milestone: &str) -> Result<Me, String> {
        let set = |key| std::env::var(key).ok().filter(|v: &String| !v.is_empty());
        let session = cloud::this_session();
        let machine = match session {
            Some(_) => "cloud".to_string(),
            None => machine::name()
                .ok_or("cannot tell this machine's tailnet name; set WORKFLOW_MACHINE")?,
        };
        let run = session
            .or_else(|| set("AMX_ID"))
            .unwrap_or_else(|| format!("{project}-{milestone}"));
        Ok(Me {
            project: project.to_string(),
            milestone: milestone.to_string(),
            machine,
            run,
        })
    }

    fn holds(&self, turn: &Turn) -> bool {
        turn.machine == self.machine && turn.run == self.run
    }
}

/// Who holds the turn of `project`; `Err` with git's words when origin
/// cannot be asked.
fn read(git: &Git, project: &str) -> Result<Option<Turn>, String> {
    let Some((sha, message)) = claim::read(git, &branch(project))? else {
        return Ok(None);
    };
    let field = |key| claim::field(&message, key);
    let turn = || {
        Some(Turn {
            sha,
            machine: field("machine")?,
            run: field("run")?,
            milestone: field("milestone")?,
            taken: field("taken")?.parse().ok()?,
            verified: field("verified"),
        })
    };
    turn()
        .map(Some)
        .ok_or_else(|| format!("origin's turn/{project} names no run"))
}

/// The run standing here, of the milestone `workflow go` named it for, else
/// of the one its branch builds.
fn me() -> Result<Me, String> {
    let here = memcli::project_current().ok_or("this directory is in no project mem knows")?;
    let project = here.name;
    let parallel = memcli::projects()
        .ok_or("mem cannot list its projects")?
        .iter()
        .any(|row| row.name == project && row.parallel);
    if !parallel {
        return Err(format!(
            "{project} is not set parallel, so one milestone runs at a time and needs no turn"
        ));
    }
    let milestone = std::env::var("MEM_MILESTONE")
        .ok()
        .filter(|slug| !slug.is_empty())
        .or_else(|| {
            let on = Git::here().out(&["branch", "--show-current"])?;
            on.strip_prefix(&cloud::branch(&project, ""))
                .map(str::to_string)
        })
        .ok_or_else(|| {
            format!(
                "no milestone runs here; stand in its worktree, on {}",
                cloud::branch(&project, "<milestone>")
            )
        })?;
    Me::of(&project, &milestone)
}

/// The turn `me` holds, or what to do first when it holds none; the outer
/// `Err` is an origin that did not answer.
fn mine(git: &Git, me: &Me) -> Result<Result<Turn, String>, String> {
    Ok(match read(git, &me.project)? {
        Some(turn) if me.holds(&turn) => Ok(turn),
        Some(turn) => Err(format!(
            "take the turn first: held by {} {}",
            turn.machine, turn.run
        )),
        None => Err("take the turn first: nobody holds it".to_string()),
    })
}

/// The turn of the run of `milestone` that stands here, as [`mine`] reads it.
pub fn held(git: &Git, project: &str, milestone: &str) -> Result<Result<Turn, String>, String> {
    mine(git, &Me::of(project, milestone)?)
}

/// Push HEAD, whose tests passed, to origin's `trunk` while `milestone` holds
/// `turn`. Origin moves both or neither, so a run that another one took for
/// dead never lands under that one's walk. The turn moves to a commit of its
/// own, since a push leaves out a ref that stays where it is, lease and all.
pub fn push_trunk(
    git: &Git,
    dir: &Path,
    project: &str,
    milestone: &str,
    turn: &Turn,
    trunk: &str,
) -> Result<(), String> {
    let head = git.out(&["rev-parse", "HEAD"]).ok_or("HEAD is no commit")?;
    let me = Me::of(project, milestone)?;
    let landing = commit(git, &me, &turn.taken, Some(&head))?;
    let name = branch(project);
    land::push_refs(
        dir,
        &[
            "--atomic",
            &format!("--force-with-lease={name}:{}", turn.sha),
        ],
        &[&format!("HEAD:{trunk}"), &format!("{landing}:{name}")],
    )
}

/// Give up the turn of a milestone that landed. One another run holds is left
/// alone.
pub fn end(git: &Git, project: &str, milestone: &str) -> Result<(), String> {
    match held(git, project, milestone)? {
        Ok(turn) => drop(git, project, &turn),
        Err(_) => Ok(()),
    }
}

fn drop(git: &Git, project: &str, turn: &Turn) -> Result<(), String> {
    let name = branch(project);
    let lease = format!("--force-with-lease={name}:{}", turn.sha);
    claim::push_from(git, &format!(":{name}"), &lease)
}

/// The commit of a turn `me` holds since `taken`.
fn commit(
    git: &Git,
    me: &Me,
    taken: &jiff::Timestamp,
    verified: Option<&str>,
) -> Result<String, String> {
    let taken = taken.to_string();
    let mut fields = vec![
        ("machine", me.machine.as_str()),
        ("run", &me.run),
        ("milestone", &me.milestone),
        ("taken", &taken),
    ];
    fields.extend(verified.map(|sha| ("verified", sha)));
    claim::commit(git, &format!("turn {}", me.project), &fields)
}

pub fn cmd_turn(action: &str) -> i32 {
    let me = match me() {
        Ok(me) => me,
        Err(why) => {
            warn(format!("turn: {why}"));
            return exit::USAGE;
        }
    };
    let git = Git::here();
    let done = match action {
        "give" => give(&git, &me),
        "verify" => verify(&git, &me),
        _ => take(&git, &me),
    };
    done.unwrap_or_else(|why| {
        warn(format!(
            "turn: origin did not answer for {}: {why}",
            me.project
        ));
        exit::FAILED
    })
}

/// Whether a run parked since it took its turn: a parked run starts its turn
/// again from the rebase. A handoff from before the turn is one it came back
/// from. Both times are its own machine's. A run with several milestones goes
/// on with the others while one is parked.
fn parked(project: &str, turn: &Turn) -> bool {
    let is = |slug: &str| {
        memcli::milestone_handoff_at(project, slug)
            .is_some_and(|(at, text)| at > turn.taken && text.trim_start().starts_with("parked:"))
    };
    is(&turn.milestone) && others(project, turn).iter().all(|slug| is(slug))
}

/// Whether the holder's milestone is ticked, and every other it had: it landed,
/// and its run idles at its prompt after a push that gave the turn up did not
/// reach origin.
fn landed(project: &str, turn: &Turn) -> bool {
    let branch = cloud::branch(project, &turn.milestone);
    memcli::roadmap(project).is_some_and(|text| land::ticked_on(&text, project, &branch).is_some())
        && others(project, turn).is_empty()
}

/// The milestones the holder's run still has beside the one its turn names,
/// the one whose branch its group is built on.
fn others(project: &str, turn: &Turn) -> Vec<String> {
    let row = memcli::projects().and_then(|rows| rows.into_iter().find(|row| row.name == project));
    row.map_or(Vec::new(), |row| {
        row.runners
            .into_iter()
            .filter(|run| run.machine == turn.machine && run.id == turn.run && !run.landed)
            .filter_map(|run| run.milestone)
            .filter(|slug| *slug != turn.milestone)
            .collect()
    })
}

/// What a machine says of a run. Only a listing that lacks it, or shows it
/// ended, is dead: every other answer may be a run in the middle of its walk.
enum Run {
    Live,
    Dead,
    Offline,
    Unknown,
}

/// The thread that holds `turn`, from its record in the store: no hub answers
/// for a cloud machine. One whose milestone another thread took up is dead,
/// and so is one past the hours a thread runs, from its record or from this
/// turn, whichever came later: a thread woken the next day may take the turn
/// before its run is recorded again. A handoff says nothing here,
/// since a thread writes its last one right before it lands; a park frees the
/// turn in [`parked`].
fn thread_of(turn: &Turn, project: &str) -> Run {
    let run = memcli::projects()
        .and_then(|rows| rows.into_iter().find(|row| row.name == project))
        .and_then(|row| row.as_cloud_run(&turn.milestone).runner);
    let Some(run) = run else {
        return Run::Unknown;
    };
    if run.id != turn.run {
        return Run::Dead;
    }
    let recorded = run.since.as_deref().and_then(|at| at.parse().ok());
    let seen = recorded.map_or(turn.taken, |at: jiff::Timestamp| at.max(turn.taken));
    match cloud::within(seen, jiff::Timestamp::now()) {
        true => Run::Live,
        false => Run::Dead,
    }
}

/// The holder's run, from amx here or through this machine's local hub.
/// `synced` says whether mem here holds what the store does: an older record
/// may name the thread before the one that holds the turn.
fn run_of(turn: &Turn, me: &Me, synced: bool) -> Run {
    if turn.machine == "cloud" {
        return match synced {
            true => thread_of(turn, &me.project),
            false => Run::Unknown,
        };
    }
    // A device tells a thread nothing of its runs, and a thread's hub calls
    // it offline when the thread is the one cut off, so a thread waits for
    // it as for a live one.
    if me.machine == "cloud" {
        return Run::Live;
    }
    if turn.machine == me.machine {
        return match go::amx_agents() {
            Ok(rows) if rows.iter().any(|r| r.id == turn.run && go::live(r)) => Run::Live,
            Ok(_) => Run::Dead,
            Err(_) => Run::Unknown,
        };
    }
    let machine = device::hub_name(&turn.machine);
    let path = format!("/run?machine={machine}&id={}", turn.run);
    // The hub pings each device and then waits up to 10 s for the one named.
    let answer = device::local_socket()
        .and_then(|hub| device::request(&hub, "GET", &path, "", Duration::from_secs(30)).ok())
        .filter(|(status, _)| status == "200")
        .and_then(|(_, body)| serde_json::from_str::<serde_json::Value>(&body).ok());
    match answer.as_ref().and_then(|doc| doc["state"].as_str()) {
        Some("live") => Run::Live,
        Some("dead") => Run::Dead,
        Some("offline") => Run::Offline,
        _ => Run::Unknown,
    }
}

fn take(git: &Git, me: &Me) -> Result<i32, String> {
    let name = branch(&me.project);
    let mine = commit(git, me, &jiff::Timestamp::now(), None)?;
    // A handoff another machine wrote arrives with a sync. One that cannot
    // reach the store leaves the turn where it is.
    let synced = memcli::sync();
    loop {
        let turn = read(git, &me.project)?;
        let mut from = String::new();
        if let Some(turn) = &turn
            && !parked(&me.project, turn)
            && !landed(&me.project, turn)
        {
            if me.holds(turn) {
                println!("turn: yours");
                return Ok(exit::OK);
            }
            let held = format!("{} {}", turn.machine, turn.run);
            let why = match run_of(turn, me, synced) {
                Run::Dead => {
                    from = format!(", taken from {held}");
                    None
                }
                Run::Live => Some(String::new()),
                Run::Offline => Some(format!("; {} is offline", turn.machine)),
                Run::Unknown => Some("; the hub cannot say whether it runs".to_string()),
            };
            if let Some(why) = why {
                println!("turn: held by {held}{why}");
                return Ok(exit::AGAIN);
            }
        }
        // An empty lease holds only while origin has no such branch.
        let over = turn.as_ref().map_or("", |turn| turn.sha.as_str());
        let lease = format!("--force-with-lease={name}:{over}");
        match claim::push_from(git, &format!("{mine}:{name}"), &lease) {
            Ok(()) => {
                println!("turn: yours{from}");
                return Ok(exit::OK);
            }
            // Refused for a lost race, which the next look names, or for an
            // origin that takes no push.
            Err(why) => {
                let now = read(git, &me.project)?;
                if now.map(|t| t.sha) == turn.map(|t| t.sha) {
                    return Err(why);
                }
            }
        }
    }
}

fn give(git: &Git, me: &Me) -> Result<i32, String> {
    let refused = |by: String| {
        warn(format!("turn: {by}, so {} has none to give", me.run));
        Ok(exit::USAGE)
    };
    let turn = match read(git, &me.project)? {
        None => return refused(format!("nobody holds the turn of {}", me.project)),
        Some(turn) if !me.holds(&turn) => {
            return refused(format!("held by {} {}", turn.machine, turn.run));
        }
        Some(turn) => turn,
    };
    // A run that parks after its rebase leaves its work on origin.
    let pushed = git
        .toplevel()
        .ok_or("not a git checkout".to_string())
        .and_then(|dir| land::push_rebased(git, &dir, &cloud::branch(&me.project, &me.milestone)));
    if let Err(why) = pushed {
        warn(format!("turn: the branch is not pushed: {why}"));
    }
    drop(git, &me.project, &turn)?;
    println!("turn: given up");
    Ok(exit::OK)
}

/// Push the branch, rebased since its last push, then run the project's test
/// command on HEAD and write its sha into the turn, so the landing of that sha
/// does not run it again. A thread may force no push of its own.
fn verify(git: &Git, me: &Me) -> Result<i32, String> {
    let refused = |why: String| {
        warn(format!("turn: {why}"));
        Ok(exit::USAGE)
    };
    let turn = match mine(git, me)? {
        Ok(turn) => turn,
        Err(first) => return refused(first),
    };
    if git.out(&["status", "--porcelain"]).is_some() {
        return refused("commit or drop what is not committed first; a sha is verified".into());
    }
    let (Some(command), Some(here), Some(dir), Some(head)) = (
        memcli::project_choice("verify"),
        memcli::project_current(),
        git.toplevel(),
        git.out(&["rev-parse", "HEAD"]),
    ) else {
        return refused(format!(
            "{} has no test command; `mem project set verify \"<command>\"`",
            me.project
        ));
    };
    if let Err(why) = land::push_rebased(git, &dir, &cloud::branch(&me.project, &me.milestone)) {
        return refused(why);
    }
    if !land::passes(&command, &land::test_folder(&here, &dir)) {
        warn(format!(
            "turn: the tests failed on {head}; fix it, commit, and verify again"
        ));
        return Ok(exit::FAILED);
    }
    let name = branch(&me.project);
    let tested = commit(git, me, &turn.taken, Some(&head))?;
    let lease = format!("--force-with-lease={name}:{}", turn.sha);
    if let Err(why) = claim::push_from(git, &format!("{tested}:{name}"), &lease) {
        return match mine(git, me)? {
            Ok(_) => Err(why),
            Err(first) => refused(first),
        };
    }
    let short = git.out(&["rev-parse", "--short", &head]).unwrap_or(head);
    println!("turn: verified {short}");
    Ok(exit::OK)
}
