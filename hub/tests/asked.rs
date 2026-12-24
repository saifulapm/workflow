//! A session that is not a project's runner (a studio make run, a planning
//! sitting) and stopped to wait for its questions resumes once a person has
//! answered every one of them: the local hub watches the open questions,
//! and when a waiting session has none left it runs `amx resume` with the
//! answers. A session that stopped well after the last answer acted on it
//! already and is left alone; one still live is looked at again once it
//! stops; one amx lost is never replaced by a milestone start. A fixture
//! `mem`, `amx` and `systemd-run` stand in.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{Hub, TempDir, fixture_bin, fixture_mem, wait_for};
use serde_json::{Value, json};

const PEER_TOKEN: &str = "peer-token-for-tests-0123456789abcdef";
const SESSION: &str = "make-studio-item";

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
            "[ \"$1 $2\" = 'ls --json' ] && cat '{d}/amx.json'",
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
    std::fs::write(
        dir.join("projects.json"),
        json!({"projects": [{"name": "studio", "checkouts": [], "runner": null}]}).to_string(),
    )
    .unwrap();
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// A ULID made at `ms`, as mem gives an answer's id.
fn ulid(ms: u64) -> String {
    const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut time = String::new();
    for i in (0..10).rev() {
        time.push(CROCKFORD[((ms >> (5 * i)) & 31) as usize] as char);
    }
    format!("{time}0000000000000000")
}

/// amx's row for the session: stopped at `ended` (seconds), or live when 0.
fn set_amx(dir: &TempDir, ended: Option<u64>) {
    let rows = match ended {
        Some(0) => json!([{"id": SESSION, "state": "working", "ended": 0, "created": 5}]),
        Some(at) => json!([{"id": SESSION, "state": "stopped", "ended": at, "created": 5}]),
        None => json!([]),
    };
    std::fs::write(dir.join("amx.json"), rows.to_string()).unwrap();
}

/// A question the session asked on machine `mini`, answered at `at` (ms) when given.
fn question(id: &str, short: &str, body: &str, answer: Option<(&str, u64)>) -> Value {
    question_on("mini", id, short, body, answer)
}

/// The same, stamped with machine `on`, as mem stamps it (qshell's machine file, else `uname -n`).
fn question_on(on: &str, id: &str, short: &str, body: &str, answer: Option<(&str, u64)>) -> Value {
    json!({"id": id, "short_id": short, "body": body, "session": SESSION, "machine": on,
           "project": "studio", "audience": "saiful", "answered": answer.is_some(),
           "answer": answer.map(|(a, _)| a), "answer_id": answer.map(|(_, at)| ulid(at)),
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
    // A told file already there: this hub is not seeding.
    let state = home.join(".local/state/hub");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(state.join("told"), "\n").unwrap();
    // mem's name for this machine, which differs from the hub's tailnet name on a real machine.
    let qshell = home.join(".config/qshell");
    std::fs::create_dir_all(&qshell).unwrap();
    std::fs::write(qshell.join("machine"), "mac-host\n").unwrap();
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
            (
                "XDG_STATE_HOME",
                home.join(".local/state").to_str().unwrap(),
            ),
            ("XDG_CONFIG_HOME", home.join(".config").to_str().unwrap()),
        ],
    )
}

/// Started with the session waiting on two open questions.
fn waiting(dir: &TempDir, ended: Option<u64>) -> Hub {
    let bin = bins(dir);
    set_amx(dir, ended);
    set_questions(
        dir,
        &[
            question("01Q2", "Q2", "Which film?", None),
            question("01Q1", "Q1", "Script ok?", None),
        ],
    );
    let hub = spawn(dir, &bin);
    std::thread::sleep(Duration::from_millis(500));
    hub
}

#[test]
fn a_stopped_asker_resumes_with_every_answer_once() {
    let dir = TempDir::new("asked-stopped");
    let stopped = now_ms() / 1000 - 60;
    let _hub = waiting(&dir, Some(stopped));
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which film?", None),
            question("01Q1", "Q1", "Script ok?", Some(("approve", now_ms()))),
        ],
    );
    std::thread::sleep(Duration::from_millis(600));
    assert!(ran(&dir).is_empty(), "one answer of two: {:?}", ran(&dir));

    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which film?", Some(("Baththa", now_ms()))),
            question("01Q1", "Q1", "Script ok?", Some(("approve", now_ms()))),
        ],
    );
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    let line = &ran(&dir)[0];
    assert!(
        line.starts_with(&format!("--user --scope --quiet amx resume {SESSION} ")),
        "{line}"
    );
    let q1 = line.find("#Q1 Script ok?\nAnswer: approve");
    let q2 = line.find("#Q2 Which film?\nAnswer: Baththa");
    assert!(q1.is_some() && q2.is_some() && q1 < q2, "{line}");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(ran(&dir).len(), 1, "{:?}", ran(&dir));
}

#[test]
fn an_answer_that_lands_while_the_asker_is_live_resumes_it_once_it_stops() {
    let dir = TempDir::new("asked-live");
    let _hub = waiting(&dir, Some(0));
    let answered = now_ms();
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which film?", Some(("Baththa", answered))),
            question("01Q1", "Q1", "Script ok?", Some(("approve", answered))),
        ],
    );
    std::thread::sleep(Duration::from_millis(800));
    assert!(ran(&dir).is_empty(), "live: {:?}", ran(&dir));
    // It stops 30 s after the answer without having read it.
    set_amx(&dir, Some(answered / 1000 + 30));
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert!(
        ran(&dir)[0].contains(&format!("amx resume {SESSION} ")),
        "{:?}",
        ran(&dir)
    );
}

