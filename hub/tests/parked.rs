//! A parked session resumes on its own machine once a person has answered
//! every question it asked: the runner's local hub runs `amx resume` with
//! the answers as its first message, or `workflow go` when amx has lost the
//! session. A fixture `mem`, `amx` and `systemd-run` stand in.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Hub, TempDir, fixture_bin, fixture_mem, wait_for};
use serde_json::{Value, json};

const PEER_TOKEN: &str = "peer-token-for-tests-0123456789abcdef";
const SESSION: &str = "walk01-m1";

fn bins(dir: &TempDir) -> PathBuf {
    let bin = dir.join("bin");
    fixture_mem(
        &bin,
        &format!(
            "echo \"$*\" >> '{log}'\n\
             case \"$1 $2\" in\n\
             'projects --json') cat '{projects}' ;;\n\
             'questions --json') cat '{questions}' ;;\n\
             esac",
            log = dir.join("mem.log").display(),
            projects = dir.join("projects.json").display(),
            questions = dir.join("questions.json").display(),
        ),
    );
    fixture_bin(
        &bin,
        "amx",
        &format!(
            "[ -e '{d}/amx.fail' ] && exit 1\n[ \"$1 $2\" = 'ls --json' ] && cat '{d}/amx.json'",
            d = dir.path().display()
        ),
    );
    fixture_bin(
        &bin,
        "systemd-run",
        &format!(
            "printf '%s\\n<END>\\n' \"$*\" >> '{}'",
            dir.join("ran").display()
        ),
    );
    bin
}

fn ran(dir: &TempDir) -> Vec<String> {
    std::fs::read_to_string(dir.join("ran"))
        .unwrap_or_default()
        .split("\n<END>\n")
        .filter(|call| !call.is_empty())
        .map(str::to_string)
        .collect()
}

fn set_runner(dir: &TempDir, machine: &str, id: &str) {
    std::fs::write(
        dir.join("projects.json"),
        json!({"projects": [{"name": "walk01", "checkouts": [],
            "runner": {"machine": machine, "id": id, "milestone": null, "since": "2026-10-16T00:00:00Z"}}]})
        .to_string(),
    )
    .unwrap();
}

fn set_amx(dir: &TempDir, state: Option<&str>) {
    let rows = match state {
        Some(state) => {
            json!([{"id": SESSION, "state": state, "ended": if state == "running" { 0 } else { 9 }, "created": 5}])
        }
        None => json!([]),
    };
    std::fs::write(dir.join("amx.json"), rows.to_string()).unwrap();
}

/// A question the session asked, answered when `answer` is given.
fn question(id: &str, short: &str, body: &str, answer: Option<&str>) -> Value {
    json!({"id": id, "short_id": short, "body": body, "session": SESSION,
           "audience": "human", "answered": answer.is_some(), "answer": answer,
           "answer_by": answer.map(|_| "slack")})
}

fn set_questions(dir: &TempDir, rows: &[Value]) {
    std::fs::write(
        dir.join("questions.json"),
        json!({ "questions": rows }).to_string(),
    )
    .unwrap();
}

fn spawn(dir: &TempDir, bin: &Path) -> Hub {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let socket = dir.join("local.sock");
    Hub::spawn_env(
        &home,
        &[bin],
        &["local", "--port", "0"],
        &[
            ("HUB_PEER_TOKEN", PEER_TOKEN),
            ("HUB_LOCAL_SOCKET", socket.to_str().unwrap()),
            ("WORKFLOW_MACHINE", "mini"),
            ("HUB_RESUME_CHECK_MS", "100"),
        ],
    )
}

/// Started with a parked session whose questions are open.
fn parked(dir: &TempDir) -> Hub {
    parked_on(dir, "mini")
}

fn parked_on(dir: &TempDir, machine: &str) -> Hub {
    let bin = bins(dir);
    set_runner(dir, machine, SESSION);
    set_amx(dir, Some("stopped"));
    set_questions(
        dir,
        &[
            question("01Q2", "Q2", "Which colour?", None),
            question("01Q1", "Q1", "Ship it?", None),
        ],
    );
    let hub = spawn(dir, &bin);
    // A few rounds pass with nothing to do.
    std::thread::sleep(Duration::from_millis(500));
    hub
}

