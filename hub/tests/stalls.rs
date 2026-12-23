//! The runner's local hub rings the Slack DM once when its run stalls, with
//! a Resume button, and once when a milestone it ran lands. A fixture `mem`
//! and `amx` stand in for the store and the sessions; a fake Web API records
//! each post.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Hub, TempDir, fixture_bin, fixture_mem, wait_for};
use serde_json::{Value, json};

const PEER_TOKEN: &str = "peer-token-for-tests-0123456789abcdef";
const SESSION: &str = "walk01-w2";

/// A Slack Web API that records the body of each chat.postMessage.
fn fake_slack() -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}/api", listener.local_addr().unwrap());
    let posts = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&posts);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            answer(stream, &recorded);
        }
    });
    (api, posts)
}

fn answer(mut stream: TcpStream, posts: &Mutex<Vec<Value>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let path = line.split(' ').nth(1).unwrap_or("").to_string();
    let mut length = 0;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let reply = if path == "/api/chat.postMessage" {
        posts
            .lock()
            .unwrap()
            .push(serde_json::from_slice(&body).unwrap());
        r#"{"ok":true,"channel":"D0DM","ts":"1700000000.000100"}"#
    } else {
        r#"{"ok":false,"error":"unknown_method"}"#
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
        reply.len()
    );
}

fn bins(dir: &TempDir) -> PathBuf {
    let bin = dir.join("bin");
    fixture_mem(
        &bin,
        &format!(
            "case \"$1 $2\" in\n\
             'projects --json') cat '{projects}' ;;\n\
             'handoff --project') cat '{handoff}' ;;\n\
             'roadmap --project') cat '{roadmap}' ;;\n\
             'questions --json') echo '{{\"questions\":[]}}' ;;\n\
             esac",
            projects = dir.join("projects.json").display(),
            handoff = dir.join("handoff.json").display(),
            roadmap = dir.join("roadmap.json").display(),
        ),
    );
    fixture_bin(
        &bin,
        "amx",
        &format!(
            "[ \"$1 $2\" = 'ls --json' ] && cat '{}'",
            dir.join("amx.json").display()
        ),
    );
    bin
}

/// walk01 on an approved roadmap, its runner `machine` running `SESSION`
/// on milestone `open` of three, `done` ticked.
fn set_project(dir: &TempDir, machine: &str, open: Option<&str>, done: u64, paused: bool) {
    let row = json!({
        "name": "walk01", "checkouts": ["/x"], "roadmap_status": "approved",
        "milestone": open, "milestones_done": done, "milestones_total": 3,
        "paused": if paused { json!("2026-10-16T00:00:00Z by hub") } else { Value::Null },
        "runner": {"machine": machine, "id": SESSION, "milestone": null,
                   "since": "2026-10-16T00:00:00Z"},
    });
    std::fs::write(
        dir.join("projects.json"),
        json!({ "projects": [row] }).to_string(),
    )
    .unwrap();
}

fn set_live(dir: &TempDir, live: bool) {
    let row = if live {
        json!({"id": SESSION, "state": "running", "ended": 0, "created": 5})
    } else {
        json!({"id": SESSION, "state": "stopped", "ended": 9, "created": 5})
    };
    std::fs::write(dir.join("amx.json"), json!([row]).to_string()).unwrap();
}

fn set_handoff(dir: &TempDir, body: &str) {
    std::fs::write(
        dir.join("handoff.json"),
        json!({ "body": body }).to_string(),
    )
    .unwrap();
}

fn spawn(dir: &TempDir, bin: &Path, api: &str, after_ms: &str) -> Hub {
    spawn_with(dir, bin, api, after_ms, &[])
}

fn spawn_with(dir: &TempDir, bin: &Path, api: &str, after_ms: &str, more: &[(&str, &str)]) -> Hub {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let socket = dir.join("local.sock");
    let mut env = vec![
        ("HUB_PEER_TOKEN", PEER_TOKEN),
        ("HUB_LOCAL_SOCKET", socket.to_str().unwrap()),
        ("WORKFLOW_MACHINE", "mini"),
        ("HUB_STALL_CHECK_MS", "100"),
        ("HUB_STALL_AFTER_MS", after_ms),
        ("SLACK_BOT_TOKEN", "xoxb-test"),
        ("SLACK_APP_TOKEN", "xapp-test"),
        ("SLACK_USER_ID", "U0SAIFUL"),
        ("SLACK_API_URL", api),
    ];
    env.extend(more);
    Hub::spawn_env(&home, &[bin], &["local", "--port", "0"], &env)
}

