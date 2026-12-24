//! A parked session resumes on its own machine once it has every answer it
//! asked for. The runner's local hub checks its runs every 2 s: when every
//! person question the runner's session asked is answered, from any place
//! (Slack, the popup, `mem answer`, the hub web), it hands the session the
//! answers it was not told yet. `runs::resume` then runs `amx resume`, or
//! `workflow go` when amx has lost the session; a live session reads its
//! answers itself.
//!
//! Any other session that asked a person and stopped to wait (a studio make
//! run, a planning sitting) is watched through the open questions and
//! resumed the same way once all its questions are answered (`askers`):
//! never in its place a milestone start, and not when it went on working
//! after the answers.
//!
//! A round that left nothing to look at again is not repeated while mem's
//! store is unchanged: the store is stat'ed, and no mem is started.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use hubpages::live::Runner;
use hubpages::page_home::{ProjectSummary, summary_of};
use serde_json::Value;

use crate::proc::{self, Ended};
use crate::runs;

const MEM_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn mem_json(args: &[&str]) -> Option<Value> {
    let mut command = Command::new("mem");
    command.args(args);
    match proc::output_within(&mut command, MEM_TIMEOUT) {
        Ended::Exited(done) if done.code == Some(0) => serde_json::from_slice(&done.stdout).ok(),
        _ => None,
    }
}

/// Records each run of session `id` here again, which moves its start past
/// the park it was resumed from: that park holds back no stall from then on.
pub fn record_again(project: &str, machine: &str, id: &str) {
    let projects = mem_json(&["projects", "--json"]).unwrap_or_default();
    let summary = projects["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .map(summary_of)
        .find(|s| s.name == project);
    for s in summary.iter().flat_map(ProjectSummary::each_run) {
        if !matches!(&s.runner, Some(run) if run.machine == machine && run.id == id) {
            continue;
        }
        let mut command = Command::new("mem");
        command.args(["project", "set", "runner", machine, id]);
        command.args(["--project", project]);
        if let Some(slug) = s.own_milestone() {
            command.args(["--milestone", slug]);
        }
        if !matches!(proc::output_within(&mut command, MEM_TIMEOUT), Ended::Exited(done) if done.code == Some(0))
        {
            eprintln!("hub: parked: {project}: mem would not record {id} again");
        }
    }
}

fn told_file() -> Option<PathBuf> {
    Some(crate::config::state_home().ok()?.join("hub/told"))
}

/// The question ids each session was told, as `<session> <question>` lines.
fn read_told() -> Option<HashSet<String>> {
    let text = std::fs::read_to_string(told_file()?).ok()?;
    Some(text.lines().map(str::to_string).collect())
}

fn write_told(told: &HashSet<String>) {
    let Some(path) = told_file() else {
        return;
    };
    let mut lines: Vec<&str> = told.iter().map(String::as_str).collect();
    lines.sort();
    let mut body = lines.join("\n");
    body.push('\n');
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&temp, body).and_then(|()| std::fs::rename(&temp, &path)) {
        eprintln!("hub: parked: keeping what was told: {e}");
    }
}

/// The message a resumed session gets: each answer under its question,
/// oldest first.
fn message(asked: &[Value]) -> String {
    let answers: Vec<String> = asked
        .iter()
        .map(|row| {
            format!(
                "#{} {}\nAnswer: {}",
                row["short_id"].as_str().unwrap_or(""),
                row["body"].as_str().unwrap_or(""),
                row["answer"].as_str().unwrap_or(""),
            )
        })
        .collect();
    format!(
        "Saiful answered your questions. Each answer is below; \
         `mem questions` shows them too.\n\n{}",
        answers.join("\n\n")
    )
}

/// How long after a session's last answer it may stop and still not have
/// read it: a make run asks, then stops itself within about a minute, and
/// an answer from the phone can land inside that minute.
const READ_WITHIN_MS: u64 = 120_000;

fn waiting_file() -> Option<PathBuf> {
    Some(crate::config::state_home().ok()?.join("hub/waiting"))
}

/// The sessions seen waiting on an open question, as `<session> <project>`
/// lines, so a restart does not forget one whose last answer came while the
/// hub was down.
fn read_waiting() -> Vec<(String, String)> {
    let Some(text) = waiting_file().and_then(|p| std::fs::read_to_string(p).ok()) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(s, p)| (s.to_string(), p.to_string()))
        .collect()
}

