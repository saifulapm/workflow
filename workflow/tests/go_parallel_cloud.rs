//! A thread of a parallel project's Claude Project takes a milestone beside
//! the ones the devices build: `workflow go <project> --cloud --print`
//! through the real binary, against a real origin.

mod devices;

use devices::{CLOUD, World, complained, said};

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
