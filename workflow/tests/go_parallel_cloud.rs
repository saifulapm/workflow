//! A thread of a parallel project's Claude Project takes a milestone beside
//! the ones the devices build: `workflow go <project> --cloud --print`
//! through the real binary, against a real origin.

mod devices;

use devices::{CLOUD, World, complained, said, ulid};

/// Three groups with one ready milestone each, and one that waits.
const THREE: &str = "\
# roadmap: gamma

- [x] m55-a One
- [ ] m55-b Two  [after: m55-a]
- [ ] m55-c Three  [after: m55-b]
- [ ] m56-a Four
- [ ] m57-a Five
";

/// A cloud run as mem lists it, recorded `hours` ago.
fn run(session: &str, slug: &str, hours: i64) -> String {
    let since = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(hours);
    format!(
        r#"{{"machine":"cloud","id":"{session}","since":"{since}","first":"{since}","earlier":[],"account":"main","milestone":"{slug}","landed":false,"handoff_at":null}}"#
    )
}

/// The run the claim on `slug` names, as `<machine> <run>`.
fn holder(w: &World, slug: &str) -> String {
    let message = w.git(
        &w.work.at("origin.git"),
        &["log", "-1", "--format=%B", &format!("claim/gamma-{slug}")],
    );
    let field = |key: &str| {
        let line = message.lines().find_map(|line| line.strip_prefix(key));
        line.unwrap().trim().to_string()
    };
    format!("{} {}", field("machine:"), field("run:"))
}

#[test]
fn a_thread_takes_the_milestone_no_device_builds() {
    let w = World::new("cloud-third", THREE);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    assert_eq!(said(&w.go("mini", &[])), "gamma-m56-a\n");

    let out = w.thread("cse_01A").output().unwrap();

    let prompt = said(&out);
    assert!(
        prompt.starts_with("Land milestone m57-a of gamma in this thread"),
        "{prompt}{}",
        complained(&out)
    );
    assert!(prompt.contains("cloud/gamma-m57-a"), "{prompt}");
    assert!(prompt.contains("`workflow turn take`"), "{prompt}");
    assert_eq!(
        w.claims(),
        [
            "claim/gamma-m55-b",
            "claim/gamma-m56-a",
            "claim/gamma-m57-a"
        ]
    );
    assert_eq!(holder(&w, "m57-a"), "cloud session_01A");
    assert!(
        w.work
            .read(&format!("{CLOUD}/mem.log"))
            .contains("project set runner cloud session_01A --milestone m57-a"),
    );
}

#[test]
fn a_second_thread_parks_on_one_line_and_claims_nothing() {
    let w = World::new("cloud-second", THREE);
    w.go("nuc", &[]);
    w.thread("cse_01A").output().unwrap();
    let before = w.claims();

    let out = w.thread("cse_01B").output().unwrap();

    let line = said(&out);
    assert!(
        line.starts_with("parked: gamma already runs m56-a"),
        "{line}"
    );
    assert!(line.contains("session_01A"), "{line}");
    assert_eq!(line.lines().count(), 1, "{line}");
    assert_eq!(w.claims(), before);
    assert_eq!(holder(&w, "m56-a"), "cloud session_01A");
}

#[test]
fn a_thread_with_nothing_ready_parks_on_one_line() {
    let w = World::new(
        "cloud-nothing",
        "- [ ] m1-a One\n- [ ] m1-b Two  [after: m1-a]\n- [ ] m2-a Three  [after: m1-b]\n",
    );
    w.go("nuc", &[]);

    let out = w.thread("cse_01A").output().unwrap();

    assert_eq!(
        said(&out),
        "parked: nothing ready: m1-b waits on m1-a; m2-a waits on m1-b\n"
    );
    assert_eq!(w.claims(), ["claim/gamma-m1-a"]);
}

#[test]
fn a_thread_whose_record_the_store_refused_leaves_no_claim() {
    let w = World::new("cloud-refused", THREE);
    w.work.put(&format!("{CLOUD}/runner-refused"), "");

    let out = w.thread("cse_01A").output().unwrap();

    assert!(said(&out).starts_with("parked: "), "{}", said(&out));
    assert!(w.claims().is_empty(), "{:?}", w.claims());
}

