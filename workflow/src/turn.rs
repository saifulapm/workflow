//! `workflow turn`: of the milestones of a project set parallel that run at
//! once, one at a time rebases, tests, deploys staging, walks and lands, so
//! staging is always the trunk plus one milestone. It holds the branch
//! `turn/<project>` on origin, made as a claim is: one commit on an empty
//! tree that names the run.

use crate::claim;
use crate::gitcmd::Git;
use crate::{cloud, exit, machine, memcli, warn};

/// Origin's turn branch of `project`.
fn branch(project: &str) -> String {
    format!("refs/heads/turn/{project}")
}

/// A turn origin holds, and the run it names.
#[derive(Debug)]
struct Turn {
    /// The turn commit, which a change of it leases on.
    sha: String,
    machine: String,
    run: String,
}

/// The run that asks, as its own turn names it.
struct Me {
    project: String,
    milestone: String,
    machine: String,
    run: String,
}

impl Me {
    fn holds(&self, turn: &Turn) -> bool {
        turn.machine == self.machine && turn.run == self.run
    }
}

/// Who holds the turn of `project`; `Err` with git's words when origin
/// cannot be asked.
fn read(git: &Git, project: &str) -> Result<Option<Turn>, String> {
    let name = branch(project);
    // A turn that moves between the listing and the fetch is read again.
    for _ in 0..3 {
        let listed = git.capture(&["ls-remote", "origin", &name]);
        if !listed.ok {
            return Err(claim::reason(&listed.stderr));
        }
        let text = listed.text();
        let Some(sha) = text.split_whitespace().next() else {
            return Ok(None);
        };
        let held = claim::message(git, &name, sha).and_then(|message| {
            Some(Turn {
                sha: sha.to_string(),
                machine: claim::field(&message, "machine")?,
                run: claim::field(&message, "run")?,
            })
        });
        if held.is_some() {
            return Ok(held);
        }
    }
    Err(format!("origin's turn/{project} names no run"))
}

/// The run standing here: the milestone `workflow go` named it for, else the
/// one its branch builds, and its amx id or cloud session.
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
    let set = |key| std::env::var(key).ok().filter(|v: &String| !v.is_empty());
    let milestone = set("MEM_MILESTONE")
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
        project,
        milestone,
        machine,
        run,
    })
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

fn take(git: &Git, me: &Me) -> Result<i32, String> {
    let name = branch(&me.project);
    let mine = claim::commit(
        git,
        &format!("turn {}", me.project),
        &[
            ("machine", &me.machine),
            ("run", &me.run),
            ("milestone", &me.milestone),
        ],
    )?;
    loop {
        match read(git, &me.project)? {
            Some(turn) if me.holds(&turn) => {}
            Some(turn) => {
                println!("turn: held by {} {}", turn.machine, turn.run);
                return Ok(exit::AGAIN);
            }
            None => {
                // An empty lease holds only while origin has no such branch.
                let lease = format!("--force-with-lease={name}:");
                if let Err(why) = claim::push_from(git, &format!("{mine}:{name}"), &lease) {
                    // Refused for a lost race, which the next look names, or
                    // for an origin that takes no push.
                    if read(git, &me.project)?.is_none() {
                        return Err(why);
                    }
                    continue;
                }
            }
        }
        println!("turn: yours");
        return Ok(exit::OK);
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
    let name = branch(&me.project);
    let lease = format!("--force-with-lease={name}:{}", turn.sha);
    claim::push_from(git, &format!(":{name}"), &lease)?;
    println!("turn: given up");
    Ok(exit::OK)
}
