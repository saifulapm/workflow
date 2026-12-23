//! The commands the hub web leaves for this machine, as the store hands
//! them over the sharing socket: Start, Resume and the rest that workflow
//! agent ran. Each runs once, here, in a scope of its own, and is answered
//! `done` so the store forgets it. The store sends a command again with each
//! report until it hears done, so the ids already run are kept on disk and
//! only answered again.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use hubpages::host::Command as Job;
use serde_json::{Value, json};

use crate::proc::{self, Ended};
use crate::{fleet, parked};

/// How many run ids are remembered: far more than ever wait at once.
const KEEP_DONE: usize = 500;

/// How long `amx ls` or `amx send` may take.
const AMX_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) fn bin(var: &str, default: &str) -> String {
    match std::env::var(var) {
        Ok(v) if !v.is_empty() => v,
        _ => default.to_string(),
    }
}

/// The done frames waiting for the socket.
static DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The worker's queue, once `start` has run.
static QUEUE: OnceLock<Sender<(String, Job)>> = OnceLock::new();

/// This machine's runner name, as `start` was given it: a cmd frame names
/// the machine to run it, and asking tailscale again for each would hold
/// the socket's thread on a wedged tailscaled.
static MACHINE: OnceLock<String> = OnceLock::new();

/// The done frames to send, taken.
pub fn dones() -> Vec<String> {
    std::mem::take(&mut *DONE.lock().unwrap_or_else(|e| e.into_inner()))
}

fn say_done(id: &str, machine: &str) {
    let frame = json!({"t":"done","id":id,"machine":machine}).to_string();
    DONE.lock().unwrap_or_else(|e| e.into_inner()).push(frame);
}

fn done_file() -> Option<PathBuf> {
    Some(crate::config::state_home().ok()?.join("hub/commands-done"))
}

fn ran_before(id: &str) -> bool {
    done_file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .is_some_and(|text| text.lines().any(|line| line == id))
}

/// Notes `id` as taken before it runs: a hub killed mid-run must not run it
/// twice; the store's resend then only hears done.
fn mark_ran(id: &str) {
    let Some(path) = done_file() else {
        return;
    };
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut ids: VecDeque<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    ids.push_back(id);
    while ids.len() > KEEP_DONE {
        ids.pop_front();
    }
    let mut body = ids.into_iter().collect::<Vec<_>>().join("\n");
    body.push('\n');
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temp = path.with_extension("tmp");
    let kept = std::fs::write(&temp, body).and_then(|()| std::fs::rename(&temp, &path));
    if let Err(e) = kept {
        eprintln!("hub: commands: keeping {id} as run: {e}");
    }
}

/// Starts the worker that runs commands one at a time, so a slow one never
/// holds up the socket.
pub fn start(machine: String) {
    let (tx, rx) = channel::<(String, Job)>();
    if QUEUE.set(tx).is_err() {
        return;
    }
    let _ = MACHINE.set(machine.clone());
    let spawned = std::thread::Builder::new()
        .name("hub-commands".to_string())
        .spawn(move || {
            for (id, job) in rx {
                if !ran_before(&id) {
                    mark_ran(&id);
                    run(&job);
                }
                say_done(&id, &machine);
            }
        });
    if let Err(e) = spawned {
        eprintln!("hub: commands: starting the worker: {e}");
    }
}

/// Takes one cmd frame from the store: queued when it names this machine,
/// left alone otherwise (another machine's hub runs it).
pub fn take(frame: &str) {
    let Some(queue) = QUEUE.get() else {
        return;
    };
    let Ok(message) = serde_json::from_str::<Value>(frame) else {
        return;
    };
    let (Some(id), Some(machine)) = (message["id"].as_str(), message["machine"].as_str()) else {
        return;
    };
    if MACHINE.get().map(String::as_str) != Some(machine) {
        return;
    }
    match serde_json::from_value::<Job>(message["command"].clone()) {
        Ok(job) => {
            eprintln!("hub: commands: took {id}");
            let _ = queue.send((id.to_string(), job));
        }
        Err(e) => {
            // One this hub cannot read is answered, so it stops coming back.
            eprintln!("hub: commands: skipping {id}: {e}");
            say_done(id, machine);
        }
    }
}