#[test]
fn the_last_answer_resumes_the_session_with_every_answer_once() {
    let dir = TempDir::new("parked-last");
    let _hub = parked(&dir);
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", None),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    std::thread::sleep(Duration::from_millis(600));
    assert!(ran(&dir).is_empty(), "one answer of two: {:?}", ran(&dir));

    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    let at = Instant::now();
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert!(at.elapsed() < Duration::from_secs(5));
    wait_for("the record", Duration::from_secs(5), || {
        recorded(&dir) == ["project set runner mini walk01-m1 --project walk01"]
    });
    let line = &ran(&dir)[0];
    assert!(
        line.starts_with("--user --scope --quiet amx resume walk01-m1 "),
        "{line}"
    );
    // Oldest first, each with its answer.
    let q1 = line.find("#Q1 Ship it?\nAnswer: yes");
    let q2 = line.find("#Q2 Which colour?\nAnswer: teal");
    assert!(q1.is_some() && q2.is_some() && q1 < q2, "{line}");

    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(ran(&dir).len(), 1, "{:?}", ran(&dir));
}

#[test]
fn a_session_amx_lost_starts_the_project_instead() {
    let dir = TempDir::new("parked-lost");
    let _hub = parked(&dir);
    set_amx(&dir, None);
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    wait_for("the start", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert_eq!(ran(&dir), ["--user --scope --quiet workflow go walk01"]);
}

#[test]
fn a_live_session_reads_its_answers_itself() {
    let dir = TempDir::new("parked-live");
    let _hub = parked(&dir);
    set_amx(&dir, Some("running"));
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    std::thread::sleep(Duration::from_millis(800));
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
}

/// Answers given before the hub started belong to an earlier park, which
/// was resumed then: the first round only takes note of them.
#[test]
fn answers_from_before_the_hub_started_resume_nothing() {
    let dir = TempDir::new("parked-seed");
    let bin = bins(&dir);
    set_runner(&dir, "mini", SESSION);
    set_amx(&dir, Some("stopped"));
    set_questions(&dir, &[question("01Q1", "Q1", "Ship it?", Some("yes"))]);
    let _hub = spawn(&dir, &bin);
    std::thread::sleep(Duration::from_millis(800));
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));

    // A new park after that resumes with the new answer alone.
    set_questions(
        &dir,
        &[
            question("01Q3", "Q3", "And docs?", Some("later")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    let line = &ran(&dir)[0];
    assert!(line.contains("#Q3 And docs?\nAnswer: later"), "{line}");
    assert!(!line.contains("#Q1"), "{line}");
}

#[test]
fn another_machines_runner_or_an_older_session_is_left_alone() {
    let dir = TempDir::new("parked-other");
    // The nuc's from the start: a round reads the projects, then the
    // questions, so a runner changed with the answers can be read as before.
    let _hub = parked_on(&dir, "nuc");
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    std::thread::sleep(Duration::from_millis(800));
    assert!(ran(&dir).is_empty(), "nuc's runner: {:?}", ran(&dir));
    set_runner(&dir, "mini", "walk01-m2");
    std::thread::sleep(Duration::from_millis(800));
    assert!(ran(&dir).is_empty(), "a newer runner: {:?}", ran(&dir));
}

#[test]
fn an_open_orchestrator_question_holds_nothing_back() {
    let dir = TempDir::new("parked-orch");
    let _hub = parked(&dir);
    let mut orch = question("01Q0", "Q0", "Implementer asks", None);
    orch["audience"] = json!("orchestrator");
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
            orch,
        ],
    );
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert!(!ran(&dir)[0].contains("Implementer"), "{:?}", ran(&dir));
}