fn write_waiting(waiting: &[(String, String)]) {
    let Some(path) = waiting_file() else {
        return;
    };
    let body: String = waiting.iter().map(|(s, p)| format!("{s} {p}\n")).collect();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let temp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&temp, body).and_then(|()| std::fs::rename(&temp, &path)) {
        eprintln!("hub: parked: keeping the waiting sessions: {e}");
    }
}

/// The time a ULID was made, in ms since the epoch.
fn ulid_ms(id: &str) -> Option<u64> {
    const CROCKFORD: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    if id.len() < 10 {
        return None;
    }
    id[..10].chars().try_fold(0u64, |n, c| {
        Some(n * 32 + CROCKFORD.find(c.to_ascii_uppercase())? as u64)
    })
}

/// What amx says of an asking session: live, stopped at a time (s), gone
/// (or stopped with its folder removed), or nothing (amx could not be asked).
enum Asker {
    Live,
    Stopped(u64),
    Gone,
    Unknown,
}

fn asker(id: &str) -> Asker {
    match crate::fleet::amx_rows() {
        Some(agents) => asker_in(&agents, id),
        None => Asker::Unknown,
    }
}

fn asker_in(agents: &[Value], id: &str) -> Asker {
    let Some(row) = agents.iter().find(|a| a["id"] == id) else {
        return Asker::Gone;
    };
    let ended = row["ended"].as_u64().unwrap_or(0);
    let state = row["state"].as_str().unwrap_or("");
    if ended == 0 && state != "stopped" && state != "failed" {
        Asker::Live
    } else if row["dir"]
        .as_str()
        .is_some_and(|dir| !Path::new(dir).exists())
    {
        // amx keeps the row but refuses to resume it, now and every round.
        Asker::Gone
    } else {
        Asker::Stopped(ended)
    }
}

/// The name mem gives this machine: qshell's machine file
/// (`$XDG_CONFIG_HOME/qshell/machine`, else `~/.config/qshell/machine`), else
/// `uname -n`, as mem's `machine_name` reads it.
fn mem_machine() -> Option<String> {
    let config = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    if let Ok(text) = std::fs::read_to_string(config.join("qshell/machine")) {
        let name = text.trim();
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    let out = Command::new("uname").arg("-n").output().ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !name.is_empty()).then_some(name)
}

