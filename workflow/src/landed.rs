//! How far a replica of the store must be to hold every tick of a project set
//! parallel: the store's number of its last landing's tick, kept on origin in
//! the branch `landed/<project>`, made as a claim is. A claim that is gone
//! says a milestone landed or never ran, and a tick reaches another machine
//! only when its hub brings it; a milestone that reads open at that number or
//! past it was opened again on purpose.

use std::time::{Duration, Instant};

use crate::claim;
use crate::gitcmd::Git;
use crate::memcli;

fn branch(project: &str) -> String {
    format!("refs/heads/landed/{project}")
}

/// Origin's record: its commit, and the write it names. `None` while no
/// milestone of `project` has landed.
fn read(git: &Git, project: &str) -> Result<Option<(String, u64)>, String> {
    let name = branch(project);
    let Some((sha, message)) = claim::read(git, &name)? else {
        return Ok(None);
    };
    let write = claim::field(&message, "write").and_then(|n| n.parse().ok());
    write
        .map(|write| Some((sha, write)))
        .ok_or_else(|| format!("origin's landed/{project} names no write"))
}

/// Record that the ticks of `project` reach up to `write` of the store.
pub fn record(git: &Git, project: &str, write: u64) -> Result<(), String> {
    let name = branch(project);
    let mine = claim::commit(
        git,
        &format!("landed {project}"),
        &[("write", &write.to_string())],
    )?;
    loop {
        let before = read(git, project)?;
        if before.as_ref().is_some_and(|(_, at)| *at >= write) {
            return Ok(());
        }
        let held = before.as_ref().map_or("", |(sha, _)| sha.as_str());
        let lease = format!("--force-with-lease={name}:{held}");
        match claim::push_from(git, &format!("{mine}:{name}"), &lease) {
            Ok(()) => return Ok(()),
            // Another landing recorded its own first, or origin takes none.
            Err(why) if read(git, project)? == before => return Err(why),
            Err(_) => {}
        }
    }
}

/// Wait until this machine's replica holds the tick of every landing origin
/// records, for as long as `mem sync` waits for the store; `Err` with how far
/// each is when it does not get there.
pub fn arrived(git: &Git, project: &str) -> Result<(), String> {
    let last = read(git, project)?.map(|(_, write)| write);
    let wait = std::env::var("MEM_SYNC_WAIT_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .unwrap_or(10_000);
    let until = Instant::now() + Duration::from_millis(wait);
    loop {
        let at = memcli::in_step()?;
        let here = at.seq.unwrap_or(0);
        match last {
            Some(last) if here < last => {
                if Instant::now() >= until {
                    return Err(format!(
                        "a landing of {project} is write {last} of the store, and mem here is at {here}"
                    ));
                }
            }
            _ => return Ok(()),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
