//! The SessionStart hooks of the cloud kit, as `cloud/settings-hooks.json`
//! holds them, run by sh with a fake mem first on PATH. A cloud session's
//! start writes `hooks ran: <session> in <project or none>` to workflow's
//! log, so mem shows whether a thread's hooks ran (#R5JGX4HC).

#[path = "../src/scratch.rs"]
mod scratch;

use std::path::Path;
use std::process::{Command, Output};

use scratch::Scratch;
use serde_json::Value;

/// Every SessionStart command, in order.
fn session_start() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cloud/settings-hooks.json");
    let hooks: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    hooks["SessionStart"]
        .as_array()
        .expect("a SessionStart list")
        .iter()
        .flat_map(|e| e["hooks"].as_array().unwrap().iter())
        .map(|h| h["command"].as_str().unwrap().to_string())
        .collect()
}

/// A mem that writes each `log` call's words to mem.log, names the project
/// `cloud_walk` in a folder of that name and none elsewhere, and runs
/// `then` for every call.
fn fake_mem(w: &Scratch, then: &str) -> std::path::PathBuf {
    let log = w.at("mem.log");
    w.script(
        "bin/mem",
        &format!(
            "{then}\n\
             case \"$1\" in\n\
             log) shift; printf '%s\\n' \"$*\" >>'{log}' ;;\n\
             project) case \"$(pwd -P)\" in */cloud_walk) printf 'id    01X\\nname  cloud_walk\\n' ;; \
               *) [ -n \"$MEM_PROJECT\" ] || exit 1; printf 'name  %s\\n' \"$MEM_PROJECT\" ;; esac ;;\n\
             esac",
            log = log.display()
        ),
    );
    w.at("bin")
}

/// Each SessionStart command run by sh in `cwd`, the session id set when
/// given; the outputs in order.
fn start(bin: &Path, cwd: &Path, session: Option<&str>) -> Vec<Output> {
    session_start()
        .iter()
        .map(|command| {
            let mut sh = Command::new("/bin/sh");
            sh.args(["-c", command])
                .current_dir(cwd)
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .env("HOME", "/nonexistent")
                .env_remove("CLAUDE_CODE_REMOTE_SESSION_ID")
                .env_remove("MEM_PROJECT");
            if let Some(id) = session {
                sh.env("CLAUDE_CODE_REMOTE_SESSION_ID", id);
            }
            sh.output().unwrap()
        })
        .collect()
}

/// The lines mem.log holds once it holds `n`, or after 10 s: the hook's
/// write runs on after the hook has returned.
fn logged(w: &Scratch, n: usize) -> Vec<String> {
    let started = std::time::Instant::now();
    loop {
        let lines: Vec<String> = if w.has("mem.log") {
            w.read("mem.log").lines().map(str::to_string).collect()
        } else {
            Vec::new()
        };
        if lines.len() >= n || started.elapsed() > std::time::Duration::from_secs(10) {
            return lines;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn a_cloud_session_start_names_its_session_and_no_project_outside_one() {
    let w = Scratch::new("hooks-ran-none");
    let bin = fake_mem(&w, "");
    let home = w.mkdir("home/user");
    // What a SessionStart hook prints enters the session's context.
    for out in start(&bin, &home, Some("cse_r1test")) {
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
    }
    assert_eq!(
        logged(&w, 1),
        ["--project workflow hooks ran: cse_r1test in none"]
    );
}

/// A session amx or workflow go started names its project in MEM_PROJECT,
/// which mem takes outside any checkout; the line names the cwd's.
#[test]
fn a_session_whose_environment_names_a_project_still_logs_its_cwds() {
    let w = Scratch::new("hooks-ran-mem-project");
    let bin = fake_mem(&w, "");
    let home = w.mkdir("home/user");
    let mut sh = Command::new("/bin/sh");
    let command = session_start().pop().unwrap();
    let out = sh
        .args(["-c", &command])
        .current_dir(&home)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("CLAUDE_CODE_REMOTE_SESSION_ID", "cse_r1test")
        .env("MEM_PROJECT", "workflow")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        logged(&w, 1),
        ["--project workflow hooks ran: cse_r1test in none"]
    );
}

#[test]
fn a_cloud_session_start_in_a_checkout_names_its_project() {
    let w = Scratch::new("hooks-ran-project");
    let bin = fake_mem(&w, "");
    let checkout = w.mkdir("cloud_walk");
    start(&bin, &checkout, Some("cse_r1test"));
    assert_eq!(
        logged(&w, 1),
        ["--project workflow hooks ran: cse_r1test in cloud_walk"]
    );
}

#[test]
fn a_start_and_a_resume_write_a_line_each() {
    let w = Scratch::new("hooks-ran-twice");
    let bin = fake_mem(&w, "");
    let home = w.mkdir("home/user");
    start(&bin, &home, Some("cse_r1test"));
    start(&bin, &home, Some("cse_r1test"));
    let line = "--project workflow hooks ran: cse_r1test in none";
    assert_eq!(logged(&w, 2), [line, line]);
}

/// The same in a Project's thread, where claude.ai sets no session id.
#[test]
fn a_thread_with_no_session_id_of_claude_ais_names_its_own() {
    let w = Scratch::new("hooks-uuid");
    let bin = fake_mem(&w, "");
    for command in session_start() {
        let out = Command::new("/bin/sh")
            .args(["-c", &command])
            .current_dir(w.path())
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", "/nonexistent")
            .env_remove("CLAUDE_CODE_REMOTE_SESSION_ID")
            .env_remove("MEM_PROJECT")
            .env("CLAUDE_CODE_REMOTE", "true")
            .env("CLAUDE_CODE_SESSION_ID", "69661193-5535")
            .output()
            .unwrap();
        assert!(out.status.success());
    }
    let lines = logged(&w, 1);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("hooks ran: 69661193-5535 in ")),
        "{lines:?}"
    );
}

#[test]
fn a_local_session_start_writes_no_line() {
    let w = Scratch::new("hooks-ran-local");
    let bin = fake_mem(&w, "");
    let home = w.mkdir("home/user");
    for out in start(&bin, &home, None) {
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    assert_eq!(logged(&w, 0), Vec::<String>::new());
}

#[test]
fn a_failing_mem_still_lets_the_session_start() {
    let w = Scratch::new("hooks-ran-mem-fails");
    let bin = fake_mem(&w, "echo 'mem: store down' >&2; exit 1");
    let home = w.mkdir("home/user");
    for out in start(&bin, &home, Some("cse_r1test")) {
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
}

/// A fresh cloud VM's first mem replays the store, about 25 s: the start
/// does not wait for it, and the line still lands once mem is done.
#[test]
fn a_slow_mem_never_delays_the_start_and_still_writes_the_line() {
    let w = Scratch::new("hooks-ran-mem-slow");
    let bin = fake_mem(&w, "sleep 2");
    let home = w.mkdir("home/user");
    let command = session_start().pop().unwrap();
    let started = std::time::Instant::now();
    let out = Command::new("/bin/sh")
        .args(["-c", &command])
        .current_dir(&home)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("CLAUDE_CODE_REMOTE_SESSION_ID", "cse_r1test")
        .env_remove("MEM_PROJECT")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert_eq!(
        logged(&w, 1),
        ["--project workflow hooks ran: cse_r1test in none"]
    );
}