/// Sessions that are not a project's runner (a make run, a planning
/// sitting) and stopped to wait for a person. Each round lists the open
/// questions (one mem call) and notes every session of this machine waiting
/// on one; a noted session with no open question left is looked at once its
/// project's questions are read: all answered and stopped no later than
/// READ_WITHIN_MS after the last answer, it is resumed with the answers;
/// stopped later, it acted on them already; still live, it is looked at
/// again next round; gone, its answers stay in mem and no milestone is
/// started in its place.
fn askers(
    machine: &str,
    runners: &HashSet<String>,
    told: &mut HashSet<String>,
    waiting: &mut Vec<(String, String)>,
    seeding: bool,
    live: &mut Vec<String>,
) -> (bool, bool) {
    let Some(open) = mem_json(&["questions", "--json", "--all-projects"]) else {
        return (false, false);
    };
    let rows: Vec<&Value> = open["questions"].as_array().into_iter().flatten().collect();
    // mem stamps a question with its own name for the machine, which is not
    // the hub's tailnet name (mac-mini-m2 against mini).
    let mem_name = mem_machine();
    let mine = |row: &Value| {
        (row["machine"] == machine || mem_name.as_deref().is_some_and(|m| row["machine"] == m))
            && row["audience"] != "orchestrator"
            && row["session"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && !runners.contains(s))
    };
    let mut changed = false;
    let mut settled = true;
    for row in rows.iter().filter(|r| mine(r) && r["answered"] != true) {
        let pair = (
            row["session"].as_str().unwrap_or("").to_string(),
            row["project"].as_str().unwrap_or("").to_string(),
        );
        if !pair.1.is_empty() && !waiting.contains(&pair) {
            waiting.push(pair);
            changed = true;
        }
    }
    let still_open: HashSet<&str> = rows
        .iter()
        .filter(|r| mine(r) && r["answered"] != true)
        .filter_map(|r| r["session"].as_str())
        .collect();
    let mut done = Vec::new();
    for (session, project) in waiting.iter() {
        if still_open.contains(session.as_str()) {
            continue;
        }
        let Some(questions) = mem_json(&["questions", "--json", "--project", project]) else {
            settled = false;
            continue;
        };
        let mut asked: Vec<Value> = questions["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["session"] == session.as_str() && r["audience"] != "orchestrator")
            .cloned()
            .collect();
        if asked.iter().any(|r| r["answered"] != true) {
            continue;
        }
        let key = |r: &Value| format!("{session} {}", r["id"].as_str().unwrap_or(""));
        asked.retain(|r| !told.contains(&key(r)));
        if asked.is_empty() {
            done.push(session.clone());
            continue;
        }
        asked.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let mut handled = seeding;
        if !seeding {
            let last = asked
                .iter()
                .filter_map(|r| r["answer_id"].as_str().and_then(ulid_ms))
                .max();
            match asker(session) {
                // Only its stopping can change this, which `still_live`
                // watches through amx alone.
                Asker::Live => {
                    live.push(session.clone());
                    continue;
                }
                Asker::Unknown => {
                    settled = false;
                    continue;
                }
                Asker::Gone => {
                    eprintln!("hub: parked: {project}: {session} is gone; its answers stay in mem");
                    handled = true;
                }
                Asker::Stopped(ended)
                    if last.is_some_and(|at| ended * 1000 > at + READ_WITHIN_MS) =>
                {
                    eprintln!(
                        "hub: parked: {project}: {session} went on after its answers; not resumed"
                    );
                    handled = true;
                }
                Asker::Stopped(_) => {
                    eprintln!("hub: parked: {project}: every answer is in, resuming {session}");
                    let amx = crate::fleet::amx_bin();
                    handled = runs::succeeds(
                        &runs::bin("WORKFLOW_SYSTEMD_RUN", "systemd-run"),
                        &[
                            "--user",
                            "--scope",
                            "--quiet",
                            &amx,
                            "resume",
                            session,
                            &message(&asked),
                        ],
                    );
                }
            }
        }
        if handled {
            for r in &asked {
                told.insert(key(r));
            }
            done.push(session.clone());
        }
    }
    if !done.is_empty() {
        waiting.retain(|(s, _)| !done.contains(s));
        changed = true;
    }
    if changed {
        write_waiting(waiting);
    }
    (changed, settled)
}

/// One look at this machine's runs. `seeding` notes every answer as told
/// and resumes nothing: answers given before the hub started belong to a
/// park resumed then. None when mem could not list the projects, else
/// whether the round settled: nothing it left would come out otherwise
/// next round unless the store changed or a session in `live` stopped.
fn round(
    machine: &str,
    told: &mut HashSet<String>,
    waiting: &mut Vec<(String, String)>,
    seeding: bool,
    live: &mut Vec<String>,
) -> Option<bool> {
    let projects = mem_json(&["projects", "--json"])?;
    let mut changed = false;
    // Each run with the milestone it is of in a parallel project, where
    // several run; a landed one is nobody's to resume.
    let rows: Vec<ProjectSummary> = projects["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .map(summary_of)
        .collect();
    let runs: Vec<(&ProjectSummary, &Runner)> = rows
        .iter()
        .flat_map(ProjectSummary::each_run)
        .filter_map(|s| Some((s, s.runner.as_ref()?)))
        .filter(|(_, runner)| !runner.id.is_empty())
        .collect();
    let runners: HashSet<String> = runs.iter().map(|(_, r)| r.id.clone()).collect();
    let (told_more, mut settled) = askers(machine, &runners, told, waiting, seeding, live);
    if told_more {
        write_told(told);
    }
    for (s, runner) in runs {
        let (name, session) = (s.name.as_str(), runner.id.as_str());
        if runner.machine != machine {
            continue;
        }
        let Some(questions) = mem_json(&["questions", "--json", "--project", name]) else {
            settled = false;
            continue;
        };
        // An orchestrator's own question from its implementers carries the
        // same amx id, but nobody answers it here.
        let mut asked: Vec<Value> = questions["questions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["session"] == session && row["audience"] != "orchestrator")
            .cloned()
            .collect();
        if asked.is_empty() || asked.iter().any(|row| row["answered"] != true) {
            continue;
        }
        let key = |row: &Value| format!("{session} {}", row["id"].as_str().unwrap_or(""));
        asked.retain(|row| !told.contains(&key(row)));
        if asked.is_empty() {
            continue;
        }
        // mem lists newest first; a ULID sorts in the order it was made.
        asked.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        if !seeding {
            eprintln!("hub: parked: {name}: every answer is in, resuming {session}");
            // Told only once it was handled: amx that could not say is
            // asked again next round.
            if !runs::resume(name, s.own_milestone(), session, &message(&asked)) {
                settled = false;
                continue;
            }
        }
        for row in &asked {
            told.insert(key(row));
        }
        changed = true;
    }
    if changed {
        write_told(told);
    }
    Some(settled)
}

/// Whether amx still shows every one of these sessions live: one `amx ls`,
/// none for no session.
fn still_live(ids: &[String]) -> bool {
    if ids.is_empty() {
        return true;
    }
    let Some(agents) = crate::fleet::amx_rows() else {
        return false;
    };
    ids.iter()
        .all(|id| matches!(asker_in(&agents, id), Asker::Live))
}

/// mem's store, as mem's `Dirs` finds it: `$XDG_DATA_HOME/mem/store`, else
/// `~/.local/share/mem/store`.
fn mem_store() -> Option<PathBuf> {
    let data = match std::env::var_os("XDG_DATA_HOME") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".local/share"),
    };
    Some(data.join("mem/store"))
}

/// A directory written this recently may be written again in the same clock
/// tick, which leaves its stamp as the last look saw it.
const FRESH: Duration = Duration::from_secs(2);

/// The stamps of the store's projects directory, of each project's
/// directory (its project.toml names the runner), of its runs directory (a
/// parallel project's runners) and of every items directory (the questions
/// and their answers): each write mem makes is a
/// rename into one of them. None when the store is not there or a directory
/// was written within FRESH, so the round runs.
fn store_signature() -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let store = mem_store()?;
    let projects = store.join("projects");
    let mut dirs = vec![projects.clone(), store.join("global/items")];
    for entry in std::fs::read_dir(&projects).ok()? {
        let dir = entry.ok()?.path();
        if dir.is_dir() {
            dirs.push(dir.join("items"));
            dirs.push(dir.join("runs"));
            dirs.push(dir);
        }
    }
    dirs.sort();
    let now = SystemTime::now();
    let mut out = String::new();
    for dir in dirs {
        let meta = match std::fs::metadata(&dir) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                out.push_str(&format!("{} -\n", dir.display()));
                continue;
            }
            Err(_) => return None,
        };
        if now
            .duration_since(meta.modified().ok()?)
            .map_or(true, |age| age < FRESH)
        {
            return None;
        }
        out.push_str(&format!(
            "{} {}.{} {}.{}\n",
            dir.display(),
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec()
        ));
    }
    Some(out)
}

/// Checks every 2 s (`HUB_RESUME_CHECK_MS`) for a session of this machine
/// that has all its answers.
pub fn run(machine: String) -> ! {
    let every = std::env::var("HUB_RESUME_CHECK_MS")
        .ok()
        .and_then(|ms| ms.trim().parse().ok())
        .map_or(Duration::from_secs(2), Duration::from_millis);
    let (mut told, mut seeding) = match read_told() {
        Some(told) => (told, false),
        None => (HashSet::new(), true),
    };
    let mut waiting = read_waiting();
    // The store as a settled round last saw it, and the sessions it left
    // live with all their answers.
    let mut settled_at: Option<(String, Vec<String>)> = None;
    loop {
        let seen = store_signature();
        let same = match (&seen, &settled_at) {
            (Some(seen), Some((at, live))) => seen == at && still_live(live),
            _ => false,
        };
        if !same {
            let mut live = Vec::new();
            let settled = round(&machine, &mut told, &mut waiting, seeding, &mut live);
            if settled.is_some() && seeding {
                seeding = false;
                write_told(&told);
            }
            settled_at = match (settled, seen) {
                (Some(true), Some(seen)) => Some((seen, live)),
                _ => None,
            };
        }
        std::thread::sleep(every);
    }
}