fn posts_saying(posts: &Mutex<Vec<Value>>, what: &str) -> Vec<Value> {
    posts
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p["text"].as_str().is_some_and(|t| t.contains(what)))
        .cloned()
        .collect()
}

/// A stalled run on this machine, the hub started on it.
fn stalled(dir: &TempDir, after_ms: &str) -> (Hub, Arc<Mutex<Vec<Value>>>) {
    let bin = bins(dir);
    set_project(dir, "mini", Some("w2"), 1, false);
    set_live(dir, false);
    set_handoff(dir, "Next: w2.");
    let (api, posts) = fake_slack();
    (spawn(dir, &bin, &api, after_ms), posts)
}

#[test]
fn a_stall_that_lasts_posts_once_with_a_resume_button() {
    let dir = TempDir::new("stall-once");
    let (_hub, posts) = stalled(&dir, "500");
    wait_for("the stall post", Duration::from_secs(5), || {
        !posts_saying(&posts, "stalled").is_empty()
    });
    // It lasts many more rounds, and still rings once.
    std::thread::sleep(Duration::from_millis(1500));
    let rung = posts_saying(&posts, "stalled");
    assert_eq!(rung.len(), 1, "{rung:?}");
    let post = &rung[0];
    assert_eq!(post["text"], "walk01 stalled on mini");
    assert_eq!(post["channel"], "U0SAIFUL");
    let button = &post["blocks"][1]["elements"][0];
    assert_eq!(button["text"]["text"], "Resume");
    let value: Value = serde_json::from_str(button["value"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&value["k"], &value["m"], &value["p"]),
        (&json!("resume"), &json!("mini"), &json!("walk01"))
    );
    // The hub to pass a tap to, as peers reach it.
    assert!(
        value["h"].as_str().is_some_and(|h| !h.is_empty()),
        "{value}"
    );
}

/// A cloud session has no amx: the thread is its run. Its hub runs no stall
/// bell, so it never asks amx, and never says every round that it cannot.
#[test]
fn a_cloud_session_runs_no_stall_bell() {
    let dir = TempDir::new("stall-cloud");
    let bin = bins(&dir);
    let calls = dir.join("amx.calls");
    fixture_bin(
        &bin,
        "amx",
        &format!("echo \"$*\" >> '{}'", calls.display()),
    );
    set_project(&dir, "mini", Some("w2"), 1, false);
    set_handoff(&dir, "Next: w2.");
    let (api, posts) = fake_slack();
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let socket = dir.join("local.sock");
    let _hub = Hub::spawn_env(
        &home,
        &[&bin],
        &["local", "--port", "0"],
        &[
            ("HUB_PEER_TOKEN", PEER_TOKEN),
            ("HUB_LOCAL_SOCKET", socket.to_str().unwrap()),
            ("WORKFLOW_MACHINE", "mini"),
            ("CLAUDE_CODE_REMOTE_SESSION_ID", "cse_walk"),
            ("HUB_STALL_CHECK_MS", "100"),
            ("HUB_STALL_AFTER_MS", "0"),
            ("SLACK_BOT_TOKEN", "xoxb-test"),
            ("SLACK_APP_TOKEN", "xapp-test"),
            ("SLACK_USER_ID", "U0SAIFUL"),
            ("SLACK_API_URL", &api),
        ],
    );
    std::thread::sleep(Duration::from_millis(1200));
    assert!(
        !calls.exists(),
        "amx was asked: {:?}",
        std::fs::read_to_string(&calls)
    );
    assert!(posts_saying(&posts, "stalled").is_empty());
}

#[test]
fn a_stall_waits_its_grace_before_ringing() {
    let dir = TempDir::new("stall-grace");
    let (_hub, posts) = stalled(&dir, "60000");
    std::thread::sleep(Duration::from_millis(1200));
    assert!(posts_saying(&posts, "stalled").is_empty());
}

#[test]
fn a_run_that_comes_back_and_stalls_again_rings_again() {
    let dir = TempDir::new("stall-again");
    let (_hub, posts) = stalled(&dir, "300");
    wait_for("the stall post", Duration::from_secs(5), || {
        !posts_saying(&posts, "stalled").is_empty()
    });
    set_live(&dir, true);
    std::thread::sleep(Duration::from_millis(500));
    set_live(&dir, false);
    wait_for("the second stall post", Duration::from_secs(5), || {
        posts_saying(&posts, "stalled").len() >= 2
    });
}