#[test]
fn a_machine_that_prints_the_prompt_claims_nothing() {
    let w = World::new("cloud-print", THREE);
    w.work.put(
        "nuc/projects.json",
        &w.work.read("nuc/projects.json").replace(
            r#""parallel":true"#,
            r#""parallel":true,"remote":"github.com/me/gamma""#,
        ),
    );

    let out = w
        .command("nuc", &["--cloud", "--print"])
        .current_dir(w.checkout("nuc"))
        .output()
        .unwrap();

    assert!(
        said(&out).starts_with("Land milestone m55-b of gamma"),
        "{}{}",
        said(&out),
        complained(&out)
    );
    assert!(w.claims().is_empty(), "{:?}", w.claims());
}

#[test]
fn a_claim_whose_thread_died_before_its_record_holds_nothing_back() {
    let w = World::new("cloud-unrecorded", THREE);
    w.thread("cse_01A").output().unwrap();
    assert_eq!(holder(&w, "m55-b"), "cloud session_01A");
    w.runs(&[]);

    let out = w.thread("cse_01B").output().unwrap();

    assert!(
        said(&out).starts_with("Land milestone m55-b"),
        "{}",
        said(&out)
    );
    assert_eq!(holder(&w, "m55-b"), "cloud session_01B");
}

#[test]
fn a_device_never_takes_a_threads_milestone() {
    let w = World::new("cloud-device", THREE);
    w.thread("cse_01A").output().unwrap();

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m56-a\n");
    let out = w.go("mini", &["--milestone", "m55-b"]);

    assert_eq!(out.status.code(), Some(2));
    assert!(
        complained(&out).contains("m55-b is claimed by session_01A on cloud"),
        "{}",
        complained(&out)
    );
}

#[test]
fn a_milestone_whose_thread_went_silent_is_taken_up_by_the_next() {
    let w = World::new("cloud-silent", THREE);
    w.thread("cse_01A").output().unwrap();
    w.runs(&[run("session_01A", "m55-b", 8)]);

    let out = w.thread("cse_01B").output().unwrap();

    assert!(
        said(&out).starts_with("Land milestone m55-b"),
        "{}",
        said(&out)
    );
    assert_eq!(holder(&w, "m55-b"), "cloud session_01B");
}