/// amx that cannot answer is no sign the session is gone: the answers wait
/// for amx, and the session resumes with them once it answers again.
#[test]
fn an_amx_that_cannot_answer_holds_the_resume_until_it_can() {
    let dir = TempDir::new("parked-amx-down");
    let _hub = parked(&dir);
    std::fs::write(dir.join("amx.fail"), "").unwrap();
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    std::thread::sleep(Duration::from_millis(800));
    assert!(
        ran(&dir).is_empty(),
        "nothing starts while amx is down: {:?}",
        ran(&dir)
    );
    std::fs::remove_file(dir.join("amx.fail")).unwrap();
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    let line = &ran(&dir)[0];
    assert!(
        line.starts_with("--user --scope --quiet amx resume walk01-m1 "),
        "{line}"
    );
    assert!(line.contains("#Q2 Which colour?\nAnswer: teal"), "{line}");
}

fn mem_calls(dir: &TempDir) -> usize {
    std::fs::read_to_string(dir.join("mem.log"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// The project's items directory in the store mem keeps under the hub's
/// home, as the harness sets XDG_DATA_HOME.
fn store_items(dir: &TempDir) -> PathBuf {
    dir.join("home/data/mem/store/projects/01K2AAAAAAAAAAAAAAAAAAAAAA/items")
}

/// A store last written an hour ago, so its stamps are old enough to trust.
fn aged_store(dir: &TempDir) {
    let items = store_items(dir);
    std::fs::create_dir_all(&items).unwrap();
    let store = dir.join("home/data/mem/store");
    let when = std::time::SystemTime::now() - Duration::from_secs(3600);
    for d in [
        store.join("global"),
        store.join("projects"),
        items.parent().unwrap().join("runs"),
        items.parent().unwrap().to_path_buf(),
        items.clone(),
    ] {
        std::fs::create_dir_all(&d).unwrap();
        std::fs::File::open(&d)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(when))
            .unwrap();
    }
}

/// What `mem answer` does to the store: a new item renamed into its
/// project's items directory.
fn store_write(dir: &TempDir, name: &str) {
    let tmp = store_items(dir).join(format!(".{name}.tmp"));
    std::fs::write(&tmp, "x").unwrap();
    std::fs::rename(&tmp, store_items(dir).join(name)).unwrap();
}

#[test]
fn an_unchanged_store_starts_no_mem_once_a_round_settled() {
    // Every 2 s the hub ran three mem calls, about 170 ms of CPU, while
    // nothing at all had changed.
    let dir = TempDir::new("parked-idle");
    aged_store(&dir);
    let _hub = parked(&dir);
    let settled = mem_calls(&dir);
    assert!(settled > 0, "the first round reads mem");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        mem_calls(&dir),
        settled,
        "no mem call while the store is unchanged"
    );

    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    store_write(&dir, "01ANSWER.md");
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert!(
        ran(&dir)[0].contains("amx resume walk01-m1 "),
        "{:?}",
        ran(&dir)
    );
}

#[test]
fn a_round_amx_could_not_settle_runs_again_with_the_store_unchanged() {
    let dir = TempDir::new("parked-idle-amx");
    aged_store(&dir);
    let _hub = parked(&dir);
    std::fs::write(dir.join("amx.fail"), "").unwrap();
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which colour?", Some("teal")),
            question("01Q1", "Q1", "Ship it?", Some("yes")),
        ],
    );
    store_write(&dir, "01ANSWER.md");
    // Long enough for the new item's directory stamp to age past trusting.
    std::thread::sleep(Duration::from_millis(2500));
    assert!(ran(&dir).is_empty(), "nothing starts while amx is down");
    std::fs::remove_file(dir.join("amx.fail")).unwrap();
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
}

/// walk01 set parallel, running m55-b and m56-a on `machines`.
fn set_two_runners(dir: &TempDir, machines: [&str; 2]) {
    let run = |slug: &str, machine: &str| {
        json!({"machine": machine, "id": format!("walk01-{slug}"), "milestone": slug,
               "since": "2026-12-20T00:00:00Z", "landed": false,
               "handoff": "parked: on a question"})
    };
    let runners = json!([run("m55-b", machines[0]), run("m56-a", machines[1])]);
    std::fs::write(
        dir.join("projects.json"),
        json!({"projects": [{"name": "walk01", "checkouts": [], "parallel": true,
            "runner": null, "runners": runners}]})
        .to_string(),
    )
    .unwrap();
}