#[test]
fn an_asker_that_worked_well_after_its_answers_is_left_alone() {
    let dir = TempDir::new("asked-acted");
    let answered = now_ms() - 3_600_000;
    let _hub = waiting(&dir, Some(0));
    // Answered an hour ago; it went on and stopped ten minutes later.
    set_amx(&dir, Some(answered / 1000 + 600));
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which film?", Some(("Baththa", answered))),
            question("01Q1", "Q1", "Script ok?", Some(("approve", answered))),
        ],
    );
    std::thread::sleep(Duration::from_millis(1000));
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
}

#[test]
fn an_asker_amx_lost_never_starts_the_project() {
    let dir = TempDir::new("asked-lost");
    let _hub = waiting(&dir, Some(now_ms() / 1000 - 60));
    set_amx(&dir, None);
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which film?", Some(("Baththa", now_ms()))),
            question("01Q1", "Q1", "Script ok?", Some(("approve", now_ms()))),
        ],
    );
    std::thread::sleep(Duration::from_millis(1000));
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
}

/// amx keeps the row of a landed milestone's session after its worktree is
/// removed, and refuses to resume it: one was tried thousands of times,
/// every round.
#[test]
fn an_asker_whose_folder_is_gone_is_dropped_and_never_resumed() {
    let dir = TempDir::new("asked-no-folder");
    let _hub = waiting(&dir, Some(now_ms() / 1000 - 60));
    fixture_bin(
        &dir.join("bin"),
        "systemd-run",
        &format!(
            "printf '%s\\n<END>\\n' \"$*\" >> '{}'\nexit 1",
            dir.join("ran").display()
        ),
    );
    let rows = json!([{"id": SESSION, "state": "stopped", "ended": now_ms() / 1000 - 60,
        "created": 5, "dir": dir.join("removed-tree")}]);
    std::fs::write(dir.join("amx.json"), rows.to_string()).unwrap();
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which film?", Some(("Baththa", now_ms()))),
            question("01Q1", "Q1", "Script ok?", Some(("approve", now_ms()))),
        ],
    );
    let state = dir.join("home/.local/state/hub");
    wait_for("the session to be dropped", Duration::from_secs(5), || {
        std::fs::read_to_string(state.join("waiting")).is_ok_and(|w| !w.contains(SESSION))
    });
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
    let told = std::fs::read_to_string(state.join("told")).unwrap();
    assert!(told.contains(&format!("{SESSION} 01Q1")), "{told}");
}

#[test]
fn a_question_stamped_with_mems_machine_name_is_watched_too() {
    // On mac-mini-m2 the hub is "mini" (its tailnet name) while mem stamps "mac-mini-m2"
    // (uname -n): the first live answer, 2026-11-30 21:25, resumed nothing.
    let dir = TempDir::new("asked-mem-name");
    let bin = bins(&dir);
    set_amx(&dir, Some(now_ms() / 1000 - 60));
    set_questions(
        &dir,
        &[question_on("mac-host", "01Q1", "Q1", "Which film?", None)],
    );
    let _hub = spawn(&dir, &bin);
    std::thread::sleep(Duration::from_millis(500));
    set_questions(
        &dir,
        &[question_on(
            "mac-host",
            "01Q1",
            "Q1",
            "Which film?",
            Some(("YOLO", now_ms())),
        )],
    );
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert!(
        ran(&dir)[0].contains(&format!("amx resume {SESSION} ")),
        "{:?}",
        ran(&dir)
    );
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
    let store = dir.join("home/data/mem/store");
    let when = SystemTime::now() - Duration::from_secs(3600);
    for d in [
        store.join("global"),
        store.join("projects"),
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

#[test]
fn a_live_asker_with_every_answer_is_watched_through_amx_alone() {
    // A session amx shows idle with its answers in can stay so for days,
    // and each 2 s round for it ran three mem calls.
    let dir = TempDir::new("asked-live-idle");
    aged_store(&dir);
    let _hub = waiting(&dir, Some(0));
    let answered = now_ms();
    set_questions(
        &dir,
        &[
            question("01Q2", "Q2", "Which film?", Some(("Baththa", answered))),
            question("01Q1", "Q1", "Script ok?", Some(("approve", answered))),
        ],
    );
    let tmp = store_items(&dir).join(".01ANSWER.md.tmp");
    std::fs::write(&tmp, "x").unwrap();
    std::fs::rename(&tmp, store_items(&dir).join("01ANSWER.md")).unwrap();
    // Long enough for the new item's directory stamp to age past trusting.
    std::thread::sleep(Duration::from_millis(2500));
    let calls = mem_calls(&dir);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        mem_calls(&dir),
        calls,
        "no mem call while only amx can change"
    );
    assert!(ran(&dir).is_empty(), "live: {:?}", ran(&dir));

    set_amx(&dir, Some(answered / 1000 + 30));
    wait_for("the resume", Duration::from_secs(5), || {
        !ran(&dir).is_empty()
    });
    assert!(
        ran(&dir)[0].contains(&format!("amx resume {SESSION} ")),
        "{:?}",
        ran(&dir)
    );
}