/// Runs `program args` and says whether it exited 0. Every caller is a
/// systemd-run scope that starts workflow or amx, which need what the user's
/// shell has (mise's shims), so it runs with the user manager's PATH, not the
/// hub unit's pinned one.
pub(crate) fn succeeds(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .env("PATH", crate::device::user_path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// `workflow go` in a scope of its own, so stopping the hub's unit never
/// stops the orchestrator it started. In a parallel project it starts the
/// `milestone` named, which others may run beside, and not the next ready.
pub fn start_project(project: &str, milestone: Option<&str>) -> bool {
    let mut args = vec!["--user", "--scope", "--quiet", "workflow", "go", project];
    if let Some(slug) = milestone {
        args.extend(["--milestone", slug, "--beside"]);
    }
    let ok = succeeds(&bin("WORKFLOW_SYSTEMD_RUN", "systemd-run"), &args);
    let what = milestone.map(|slug| format!(" {slug}")).unwrap_or_default();
    eprintln!(
        "hub: commands: start {project}{what}: {}",
        if ok { "started" } else { "failed" }
    );
    ok
}

/// What amx says of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    Live,
    Stopped,
    /// amx does not list it: it is gone.
    Gone,
    /// amx could not be asked, which says nothing about the session.
    Unknown,
}

pub fn session(id: &str) -> Session {
    let Some(agents) = fleet::agents() else {
        return Session::Unknown;
    };
    let Some(row) = agents.iter().find(|a| a["id"] == id) else {
        return Session::Gone;
    };
    let ended = row["ended"].as_i64().unwrap_or(0);
    let state = row["state"].as_str().unwrap_or("");
    if ended == 0 && state != "stopped" && state != "failed" {
        Session::Live
    } else {
        Session::Stopped
    }
}

/// Resumes session `id` with `message` once it has stopped; starts the
/// project afresh when amx has lost it, or its `milestone` in a parallel
/// one. A live session reads its answers itself. False when amx could not
/// say, so nothing was done and the caller tries again: a session amx merely
/// failed to list must not lose its answers to a fresh start.
pub fn resume(project: &str, milestone: Option<&str>, id: &str, message: &str) -> bool {
    match session(id) {
        Session::Live => eprintln!("hub: commands: resume {id}: live, it reads its answers itself"),
        Session::Stopped => {
            let amx = fleet::amx_bin();
            let ok = succeeds(
                &bin("WORKFLOW_SYSTEMD_RUN", "systemd-run"),
                &["--user", "--scope", "--quiet", &amx, "resume", id, message],
            );
            if ok {
                eprintln!("hub: commands: resume {id}: resumed");
                if let Some(machine) = MACHINE.get().cloned().or_else(fleet::runner_name) {
                    parked::record_again(project, &machine, id);
                }
            } else {
                eprintln!("hub: commands: resume {id}: amx failed, start {project}");
                start_project(project, milestone);
            }
        }
        Session::Gone => {
            eprintln!("hub: commands: resume {id}: session gone, start {project}");
            start_project(project, milestone);
        }
        Session::Unknown => {
            eprintln!("hub: commands: resume {id}: amx cannot say, trying later");
            return false;
        }
    }
    true
}

fn run(job: &Job) {
    match job {
        // The replica is the store's own copy now: nothing to sync.
        Job::Sync => {}
        // An older hub web may still send `cloud`; the Claude Project starts
        // every cloud run, so no device does.
        Job::Start {
            project,
            cloud: true,
            ..
        } => {
            eprintln!(
                "hub: commands: start {project}: refused, the Claude Project carries every cloud run"
            );
        }
        Job::Start {
            project, milestone, ..
        } => {
            start_project(project, milestone.as_deref());
        }
        Job::Resume {
            project,
            id,
            message,
            milestone,
        } => {
            resume(project, milestone.as_deref(), id, message);
        }
        Job::FollowUp {
            project,
            id,
            message,
        } => {
            if session(id) != Session::Live {
                resume(project, None, id, message);
                return;
            }
            let mut command = Command::new(fleet::amx_bin());
            command.args(["send", id, message]);
            let sent = matches!(
                proc::output_within(&mut command, AMX_TIMEOUT),
                Ended::Exited(done) if done.code == Some(0)
            );
            eprintln!(
                "hub: commands: follow-up {id}: {}",
                if sent { "sent" } else { "failed" }
            );
        }
        Job::Notify { title, body } => {
            if !succeeds(
                &bin("WORKFLOW_NOTIFY_SEND", "notify-send"),
                &["-a", "workflow", title, body],
            ) {
                eprintln!("hub: commands: notify-send could not show {title:?}");
            }
        }
    }
}

/// When each project, or one milestone of it, was last resumed from a
/// Resume tap, so a second tap on the same button starts no second
/// orchestrator.
static RESUMED: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());

/// How long after a resume another for the same project is refused.
const RESUME_AGAIN_AFTER: Duration = Duration::from_secs(60);

/// A Resume tap on a stall: `workflow go <project>` here, of the `milestone`
/// that stalled in a parallel project, when this machine is its runner and
/// it is stalled by the bell's own rule (so a finished orchestrator idle in
/// amx does not count as running, and a run that has parked since is left to
/// its answers). The HTTP status says how it went: 200 started, 404 not a run
/// of this machine, 409 not stalled (or resumed a moment ago), 502 mem or amx
/// could not say, or the start failed.
pub fn resume_stalled(project: &str, milestone: Option<&str>) -> u16 {
    let Some(machine) = MACHINE.get().cloned().or_else(fleet::runner_name) else {
        return 404;
    };
    let milestone = match crate::stalls::standing(&machine, project, milestone) {
        crate::stalls::Standing::NotHere => return 404,
        crate::stalls::Standing::NotStalled => return 409,
        crate::stalls::Standing::Unknown => return 502,
        crate::stalls::Standing::Stalled(milestone) => milestone,
    };
    let milestone = milestone.as_deref();
    let key = format!("{project} {}", milestone.unwrap_or_default());
    let mut resumed = RESUMED.lock().unwrap_or_else(|e| e.into_inner());
    resumed.retain(|(_, at)| at.elapsed() < RESUME_AGAIN_AFTER);
    if resumed.iter().any(|(k, _)| *k == key) {
        return 409;
    }
    if !start_project(project, milestone) {
        return 502;
    }
    resumed.push((key, std::time::Instant::now()));
    200
}