/// The question of one milestone's session. mem stamps it with its own name
/// for the machine, which is not the one the runner has.
fn asked_by(slug: &str, id: &str, answer: Option<(&str, &str)>) -> Value {
    json!({"id": id, "short_id": &id[2..], "body": format!("{slug} asks"),
           "session": format!("walk01-{slug}"), "project": "walk01", "audience": "human",
           "machine": "mac-mini-m2", "answered": answer.is_some(),
           "answer": answer.map(|a| a.0), "answer_id": answer.map(|a| a.1)})
}

/// Both milestones' sessions, stopped at `ended` seconds, or gone.
fn set_two_sessions(dir: &TempDir, ended: Option<u64>) {
    let rows: Vec<Value> = ended
        .iter()
        .flat_map(|at| {
            ["m55-b", "m56-a"].map(|slug| {
                json!({"id": format!("walk01-{slug}"), "state": "stopped", "ended": at, "created": 5})
            })
        })
        .collect();
    std::fs::write(dir.join("amx.json"), json!(rows).to_string()).unwrap();
}

/// An answer of late 2025, and a second long after it, when both stopped.
const ANSWER_ID: &str = "01KCXB9X000000000000000000";
const LONG_AFTER: u64 = 4_000_000_000;

fn two_parked(dir: &TempDir, machines: [&str; 2]) -> Hub {
    let bin = bins(dir);
    let qshell = dir.join("home/config/qshell");
    std::fs::create_dir_all(&qshell).unwrap();
    std::fs::write(qshell.join("machine"), "mac-mini-m2").unwrap();
    set_two_runners(dir, machines);
    set_two_sessions(dir, Some(LONG_AFTER));
    set_questions(
        dir,
        &[
            asked_by("m55-b", "01QA", None),
            asked_by("m56-a", "01QB", None),
        ],
    );
    let hub = spawn(dir, &bin);
    std::thread::sleep(Duration::from_millis(500));
    hub
}

/// Two milestones of one project wait, each on its own question: the answer
/// wakes the one that asked, however long ago it stopped, and no other.
#[test]
fn an_answer_resumes_the_milestone_that_asked_and_leaves_the_other_parked() {
    let dir = TempDir::new("parked-two");
    let _hub = two_parked(&dir, ["mini", "mini"]);
    set_questions(
        &dir,
        &[
            asked_by("m55-b", "01QA", None),
            asked_by("m56-a", "01QB", Some(("teal", ANSWER_ID))),
        ],
    );
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    std::thread::sleep(Duration::from_millis(600));
    let ran = ran(&dir);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(
        ran[0].starts_with("--user --scope --quiet amx resume walk01-m56-a "),
        "{ran:?}"
    );
    assert!(ran[0].contains("m56-a asks\nAnswer: teal"), "{ran:?}");
}

#[test]
fn an_answer_to_another_machines_milestone_resumes_nothing_here() {
    let dir = TempDir::new("parked-two-nuc");
    let _hub = two_parked(&dir, ["mini", "nuc"]);
    set_questions(
        &dir,
        &[
            asked_by("m55-b", "01QA", None),
            asked_by("m56-a", "01QB", Some(("teal", ANSWER_ID))),
        ],
    );
    std::thread::sleep(Duration::from_millis(1000));
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
}