#[test]
fn a_paused_or_parked_project_or_another_machines_run_rings_no_stall() {
    for (case, machine, paused, handoff) in [
        ("paused", "mini", true, "Next: w2."),
        ("parked", "mini", false, "parked: waiting on #Q1"),
        ("nuc's", "nuc", false, "Next: w2."),
    ] {
        let dir = TempDir::new(&format!("stall-none-{}", case.trim_end_matches("'s")));
        let bin = bins(&dir);
        set_project(&dir, machine, Some("w2"), 1, paused);
        set_live(&dir, false);
        set_handoff(&dir, handoff);
        let (api, posts) = fake_slack();
        let _hub = spawn(&dir, &bin, &api, "200");
        std::thread::sleep(Duration::from_millis(1200));
        assert!(posts_saying(&posts, "stalled").is_empty(), "{case}");
    }
}

/// The hub restarted in the middle of a stall it rang already.
#[test]
fn a_stall_rung_before_a_restart_is_not_rung_again() {
    let dir = TempDir::new("stall-restart");
    let (hub, posts) = stalled(&dir, "200");
    wait_for("the stall post", Duration::from_secs(5), || {
        !posts_saying(&posts, "stalled").is_empty()
    });
    // The post reaches Slack before the hub saves that it rang.
    let rung = dir.join("home/state/hub/rung");
    wait_for("the rung stall on disk", Duration::from_secs(5), || {
        std::fs::read_to_string(&rung).is_ok_and(|t| t.contains("stalled "))
    });
    drop(hub);
    let (api, again) = fake_slack();
    let _hub = spawn(&dir, &dir.join("bin"), &api, "200");
    std::thread::sleep(Duration::from_millis(1200));
    assert!(posts_saying(&again, "stalled").is_empty());
}

#[test]
fn a_milestone_this_machine_ran_posts_once_when_it_lands() {
    let dir = TempDir::new("landed");
    let bin = bins(&dir);
    set_project(&dir, "mini", Some("w2"), 1, false);
    set_live(&dir, true);
    set_handoff(&dir, "Next: w2.");
    let (api, posts) = fake_slack();
    let _hub = spawn(&dir, &bin, &api, "60000");
    std::thread::sleep(Duration::from_millis(500));
    assert!(posts_saying(&posts, "landed").is_empty());
    // The orchestrator ticks w2, and the next one starts on the nuc.
    set_project(&dir, "nuc", Some("w3"), 2, false);
    wait_for("the landed post", Duration::from_secs(5), || {
        !posts_saying(&posts, "landed").is_empty()
    });
    std::thread::sleep(Duration::from_millis(800));
    let rung = posts_saying(&posts, "landed");
    assert_eq!(rung.len(), 1, "{rung:?}");
    assert_eq!(rung[0]["text"], "walk01: w2 landed on mini");
}

#[test]
fn the_last_milestone_landing_posts_too() {
    let dir = TempDir::new("landed-last");
    let bin = bins(&dir);
    set_project(&dir, "mini", Some("w3"), 2, false);
    set_live(&dir, true);
    set_handoff(&dir, "Next: w3.");
    let (api, posts) = fake_slack();
    let _hub = spawn(&dir, &bin, &api, "60000");
    std::thread::sleep(Duration::from_millis(500));
    set_project(&dir, "mini", None, 3, false);
    wait_for("the landed post", Duration::from_secs(5), || {
        !posts_saying(&posts, "landed").is_empty()
    });
    assert_eq!(
        posts_saying(&posts, "landed")[0]["text"],
        "walk01: w3 landed on mini"
    );
}

