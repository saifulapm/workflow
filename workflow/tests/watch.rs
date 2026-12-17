//! `workflow watch --quiet <duration> <path>...` through the real binary: it
//! exits once no named path has changed for that long.

#[path = "../src/scratch.rs"]
mod scratch;

use std::fs::OpenOptions;
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use scratch::Scratch;

fn spawn(limit: &str, paths: &[&std::path::Path]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["watch", "--quiet", limit])
        .args(paths)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn append(path: &std::path::Path, line: &str) {
    let mut f = OpenOptions::new().append(true).open(path).unwrap();
    writeln!(f, "{line}").unwrap();
}

#[test]
fn an_untouched_file_goes_quiet_after_the_limit() {
    let w = Scratch::new("watch-quiet");
    w.put("walk.log", "step 1\n");
    let file = w.at("walk.log");
    let start = Instant::now();
    let out = spawn("2s", &[&file]).wait_with_output().unwrap();
    let took = start.elapsed();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("quiet 2 s: {}\n", file.display())
    );
    assert!(took >= Duration::from_secs(2), "too soon: {took:?}");
    assert!(took < Duration::from_secs(4), "too late: {took:?}");
}

#[test]
fn a_file_written_every_second_keeps_it_running() {
    let w = Scratch::new("watch-busy");
    w.put("walk.log", "step 1\n");
    let file = w.at("walk.log");
    let mut child = spawn("2s", &[&file]);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_secs(1));
        append(&file, "step");
    }
    let still_running = child.try_wait().unwrap().is_none();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(still_running, "it exited while the file kept changing");
}

#[test]
fn a_link_to_a_file_written_every_second_keeps_it_running() {
    // A background agent's output file is a symlink to its transcript, and
    // the link's own mtime never moves while the agent writes.
    let w = Scratch::new("watch-link");
    w.put("agent.jsonl", "{}\n");
    let file = w.at("agent.jsonl");
    let link = w.at("agent.output");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let mut child = spawn("2s", &[&link]);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_secs(1));
        append(&file, "{}");
    }
    let still_running = child.try_wait().unwrap().is_none();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        still_running,
        "it exited while the linked file kept changing"
    );
}

#[test]
fn a_write_late_in_the_limit_restarts_the_count() {
    let w = Scratch::new("watch-restart");
    w.put("walk.log", "step 1\n");
    let file = w.at("walk.log");
    let start = Instant::now();
    let mut child = spawn("2s", &[&file]);
    thread::sleep(Duration::from_secs(1));
    append(&file, "step 2");
    let out = {
        child.wait().unwrap();
        start.elapsed()
    };
    assert!(out >= Duration::from_millis(2900), "too soon: {out:?}");
}

#[test]
fn a_new_file_in_a_folder_counts_as_a_change() {
    let w = Scratch::new("watch-folder");
    let dir = w.mkdir("scratch");
    let start = Instant::now();
    let mut child = spawn("2s", &[&dir]);
    thread::sleep(Duration::from_secs(1));
    w.put("scratch/new.txt", "hi\n");
    child.wait().unwrap();
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(2900), "too soon: {took:?}");
}

#[test]
fn a_missing_path_exits_2() {
    let w = Scratch::new("watch-missing");
    let gone = w.at("nope");
    let out = spawn("2s", &[&gone]).wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!("watch: no such path: {}\n", gone.display())
    );
}