#[test]
fn a_milestones_lost_session_starts_that_milestone_again() {
    let dir = TempDir::new("parked-two-lost");
    let _hub = two_parked(&dir, ["mini", "mini"]);
    set_two_sessions(&dir, None);
    set_questions(
        &dir,
        &[
            asked_by("m55-b", "01QA", None),
            asked_by("m56-a", "01QB", Some(("teal", ANSWER_ID))),
        ],
    );
    wait_for("the start", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert_eq!(
        ran(&dir),
        ["--user --scope --quiet workflow go walk01 --milestone m56-a --beside"]
    );
}

/// A milestone's runner is a file in the project's runs directory: one that
/// moves here is seen though nothing else in the store changed.
#[test]
fn a_changed_runner_in_the_runs_directory_is_a_changed_store() {
    let dir = TempDir::new("parked-runs-dir");
    aged_store(&dir);
    let _hub = two_parked(&dir, ["mini", "nuc"]);
    set_questions(
        &dir,
        &[
            asked_by("m55-b", "01QA", None),
            asked_by("m56-a", "01QB", Some(("teal", ANSWER_ID))),
        ],
    );
    store_write(&dir, "01ANSWER.md");
    // Until the round after the write has settled and mem rests again.
    wait_for("mem to rest", Duration::from_secs(10), || {
        let before = mem_calls(&dir);
        std::thread::sleep(Duration::from_millis(500));
        mem_calls(&dir) == before
    });
    assert!(ran(&dir).is_empty(), "nuc's: {:?}", ran(&dir));
    set_two_runners(&dir, ["mini", "mini"]);
    let runs = store_items(&dir).parent().unwrap().join("runs");
    std::fs::write(runs.join(".m56-a.tmp"), "x").unwrap();
    std::fs::rename(runs.join(".m56-a.tmp"), runs.join("m56-a.toml")).unwrap();
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert!(
        ran(&dir)[0].contains("amx resume walk01-m56-a "),
        "{:?}",
        ran(&dir)
    );
}

/// One session holds five milestones: its answers wake it once, or start its
/// group once when amx has lost it, and not once for each milestone.
#[test]
fn a_session_of_five_milestones_resumes_or_starts_once() {
    for (case, ended, start) in [
        (
            "stopped",
            Some(LONG_AFTER),
            "--user --scope --quiet amx resume walk01-m55-b ",
        ),
        (
            "gone",
            None,
            // Any of the five, by when in a round the answer lands.
            "--user --scope --quiet workflow go walk01 --milestone m",
        ),
    ] {
        let dir = TempDir::new(&format!("parked-group-{case}"));
        let bin = bins(&dir);
        let runners: Vec<Value> = ["m55-b", "m55-c", "m56-a", "m57-a", "m58-a"]
            .iter()
            .map(|slug| {
                json!({"machine": "mini", "id": "walk01-m55-b", "milestone": slug,
                       "since": "2026-12-20T00:00:00Z", "landed": false,
                       "handoff": "parked: on a question"})
            })
            .collect();
        std::fs::write(
            dir.join("projects.json"),
            json!({"projects": [{"name": "walk01", "checkouts": [], "parallel": true,
                "runner": null, "runners": runners}]})
            .to_string(),
        )
        .unwrap();
        set_two_sessions(&dir, ended);
        set_questions(&dir, &[asked_by("m55-b", "01QA", None)]);
        let _hub = spawn(&dir, &bin);
        std::thread::sleep(Duration::from_millis(500));
        set_questions(
            &dir,
            &[asked_by("m55-b", "01QA", Some(("teal", ANSWER_ID)))],
        );
        wait_for("the resume", Duration::from_secs(5), || {
            !ran(&dir).is_empty()
        });
        std::thread::sleep(Duration::from_millis(600));
        let ran = ran(&dir);
        assert_eq!(ran.len(), 1, "{case}: {ran:?}");
        assert!(ran[0].starts_with(start), "{case}: {ran:?}");
        // The park is over for each of the five; a go records its own.
        let again: Vec<String> = match ended {
            Some(_) => ["m55-b", "m55-c", "m56-a", "m57-a", "m58-a"]
                .iter()
                .map(|slug| {
                    format!(
                        "project set runner mini walk01-m55-b --project walk01 --milestone {slug}"
                    )
                })
                .collect(),
            None => Vec::new(),
        };
        assert_eq!(recorded(&dir), again, "{case}");
    }
}

/// The runs recorded again, one line each.
fn recorded(dir: &TempDir) -> Vec<String> {
    std::fs::read_to_string(dir.join("mem.log"))
        .unwrap()
        .lines()
        .filter(|line| line.starts_with("project set runner "))
        .map(str::to_string)
        .collect()
}