/// walk01 carried to the cloud by `carrier`, open on `open`, its cloud
/// runner on `runner_milestone` since 08:00 and a handoff at `handoff_at`
/// saying `handoff`. A fixture systemd-run logs what the hub starts.
fn carried(
    dir: &TempDir,
    carrier: &str,
    open: &str,
    runner_milestone: &str,
    handoff_at: Option<&str>,
    handoff: &str,
) -> PathBuf {
    let bin = bins(dir);
    fixture_bin(
        &bin,
        "systemd-run",
        &format!("echo \"$*\" >>'{}'", dir.join("started.log").display()),
    );
    let since = jiff::Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_hours(2))
        .unwrap();
    let at = handoff_at.map(|_| {
        jiff::Timestamp::now()
            .checked_sub(jiff::SignedDuration::from_hours(1))
            .unwrap()
            .to_string()
    });
    let row = json!({
        "name": "walk01", "checkouts": ["/x"], "roadmap_status": "approved",
        "milestone": open, "milestones_done": 1, "milestones_total": 3,
        "paused": null, "cloud": carrier, "handoff_at": at,
        "runner": {"machine": "cloud", "id": "session_01Carried",
                   "milestone": runner_milestone, "since": since.to_string()},
    });
    std::fs::write(
        dir.join("projects.json"),
        json!({ "projects": [row] }).to_string(),
    )
    .unwrap();
    std::fs::write(dir.join("amx.json"), "[]").unwrap();
    set_handoff(dir, handoff);
    bin
}