/// `session` claimed m55-b two hours ago, asked Q1 an hour ago and parked on
/// it, while a device wrote the project's newest handoff.
fn parked(tag: &str, session: &str, answer: Option<&str>) -> World {
    let w = World::new(tag, THREE);
    w.thread(&format!("cse_{session}")).output().unwrap();
    let ago = |minutes: i64| jiff::Timestamp::now() - jiff::SignedDuration::from_mins(minutes);
    w.runs(&[format!(
        r#"{{"machine":"cloud","id":"session_{session}","since":"{0}","first":"{0}","earlier":[],"account":"main","milestone":"m55-b","landed":false,"handoff_at":"{1}"}}"#,
        ago(120),
        ago(30)
    )]);
    w.work.put(
        &format!("{CLOUD}/handoff-m55-b.md"),
        "parked: question #Q1 waits on Saiful: which word?\n",
    );
    w.work.put(
        &format!("{CLOUD}/handoff-.md"),
        "Next: m57-a. m56-a landed.\n",
    );
    let id = ulid(ago(60).as_millisecond() as u64);
    let question = format!(
        r#"{{"id":"{id}","short_id":"Q1","title":"Which word?","project":"gamma","audience":"saiful","session":null,"answered":{},"answer":{}}}"#,
        answer.is_some(),
        answer.map_or("null".to_string(), |a| format!("{a:?}")),
    );
    w.work.put(
        &format!("{CLOUD}/questions.json"),
        &format!(r#"{{"questions":[{question}]}}"#),
    );
    w.work.put(
        &format!("{CLOUD}/q-Q1.json"),
        &format!(r#"{{"items":[{question}]}}"#),
    );
    w
}

#[test]
fn a_start_line_waits_for_the_answer_the_parked_milestone_asked_for() {
    let w = parked("cloud-park-open", "01A", None);

    let out = w.thread("cse_01B").output().unwrap();

    assert_eq!(said(&out), "parked: question #Q1 still waits on Saiful\n");
    assert_eq!(holder(&w, "m55-b"), "cloud session_01A");
}

#[test]
fn the_next_thread_takes_up_the_answered_milestone_and_its_claim() {
    let w = parked("cloud-park-answered", "01A", Some("pear"));

    let prompt = said(&w.thread("cse_01B").output().unwrap());

    assert!(prompt.starts_with("Land milestone m55-b"), "{prompt}");
    assert!(
        prompt.contains("question #Q1 (Which word?), answered: pear"),
        "{prompt}"
    );
    assert_eq!(holder(&w, "m55-b"), "cloud session_01B");

    // The first thread, woken late, leaves it alone.
    let late = said(&w.thread("cse_01A").output().unwrap());
    assert!(
        late.starts_with("parked: another thread took up m55-b of gamma"),
        "{late}"
    );
    assert_eq!(holder(&w, "m55-b"), "cloud session_01B");
}

#[test]
fn a_woken_thread_carries_on_its_own_milestone_past_its_open_question() {
    let w = parked("cloud-park-own", "01A", None);
    let before = w.git(
        &w.work.at("origin.git"),
        &["rev-parse", "claim/gamma-m55-b"],
    );

    let prompt = said(&w.thread("cse_01A").output().unwrap());

    assert!(prompt.starts_with("Land milestone m55-b"), "{prompt}");
    assert!(
        prompt.contains("This is a new turn of your own run"),
        "{prompt}"
    );
    let after = w.git(
        &w.work.at("origin.git"),
        &["rev-parse", "claim/gamma-m55-b"],
    );
    assert_eq!(before, after);
}

#[test]
fn an_answer_after_the_park_records_the_milestones_run_again() {
    let w = parked("cloud-wait", "01A", Some("pear"));
    let records = || {
        let log = w.work.read(&format!("{CLOUD}/mem.log"));
        log.matches("set runner cloud session_01A --milestone m55-b")
            .count()
    };
    let before = records();

    let out = w
        .in_thread("cse_01A", &["wait-answer", "Q1"])
        .output()
        .unwrap();

    assert_eq!(said(&out), "answered: question #Q1: pear\n");
    assert_eq!(records(), before + 1);
}

#[test]
fn a_wait_whose_milestone_another_thread_took_up_parks() {
    let w = parked("cloud-wait-taken", "01A", Some("pear"));
    w.thread("cse_01B").output().unwrap();

    let out = w
        .in_thread("cse_01A", &["wait-answer", "Q1"])
        .output()
        .unwrap();

    assert!(
        said(&out).starts_with("parked: another thread took up m55-b of gamma"),
        "{}",
        said(&out)
    );
}

#[test]
fn a_woken_thread_whose_milestone_landed_starts_no_other() {
    let w = World::new("cloud-own-landed", THREE);
    w.runs(&[run("session_01A", "m55-a", 3).replace(r#""landed":false"#, r#""landed":true"#)]);

    let out = w.thread("cse_01A").output().unwrap();

    assert_eq!(said(&out), "next: Run the next milestone of gamma.\n");
    assert!(w.claims().is_empty(), "{:?}", w.claims());
}

/// The thread session_01A builds the first milestone free to it, walks it and
/// holds the turn; `slug` is the one it got.
fn built(w: &World, slug: &str) {
    let prompt = said(&w.thread("cse_01A").output().unwrap());
    assert!(
        prompt.starts_with(&format!("Land milestone {slug} of")),
        "{prompt}"
    );
    let clone = w.checkout(CLOUD);
    w.git(
        &clone,
        &["checkout", "-q", "-b", &format!("cloud/gamma-{slug}")],
    );
    w.work.put(&format!("{CLOUD}/gamma/{slug}.txt"), "built\n");
    w.git(&clone, &["add", "."]);
    w.git(&clone, &["commit", "-q", "-m", &format!("Build {slug}")]);
    let sha = w.git(&clone, &["rev-parse", "HEAD"]);
    w.work.put(
        &format!("{CLOUD}/log.json"),
        &format!(
            r#"{{"items":[{{"id":"01KXXXXXXXXXXXXXXXXXXXXXXX","project":"gamma","title":"walked {slug} at {sha}"}}]}}"#
        ),
    );
    // The store's number of the newest write, the tick among them.
    w.work.put(&format!("{CLOUD}/seq"), "7");
    let took = w.in_thread("cse_01A", &["turn", "take"]).output().unwrap();
    assert_eq!(said(&took), "turn: yours\n", "{}", complained(&took));
}

fn branches(w: &World, under: &str) -> String {
    w.git(
        &w.work.at("origin.git"),
        &["for-each-ref", "--format=%(refname:short)", under],
    )
}

#[test]
fn a_threads_landing_gives_up_its_claim_and_turn_and_records_its_tick() {
    let w = World::new("cloud-land", THREE);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    built(&w, "m56-a");

    let out = w.in_thread("cse_01A", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(
        said(&out).lines().last(),
        Some("next: Run the next milestone of gamma.")
    );
    assert_eq!(w.on_main()[0], "Build m56-a");
    assert_eq!(w.claims(), ["claim/gamma-m55-b"]);
    assert_eq!(branches(&w, "refs/heads/turn"), "");
    let landed = w.git(
        &w.work.at("origin.git"),
        &["log", "-1", "--format=%B", "landed/gamma"],
    );
    assert!(landed.contains("write: 7"), "{landed}");
    assert!(w.started(CLOUD).is_empty());

    // The same thread, woken after it landed, takes no other milestone.
    let woken = w.thread("cse_01A").output().unwrap();
    assert_eq!(said(&woken), "next: Run the next milestone of gamma.\n");
    assert_eq!(w.claims(), ["claim/gamma-m55-b"]);
}

#[test]
fn a_landing_after_which_nothing_can_start_asks_for_no_next_thread() {
    let w = World::new(
        "cloud-land-last",
        "- [ ] m1-a One\n- [ ] m1-b Two  [after: m1-a]\n- [ ] m2-a Three\n",
    );
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");
    built(&w, "m2-a");

    let out = w.in_thread("cse_01A", &["land"]).output().unwrap();

    assert_eq!(
        said(&out).lines().last(),
        Some("parked: nothing ready: m1-b waits on m1-a"),
        "{}",
        complained(&out)
    );
}

#[test]
fn a_thread_that_wrote_its_last_handoff_and_still_lands_keeps_its_milestone() {
    let w = parked("cloud-landing", "01A", Some("pear"));
    w.work.put(
        &format!("{CLOUD}/handoff-m55-b.md"),
        "Next: m56-a. m55-b landed on main.\n",
    );

    let out = w.thread("cse_01B").output().unwrap();

    assert!(
        said(&out).starts_with("parked: gamma already runs m55-b"),
        "{}",
        said(&out)
    );
    assert_eq!(holder(&w, "m55-b"), "cloud session_01A");
}

#[test]
fn a_take_over_the_store_refuses_gives_the_claim_back() {
    // The first thread's claim is on origin and its record on its way.
    let w = World::new("cloud-give-back", THREE);
    w.thread("cse_01A").output().unwrap();
    w.runs(&[]);
    w.work.put(&format!("{CLOUD}/runner-winner"), "session_01A");
    let out = w.thread("cse_01B").output().unwrap();
    assert!(
        said(&out).starts_with("parked: gamma already runs m55-b"),
        "{}",
        said(&out)
    );
    assert_eq!(holder(&w, "m55-b"), "cloud session_01A");

    // A parked thread woken by its answer records itself again first.
    let w = parked("cloud-give-back-parked", "01A", Some("pear"));
    w.work.put(&format!("{CLOUD}/runner-winner"), "session_01A");
    let out = w.thread("cse_01B").output().unwrap();
    assert!(said(&out).starts_with("parked: "), "{}", said(&out));
    assert_eq!(holder(&w, "m55-b"), "cloud session_01A");
}

const UUID: &str = "69661193-5535-594c-a56d-e566fdb23f10";

/// claude.ai sets no CLAUDE_CODE_REMOTE_SESSION_ID in a Project's thread
/// (seen 2026-12-21). Taken for a machine, palmshop's thread got its prompt
/// and claimed nothing, so a device could have started the same milestone.
#[test]
fn a_thread_claude_ai_gives_no_session_id_claims_by_its_own() {
    let w = World::new("cloud-uuid", THREE);
    let mut thread = w.thread("");
    thread
        .env("CLAUDE_CODE_REMOTE", "true")
        .env("CLAUDE_CODE_SESSION_ID", UUID);

    let out = thread.output().unwrap();

    assert!(
        said(&out).starts_with("Land milestone m55-b"),
        "{}{}",
        said(&out),
        complained(&out)
    );
    assert_eq!(holder(&w, "m55-b"), format!("cloud {UUID}"));
}

#[test]
fn a_session_on_a_device_is_no_thread() {
    let w = World::new("cloud-not-thread", THREE);
    let mut session = w.thread("");
    session
        .env_remove("CLAUDE_CODE_REMOTE")
        .env("CLAUDE_CODE_SESSION_ID", UUID);

    session.output().unwrap();

    assert!(w.claims().is_empty(), "{:?}", w.claims());
}