fn started(dir: &TempDir) -> Vec<String> {
    std::fs::read_to_string(dir.join("started.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The Claude Project carries every cloud run now: a project naming this
/// machine as its carrier, with a cloud run landed, starts nothing here.
#[test]
fn a_milestone_landed_in_the_cloud_starts_nothing_here() {
    let dir = TempDir::new("carry-gone");
    let bin = carried(&dir, "mini", "w2", "w1", Some("now"), "Next: w2.");
    let (api, _posts) = fake_slack();
    let _hub = spawn(&dir, &bin, &api, "60000");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(started(&dir).is_empty(), "{:?}", started(&dir));
}

/// One running milestone of walk01 as mem lists it.
fn run_of(slug: &str, machine: &str, handoff: &str) -> Value {
    json!({"machine": machine, "id": format!("walk01-{slug}"), "milestone": slug,
           "since": "2026-12-20T00:00:00Z", "landed": false, "plan_ticked": 1,
           "plan_total": 5, "handoff": handoff, "handoff_at": null})
}

/// walk01 set parallel with `runs`, the milestones in `ticked` ticked and
/// amx listing each session of `amx` as `(slug, live)`. The project's newest
/// handoff is a parked one, which is no run's of these.
fn set_parallel(dir: &TempDir, runs: &[Value], ticked: &[&str], amx: &[(&str, bool)]) {
    let row = json!({
        "name": "walk01", "checkouts": ["/x"], "roadmap_status": "approved",
        "milestone": "m55-b", "milestones_done": ticked.len(), "milestones_total": 4,
        "paused": null, "parallel": true, "runner": null, "runners": runs,
    });
    let roadmap: String = ["m55-b", "m56-a", "m57-a", "m58-a"]
        .iter()
        .map(|slug| {
            let tick = if ticked.contains(slug) { "x" } else { " " };
            format!("- [{tick}] {slug} Title\n")
        })
        .collect();
    let agents: Vec<Value> = amx
        .iter()
        .map(|(slug, live)| {
            let state = if *live { "working" } else { "stopped" };
            json!({"id": format!("walk01-{slug}"), "state": state, "ended": 0, "created": 5})
        })
        .collect();
    // Renamed into place, so no round reads half a file.
    for (name, text) in [
        ("roadmap.json", json!({"text": roadmap}).to_string()),
        ("amx.json", json!(agents).to_string()),
        ("projects.json", json!({"projects": [row]}).to_string()),
    ] {
        let staged = dir.join(&format!(".{name}"));
        std::fs::write(&staged, text).unwrap();
        std::fs::rename(&staged, dir.join(name)).unwrap();
    }
    set_handoff(dir, "parked: another milestone's");
}

#[test]
fn one_dead_milestone_beside_a_live_one_rings_once_by_its_name() {
    let dir = TempDir::new("stall-par");
    let bin = bins(&dir);
    let runs = [
        run_of("m55-b", "mini", ""),
        run_of("m56-a", "mini", "t1 done"),
    ];
    set_parallel(&dir, &runs, &[], &[("m55-b", true), ("m56-a", false)]);
    let (api, posts) = fake_slack();
    let _hub = spawn(&dir, &bin, &api, "300");
    wait_for("the stall post", Duration::from_secs(5), || {
        !posts_saying(&posts, "stalled").is_empty()
    });
    std::thread::sleep(Duration::from_millis(1200));
    let rung = posts_saying(&posts, "stalled");
    assert_eq!(rung.len(), 1, "{rung:?}");
    assert_eq!(rung[0]["text"], "walk01: m56-a stalled on mini");
    let button = &rung[0]["blocks"][1]["elements"][0];
    let value: Value = serde_json::from_str(button["value"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&value["p"], &value["s"]),
        (&json!("walk01"), &json!("m56-a"))
    );
}

/// Two that die each ring, once each.
#[test]
fn each_of_two_dead_milestones_rings() {
    let dir = TempDir::new("stall-par-two");
    let bin = bins(&dir);
    let runs = [run_of("m55-b", "mini", ""), run_of("m56-a", "mini", "")];
    set_parallel(&dir, &runs, &[], &[("m55-b", false), ("m56-a", false)]);
    let (api, posts) = fake_slack();
    let _hub = spawn(&dir, &bin, &api, "300");
    wait_for("both stall posts", Duration::from_secs(5), || {
        posts_saying(&posts, "stalled").len() >= 2
    });
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(posts_saying(&posts, "m55-b stalled").len(), 1);
    assert_eq!(posts_saying(&posts, "m56-a stalled").len(), 1);
}

#[test]
fn a_parked_landed_or_other_machines_milestone_rings_no_stall_beside_a_live_one() {
    let mut landed = run_of("m56-a", "mini", "");
    landed["landed"] = json!(true);
    for (case, run, ticked) in [
        (
            "parked",
            run_of("m56-a", "mini", "parked: waiting on #Q1"),
            &[][..],
        ),
        ("landed", landed, &["m56-a"][..]),
        ("nuc's", run_of("m56-a", "nuc", ""), &[][..]),
    ] {
        let dir = TempDir::new(&format!("stall-par-{}", case.trim_end_matches("'s")));
        let bin = bins(&dir);
        let runs = [run_of("m55-b", "mini", ""), run];
        set_parallel(&dir, &runs, ticked, &[("m55-b", true), ("m56-a", false)]);
        let (api, posts) = fake_slack();
        let _hub = spawn(&dir, &bin, &api, "200");
        std::thread::sleep(Duration::from_millis(1200));
        assert!(posts_saying(&posts, "stalled").is_empty(), "{case}");
    }
}

/// Five milestones one agent runs, named after the first; `parked` has a
/// parked handoff.
fn group_of(parked: Option<&str>) -> Vec<Value> {
    ["m55-b", "m55-c", "m56-a", "m57-a", "m58-a"]
        .iter()
        .map(|slug| {
            let handoff = match parked == Some(*slug) {
                true => "parked: waiting on #Q1",
                false => "",
            };
            let mut run = run_of(slug, "mini", handoff);
            run["id"] = json!("walk01-m55-b");
            run
        })
        .collect()
}

#[test]
fn an_agent_of_five_milestones_rings_one_stall_and_only_once_it_died() {
    for (case, live, parked, stalls) in [
        ("live", true, None, 0),
        ("parked", false, Some("m56-a"), 0),
        ("dead", false, None, 1),
        // It was answered, and the run was recorded again as it resumed.
        ("resumed", false, Some("m56-a"), 1),
    ] {
        let dir = TempDir::new(&format!("stall-group-{case}"));
        let bin = bins(&dir);
        let mut runs = group_of(parked);
        for run in &mut runs {
            run["handoff_at"] = match case {
                "resumed" => json!("2026-12-19T23:00:00Z"),
                _ => json!("2026-12-20T01:00:00Z"),
            };
        }
        set_parallel(&dir, &runs, &[], &[("m55-b", live)]);
        let (api, posts) = fake_slack();
        let _hub = spawn(&dir, &bin, &api, "200");
        std::thread::sleep(Duration::from_millis(1700));
        let rung = posts_saying(&posts, "stalled");
        assert_eq!(rung.len(), stalls, "{case}: {rung:?}");
    }
}

/// Resume tapped on any of the five: it starts that one when their agent
/// died, and nothing while the agent lives or is parked.
#[test]
fn a_resume_of_a_milestone_stands_as_the_agent_it_shares() {
    for (case, live, parked, status) in [
        ("live", true, None, 409),
        ("parked", false, Some("m56-a"), 409),
        ("dead", false, None, 200),
    ] {
        let dir = TempDir::new(&format!("resume-group-{case}"));
        let bin = bins(&dir);
        fixture_bin(
            &bin,
            "systemd-run",
            &format!("echo \"$*\" >>'{}'", dir.join("started.log").display()),
        );
        set_parallel(&dir, &group_of(parked), &[], &[("m55-b", live)]);
        let (api, _posts) = fake_slack();
        let hub = spawn(&dir, &bin, &api, "60000");
        let (said, _) = hub::local::request(
            &hub.origin()[7..],
            "POST",
            "/resume",
            PEER_TOKEN,
            br#"{"project":"walk01","milestone":"m57-a"}"#,
        )
        .unwrap();
        assert_eq!(said, status, "{case}");
        let expected: &[&str] = match status {
            200 => &["--user --scope --quiet workflow go walk01 --milestone m57-a --beside"],
            _ => &[],
        };
        assert_eq!(started(&dir), expected, "{case}");
    }
}

/// A machine that was away holds a store from before the landing: it rings
/// nothing for a run its replica still shows open until it has caught up.
#[test]
fn a_milestone_rings_no_stall_while_the_replica_is_behind_the_store() {
    let dir = TempDir::new("stall-par-behind");
    let bin = bins(&dir);
    let runs = [run_of("m55-b", "mini", ""), run_of("m56-a", "mini", "")];
    set_parallel(&dir, &runs, &[], &[("m55-b", true), ("m56-a", false)]);
    let (api, posts) = fake_slack();
    let store = [
        ("HUB_STORE_URL", "ws://127.0.0.1:9/store/share"),
        ("HUB_STORE_TOKEN", "store-token-for-tests"),
    ];
    let _hub = spawn_with(&dir, &bin, &api, "200", &store);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(posts_saying(&posts, "stalled").is_empty());
}

#[test]
fn a_milestone_run_here_rings_its_landing_while_another_still_runs() {
    let dir = TempDir::new("landed-par");
    let bin = bins(&dir);
    let (a, b) = (run_of("m55-b", "mini", ""), run_of("m56-a", "mini", ""));
    let live = [("m55-b", true), ("m56-a", true)];
    set_parallel(&dir, &[a.clone(), b], &[], &live);
    let (api, posts) = fake_slack();
    let _hub = spawn(&dir, &bin, &api, "60000");
    let noted = dir.join("home/state/hub/rung");
    wait_for("both noted as run here", Duration::from_secs(5), || {
        std::fs::read_to_string(&noted).is_ok_and(|t| t.matches("open walk01 ").count() == 2)
    });
    // m56-a goes to another machine unticked, which is no landing here.
    set_parallel(&dir, &[a.clone(), run_of("m56-a", "nuc", "")], &[], &live);
    std::thread::sleep(Duration::from_millis(500));
    // There it lands, which that machine's hub rings for.
    set_parallel(&dir, std::slice::from_ref(&a), &["m56-a"], &live);
    std::thread::sleep(Duration::from_millis(500));
    assert!(posts_saying(&posts, "landed").is_empty());
    // m55-b lands: its runner is cleared and the roadmap ticks it.
    let ticked = ["m55-b", "m56-a"];
    set_parallel(&dir, &[run_of("m57-a", "mini", "")], &ticked, &live);
    wait_for("the landed post", Duration::from_secs(5), || {
        !posts_saying(&posts, "landed").is_empty()
    });
    std::thread::sleep(Duration::from_millis(500));
    let rung = posts_saying(&posts, "landed");
    assert_eq!(rung.len(), 1, "{rung:?}");
    assert_eq!(rung[0]["text"], "walk01: m55-b landed on mini");
}

/// The serial runner a project had before it was set parallel ran none of its
/// milestones: it neither stalls nor lands one.
#[test]
fn the_runner_from_before_a_project_was_parallel_rings_nothing() {
    let dir = TempDir::new("stall-par-switched");
    let bin = bins(&dir);
    set_parallel(&dir, &[], &[], &[("m55-a", false)]);
    let file = dir.join("projects.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    doc["projects"][0]["runner"] = json!({"machine": "mini", "id": "walk01-m55-a",
        "milestone": null, "since": "2026-12-19T00:00:00Z"});
    std::fs::write(&file, doc.to_string()).unwrap();
    let (api, posts) = fake_slack();
    let _hub = spawn(&dir, &bin, &api, "200");
    std::thread::sleep(Duration::from_millis(1200));
    // Another device lands the roadmap's first open one.
    set_parallel(&dir, &[], &["m55-b"], &[]);
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        posts.lock().unwrap().is_empty(),
        "{:?}",
        posts.lock().unwrap()
    );
}
