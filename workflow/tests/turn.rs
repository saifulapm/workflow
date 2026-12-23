//! `workflow turn`: of the milestones of a project set parallel, one at a
//! time holds the walk turn, whichever device it runs on.

mod devices;

use std::process::Output;

use devices::{ROADMAP, World, complained, said, tree};

/// m55-b runs on nuc and m56-a on mini, or beside it on nuc.
fn two_running(tag: &str, second: &str) -> World {
    let w = World::new(tag, ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    assert_eq!(said(&w.go(second, &["--beside"])), "gamma-m56-a\n");
    w
}

fn turn(w: &World, device: &str, slug: &str, action: &str) -> Output {
    w.in_run(device, slug, &["turn", action]).output().unwrap()
}

/// What `workflow turn <action>` printed, once it exited with `code`.
fn turned(w: &World, device: &str, slug: &str, action: &str, code: i32) -> String {
    let out = turn(w, device, slug, action);
    assert_eq!(out.status.code(), Some(code), "{}", complained(&out));
    said(&out)
}

/// The commit origin's turn branch is at; empty when nobody holds it.
fn held(w: &World) -> String {
    w.git(
        &w.work.at("origin.git"),
        &[
            "for-each-ref",
            "--format=%(objectname)",
            "refs/heads/turn/gamma",
        ],
    )
}

#[test]
fn the_second_take_names_the_run_that_holds_the_turn() {
    let w = two_running("turn-held", "mini");

    assert_eq!(turned(&w, "nuc", "m55-b", "take", 0), "turn: yours\n");
    w.local_hub("mini", "live");
    assert_eq!(
        turned(&w, "mini", "m56-a", "take", 3),
        "turn: held by nuc gamma-m55-b\n"
    );
}

#[test]
fn two_milestones_of_one_device_take_turns_too() {
    let w = two_running("turn-beside", "nuc");

    assert_eq!(turned(&w, "nuc", "m56-a", "take", 0), "turn: yours\n");
    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 3),
        "turn: held by nuc gamma-m56-a\n"
    );
}

#[test]
fn the_holder_takes_again_and_keeps_the_same_turn() {
    let w = two_running("turn-again", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    let before = held(&w);

    assert_eq!(turned(&w, "nuc", "m55-b", "take", 0), "turn: yours\n");

    assert_eq!(held(&w), before);
}

#[test]
fn two_takes_at_the_same_moment_give_one_the_turn() {
    for round in 0..5 {
        let w = two_running(&format!("turn-race{round}"), "mini");
        let runs = [("nuc", "m55-b"), ("mini", "m56-a")]
            .map(|(device, slug)| w.in_run(device, slug, &["turn", "take"]).spawn().unwrap());
        let mut codes = runs.map(|run| run.wait_with_output().unwrap().status.code());
        codes.sort();
        assert_eq!(codes, [Some(0), Some(3)]);
    }
}

#[test]
fn a_take_another_run_gets_in_before_is_lost() {
    let w = two_running("turn-between", "mini");
    turned(&w, "mini", "m56-a", "take", 0);
    let minis = held(&w);
    turned(&w, "mini", "m56-a", "give", 0);
    w.local_hub("nuc", "live");
    // nuc sees a free turn, and mini's take lands before nuc's push starts.
    let path = w.before_a_push("refs/heads/turn/gamma", &minis);

    let out = w
        .in_run("nuc", "m55-b", &["turn", "take"])
        .env("PATH", path)
        .output()
        .unwrap();

    assert!(w.work.has("once"));
    assert_eq!(said(&out), "turn: held by mini gamma-m56-a\n");
    assert_eq!(out.status.code(), Some(3), "{}", complained(&out));
    assert_eq!(held(&w), minis);
}

#[test]
fn a_run_that_does_not_hold_the_turn_cannot_give_it() {
    let w = two_running("turn-give", "mini");
    let out = turn(&w, "mini", "m56-a", "give");
    assert_eq!(out.status.code(), Some(2));
    assert!(
        complained(&out).contains("nobody holds the turn of gamma"),
        "{}",
        complained(&out)
    );
    turned(&w, "nuc", "m55-b", "take", 0);
    let before = held(&w);

    let out = turn(&w, "mini", "m56-a", "give");

    assert_eq!(out.status.code(), Some(2));
    assert!(
        complained(&out).contains("held by nuc gamma-m55-b"),
        "{}",
        complained(&out)
    );
    assert_eq!(held(&w), before);
}

#[test]
fn a_turn_given_up_is_the_next_ones() {
    let w = two_running("turn-next", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);

    assert_eq!(turned(&w, "nuc", "m55-b", "give", 0), "turn: given up\n");

    assert_eq!(held(&w), "");
    assert_eq!(turned(&w, "mini", "m56-a", "take", 0), "turn: yours\n");
}

#[test]
fn an_origin_that_cannot_be_reached_gives_no_turn() {
    let w = two_running("turn-offline", "mini");
    std::fs::rename(w.work.at("origin.git"), w.work.at("gone.git")).unwrap();

    let out = turn(&w, "nuc", "m55-b", "take");

    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(complained(&out).contains("origin"), "{}", complained(&out));
}

#[test]
fn a_project_not_set_parallel_has_no_turn() {
    let w = two_running("turn-single", "mini");
    let projects = w.work.read("nuc/projects.json");
    w.work.put(
        "nuc/projects.json",
        &projects.replace(r#""parallel":true"#, r#""parallel":false"#),
    );

    let out = turn(&w, "nuc", "m55-b", "take");

    assert_eq!(out.status.code(), Some(2));
    assert!(
        complained(&out).contains("gamma is not set parallel"),
        "{}",
        complained(&out)
    );
    assert_eq!(held(&w), "");
}

/// Seconds no run in these tests lasts: a handoff this old is from before the
/// turn was taken.
const EARLIER: u64 = 3600;

#[test]
fn a_parked_run_loses_the_turn() {
    let w = two_running("turn-parked", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    w.handoff("mini", "m55-b", "parked: waits on a question", 0);

    w.local_hub("nuc", "live");
    assert_eq!(turned(&w, "mini", "m56-a", "take", 0), "turn: yours\n");
    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 3),
        "turn: held by mini gamma-m56-a\n"
    );
}

#[test]
fn a_run_that_parked_before_its_turn_and_came_back_keeps_it() {
    let w = two_running("turn-resumed", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    w.handoff("mini", "m55-b", "parked: waits on a question", EARLIER);
    w.local_hub("mini", "live");

    assert_eq!(
        turned(&w, "mini", "m56-a", "take", 3),
        "turn: held by nuc gamma-m55-b\n"
    );
}

#[test]
fn a_handoff_that_is_not_parked_keeps_the_turn() {
    let w = two_running("turn-handoff", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    w.handoff("mini", "m55-b", "Next: walk step 3, then parked: no", 0);
    w.local_hub("mini", "live");

    turned(&w, "mini", "m56-a", "take", 3);
}

#[test]
fn a_parked_handoff_counts_once_a_sync_brings_it() {
    let w = two_running("turn-late", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    w.local_hub("mini", "live");
    w.handoff("mini/arrives", "m55-b", "parked: waits on a question", 0);
    w.work.put("mini/stuck", "");

    turned(&w, "mini", "m56-a", "take", 3);

    std::fs::remove_file(w.work.at("mini/stuck")).unwrap();
    assert_eq!(turned(&w, "mini", "m56-a", "take", 0), "turn: yours\n");
}

#[test]
fn a_run_back_from_its_own_park_starts_its_turn_again() {
    let w = two_running("turn-restart", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    let before = held(&w);
    w.handoff("nuc", "m55-b", "parked: waits on a question", 0);

    assert_eq!(turned(&w, "nuc", "m55-b", "take", 0), "turn: yours\n");

    // A new turn, which the old handoff is older than.
    let now = held(&w);
    assert_ne!(now, before);
    w.handoff("mini", "m55-b", "parked: waits on a question", EARLIER);
    w.local_hub("mini", "live");
    turned(&w, "mini", "m56-a", "take", 3);
    assert_eq!(held(&w), now);
}

#[test]
fn a_run_the_hub_lists_dead_on_another_machine_loses_the_turn() {
    let w = two_running("turn-dead", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    w.local_hub("mini", "dead");

    assert_eq!(
        turned(&w, "mini", "m56-a", "take", 0),
        "turn: yours, taken from nuc gamma-m55-b\n"
    );
    assert_eq!(
        w.work.read("mini/hub.log"),
        "GET /run?machine=nuc&id=gamma-m55-b HTTP/1.1\n"
    );
}

#[test]
fn a_dead_run_loses_the_turn_on_a_machine_its_hub_names_otherwise() {
    let w = two_running("turn-dead-mini", "mini");
    turned(&w, "mini", "m56-a", "take", 0);
    w.local_hub("nuc", "dead");

    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 0),
        "turn: yours, taken from mini gamma-m56-a\n"
    );
}

#[test]
fn a_dead_run_of_this_device_loses_the_turn_without_a_hub() {
    let w = two_running("turn-dead-here", "nuc");
    turned(&w, "nuc", "m55-b", "take", 0);
    turned(&w, "nuc", "m56-a", "take", 3);
    let agents = w.work.read("nuc/agents");
    let left: Vec<&str> = agents.lines().filter(|l| !l.contains("m55-b")).collect();
    w.work.put("nuc/agents", &format!("{}\n", left.join("\n")));

    assert_eq!(
        turned(&w, "nuc", "m56-a", "take", 0),
        "turn: yours, taken from nuc gamma-m55-b\n"
    );
}

#[test]
fn a_run_on_a_machine_that_is_offline_keeps_the_turn() {
    let w = two_running("turn-off", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    let before = held(&w);
    w.local_hub("mini", "offline");

    assert_eq!(
        turned(&w, "mini", "m56-a", "take", 3),
        "turn: held by nuc gamma-m55-b; nuc is offline\n"
    );
    assert_eq!(held(&w), before);
}

#[test]
fn a_run_nobody_can_tell_of_keeps_the_turn() {
    let w = two_running("turn-unknown", "mini");
    turned(&w, "nuc", "m55-b", "take", 0);
    let said = "turn: held by nuc gamma-m55-b; the hub cannot say whether it runs\n";

    // No local hub here, then one that asked a machine with an older hub.
    assert_eq!(turned(&w, "mini", "m56-a", "take", 3), said);
    w.local_hub("mini", "unknown");
    assert_eq!(turned(&w, "mini", "m56-a", "take", 3), said);
}

impl World {
    /// A PATH whose git hands origin's turn to the commit `turn` right before
    /// the first push that names `refspec`, and then leaves `once` behind.
    fn before_a_push(&self, refspec: &str, turn: &str) -> String {
        self.work.script(
            "bin/git",
            &format!(
                r#"
PATH=${{PATH#*:}}
case "$*" in
push*{refspec}*)
	if [ ! -e "{once}" ]; then
		touch "{once}"
		git -C "{origin}" update-ref refs/heads/turn/gamma {turn}
	fi
	;;
esac
exec git "$@"
"#,
                once = self.work.at("once").display(),
                origin = self.work.at("origin.git").display(),
            ),
        );
        format!(
            "{}:{}",
            self.work.at("bin").display(),
            std::env::var("PATH").unwrap()
        )
    }

    /// Have the project's test command leave a line for each run of it.
    fn count_tests(&self, device: &str, then: &str) {
        let runs = self.work.at(&format!("{device}/runs"));
        self.work.put(
            &format!("{device}/verify"),
            &format!("echo run >>{}; {then}", runs.display()),
        );
    }

    fn tests_run(&self, device: &str) -> usize {
        let runs = format!("{device}/runs");
        if !self.work.has(&runs) {
            return 0;
        }
        self.work.read(&runs).lines().count()
    }

    /// A commit that only a test file carries, which lands without a new walk.
    fn commit_a_test(&self, device: &str, slug: &str) {
        let tree = tree(self, device, slug);
        std::fs::create_dir_all(tree.join("tests")).unwrap();
        std::fs::write(tree.join("tests/later.txt"), "later\n").unwrap();
        self.git(&tree, &["add", "."]);
        self.git(&tree, &["commit", "-q", "-m", "Test it later"]);
    }
}

/// m55-b holds the turn on nuc, built and walked, with its tests counted.
fn walked(tag: &str) -> World {
    let w = two_running(tag, "mini");
    w.build("nuc", "m55-b");
    w.count_tests("nuc", "true");
    turned(&w, "nuc", "m55-b", "take", 0);
    w
}

#[test]
fn a_landing_of_the_verified_sha_runs_no_tests() {
    let w = walked("turn-verified");
    let head = w.git(&tree(&w, "nuc", "m55-b"), &["rev-parse", "--short", "HEAD"]);

    assert_eq!(
        turned(&w, "nuc", "m55-b", "verify", 0),
        format!("turn: verified {head}\n")
    );
    assert_eq!(w.tests_run("nuc"), 1);
    let out = w.in_run("nuc", "m55-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(w.on_main(), ["Build m55-b", "start"]);
    assert_eq!(w.tests_run("nuc"), 1);
}

#[test]
fn a_landing_with_a_commit_after_the_verified_sha_tests_it_once() {
    let w = walked("turn-later");
    turned(&w, "nuc", "m55-b", "verify", 0);
    w.commit_a_test("nuc", "m55-b");

    let out = w.in_run("nuc", "m55-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(w.tests_run("nuc"), 2);
}

#[test]
fn a_landing_on_a_trunk_that_moved_after_the_verify_tests_it_again() {
    let w = walked("turn-moved");
    turned(&w, "nuc", "m55-b", "verify", 0);
    let mini = w.checkout("mini");
    w.git(&mini, &["commit", "-q", "--allow-empty", "-m", "Elsewhere"]);
    w.git(&mini, &["push", "-q", "origin", "HEAD:main"]);

    let out = w.in_run("nuc", "m55-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(w.on_main(), ["Build m55-b", "Elsewhere", "start"]);
    assert_eq!(w.tests_run("nuc"), 2);
}

#[test]
fn red_tests_verify_nothing() {
    let w = walked("turn-red");
    w.count_tests("nuc", "false");
    let before = held(&w);

    let out = turn(&w, "nuc", "m55-b", "verify");

    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        complained(&out).contains("the tests failed"),
        "{}",
        complained(&out)
    );
    assert_eq!(held(&w), before);
}

#[test]
fn a_run_without_the_turn_verifies_nothing() {
    let w = walked("turn-none");
    w.local_hub("mini", "live");
    w.count_tests("mini", "true");

    let out = turn(&w, "mini", "m56-a", "verify");

    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(
        complained(&out).contains("take the turn first"),
        "{}",
        complained(&out)
    );
    assert_eq!(w.tests_run("mini"), 0);
}

#[test]
fn a_tree_with_uncommitted_work_is_not_verified() {
    let w = walked("turn-dirty");
    std::fs::write(tree(&w, "nuc", "m55-b").join("shared.txt"), "two\n").unwrap();

    let out = turn(&w, "nuc", "m55-b", "verify");

    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(
        complained(&out).contains("commit or drop"),
        "{}",
        complained(&out)
    );
    assert_eq!(w.tests_run("nuc"), 0);
}

#[test]
fn a_turn_lost_while_the_tests_ran_is_not_written_over() {
    let w = two_running("turn-lost", "mini");
    turned(&w, "mini", "m56-a", "take", 0);
    let minis = held(&w);
    turned(&w, "mini", "m56-a", "give", 0);
    turned(&w, "nuc", "m55-b", "take", 0);
    let origin = w.work.at("origin.git");
    w.count_tests(
        "nuc",
        &format!(
            "git -C {} update-ref refs/heads/turn/gamma {minis}",
            origin.display()
        ),
    );

    let out = turn(&w, "nuc", "m55-b", "verify");

    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert!(
        complained(&out).contains("held by mini gamma-m56-a"),
        "{}",
        complained(&out)
    );
    assert_eq!(held(&w), minis);
}

#[test]
fn a_landing_without_the_turn_is_refused() {
    let w = two_running("turn-land-none", "mini");
    w.build("nuc", "m55-b");
    w.count_tests("nuc", "true");

    let out = w.in_run("nuc", "m55-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    let why = complained(&out);
    assert!(
        why.contains("take the turn first: nobody holds it"),
        "{why}"
    );
    assert_eq!(w.on_main(), ["start"]);
    assert_eq!(w.tests_run("nuc"), 0);
}

#[test]
fn a_landing_gives_the_turn_to_the_next() {
    let w = walked("turn-landed");

    let out = w.in_run("nuc", "m55-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(held(&w), "");
    assert_eq!(turned(&w, "mini", "m56-a", "take", 0), "turn: yours\n");
}

#[test]
fn a_holder_taken_for_dead_that_comes_back_cannot_land() {
    let w = walked("turn-back");
    w.local_hub("mini", "dead");
    turned(&w, "mini", "m56-a", "take", 0);
    let minis = held(&w);

    let out = w.in_run("nuc", "m55-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    let why = complained(&out);
    assert!(
        why.contains("take the turn first: held by mini gamma-m56-a"),
        "{why}"
    );
    assert_eq!(w.on_main(), ["start"]);
    assert_eq!(held(&w), minis);
}

#[test]
fn a_turn_lost_right_before_the_push_keeps_main_as_it_is() {
    let w = two_running("turn-atomic", "mini");
    w.build("nuc", "m55-b");
    turned(&w, "mini", "m56-a", "take", 0);
    let minis = held(&w);
    turned(&w, "mini", "m56-a", "give", 0);
    turned(&w, "nuc", "m55-b", "take", 0);
    let path = w.before_a_push("HEAD:main", &minis);

    let out = w
        .in_run("nuc", "m55-b", &["land"])
        .env("PATH", path)
        .output()
        .unwrap();

    assert!(w.work.has("once"));
    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    let why = complained(&out);
    assert!(why.contains("held by mini gamma-m56-a"), "{why}");
    assert_eq!(w.on_main(), ["start"]);
    assert_eq!(held(&w), minis);
}

#[test]
fn a_landing_stopped_by_a_conflict_keeps_its_turn() {
    let w = two_running("turn-conflict", "mini");
    let nuc = tree(&w, "nuc", "m55-b");
    std::fs::write(nuc.join("shared.txt"), "nuc\n").unwrap();
    w.build("nuc", "m55-b");
    turned(&w, "nuc", "m55-b", "take", 0);
    let before = held(&w);
    let mini = w.checkout("mini");
    std::fs::write(mini.join("shared.txt"), "mini\n").unwrap();
    w.git(&mini, &["commit", "-qam", "Elsewhere"]);
    w.git(&mini, &["push", "-q", "origin", "HEAD:main"]);

    let out = w.in_run("nuc", "m55-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(2), "{}", complained(&out));
    assert!(
        said(&out).contains("ask: trunk moved: shared.txt"),
        "{}",
        said(&out)
    );
    assert_eq!(held(&w), before);
}

#[test]
fn a_landed_run_still_at_its_prompt_holds_no_turn() {
    let w = walked("turn-idle");
    w.local_hub("mini", "live");
    turned(&w, "mini", "m56-a", "take", 3);
    // Its landing ticked the milestone and could not reach origin after that.
    w.work
        .put("roadmap.md", &ROADMAP.replace("- [ ] m55-b", "- [x] m55-b"));

    assert_eq!(turned(&w, "mini", "m56-a", "take", 0), "turn: yours\n");
}

/// A thread on cloud/gamma-m56-a that holds the turn, recorded `hours` ago
/// in the mem nuc reads, while nuc runs m55-b.
fn thread_holds(tag: &str, hours: i64) -> World {
    let w = World::new(tag, devices::ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    w.git(
        &w.checkout(devices::CLOUD),
        &["checkout", "-q", "-b", "cloud/gamma-m56-a"],
    );
    let took = w.in_thread("cse_01A", &["turn", "take"]).output().unwrap();
    assert_eq!(said(&took), "turn: yours\n", "{}", complained(&took));
    nuc_reads_thread(&w, "session_01A", hours);
    w
}

fn nuc_reads_thread(w: &World, session: &str, hours: i64) {
    let since = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(hours);
    let row = format!(
        r#"{{"machine":"cloud","id":"{session}","since":"{since}","first":"{since}","earlier":[],"account":"main","milestone":"m56-a","landed":false,"handoff_at":null}}"#
    );
    let checkout = w.checkout("nuc");
    w.work.put(
        "nuc/projects.json",
        &format!(
            r#"{{"projects":[{{"name":"gamma","parallel":true,"checkouts":["{}"],"roadmap_status":"approved","runners":[{row}]}}]}}"#,
            checkout.display()
        ),
    );
}

#[test]
fn a_running_threads_turn_is_waited_for_as_a_devices_is() {
    let w = thread_holds("turn-thread-live", 2);
    // No hub knows a machine named cloud; the store knows its run.
    w.local_hub("nuc", "offline");

    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 3),
        "turn: held by cloud session_01A\n"
    );
}

#[test]
fn a_thread_that_wrote_its_last_handoff_and_still_lands_keeps_the_turn() {
    let w = thread_holds("turn-thread-landing", 2);
    w.handoff("nuc", "m56-a", "Next: m57-a. m56-a landed on main.", 0);

    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 3),
        "turn: held by cloud session_01A\n"
    );
}

/// A thread woken the next day may take the turn before its run is recorded
/// again: palmshop's lost it so to the nuc in the middle of its verify.
#[test]
fn a_thread_with_an_old_record_keeps_a_turn_it_took_since() {
    let w = thread_holds("turn-thread-woken", 30);

    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 3),
        "turn: held by cloud session_01A\n"
    );
}

/// The turn origin holds, as if taken `hours` ago.
fn age_turn(w: &World, hours: i64) {
    let origin = w.work.at("origin.git");
    let old = w.git(&origin, &["log", "-1", "--format=%B", "turn/gamma"]);
    let then = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(hours);
    let message: Vec<String> = old
        .lines()
        .map(|line| match line.starts_with("taken:") {
            true => format!("taken: {then}"),
            false => line.to_string(),
        })
        .collect();
    let aged = w.git(
        &origin,
        &[
            "commit-tree",
            "turn/gamma^{tree}",
            "-m",
            &message.join("\n"),
        ],
    );
    w.git(&origin, &["update-ref", "refs/heads/turn/gamma", &aged]);
}

#[test]
fn a_thread_silent_past_its_6_hours_loses_the_turn() {
    let w = thread_holds("turn-thread-silent", 8);
    age_turn(&w, 8);

    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 0),
        "turn: yours, taken from cloud session_01A\n"
    );
}

#[test]
fn a_thread_whose_milestone_another_took_up_loses_the_turn() {
    let w = thread_holds("turn-thread-replaced", 2);
    nuc_reads_thread(&w, "session_01B", 0);

    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 0),
        "turn: yours, taken from cloud session_01A\n"
    );
}

/// A thread cannot tell: a device answers it nothing about its runs, and
/// `offline` may be the thread's own machine cut off. palmshop's first thread
/// was told so of a run that landed 24 minutes later, and set out to free its
/// turn.
#[test]
fn a_thread_waits_for_a_devices_turn_whatever_its_own_hub_says() {
    for says in ["unknown", "offline", "dead"] {
        let w = World::new(&format!("turn-thread-waits-{says}"), devices::ROADMAP);
        assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
        turned(&w, "nuc", "m55-b", "take", 0);
        w.git(
            &w.checkout(devices::CLOUD),
            &["checkout", "-q", "-b", "cloud/gamma-m56-a"],
        );
        w.local_hub(devices::CLOUD, says);

        let out = w.in_thread("cse_01A", &["turn", "take"]).output().unwrap();

        assert_eq!(said(&out), "turn: held by nuc gamma-m55-b\n", "{says}");
        assert_eq!(out.status.code(), Some(3), "{says}");
    }
}

fn on_origin(w: &World, branch: &str) -> String {
    w.git(&w.work.at("origin.git"), &["rev-parse", branch])
}

/// A thread's safety check refuses a forced push it types itself, and the
/// staging deploy is built from origin's copy of the branch.
#[test]
fn a_verify_pushes_the_branch_the_run_rebased() {
    let w = walked("turn-push-rebased");
    let tree = tree(&w, "nuc", "m55-b");
    w.git(&tree, &["push", "-q", "origin", "cloud/gamma-m55-b"]);
    // Another milestone lands on origin's main.
    let mini = w.checkout("mini");
    w.git(&mini, &["commit", "-q", "--allow-empty", "-m", "landed"]);
    w.git(&mini, &["push", "-q", "origin", "HEAD:main"]);
    w.git(&tree, &["fetch", "-q", "origin"]);
    w.git(&tree, &["rebase", "-q", "origin/main"]);

    turned(&w, "nuc", "m55-b", "verify", 0);

    assert_eq!(
        on_origin(&w, "cloud/gamma-m55-b"),
        w.git(&tree, &["rev-parse", "HEAD"])
    );
}

#[test]
fn a_verify_never_drops_commits_another_machine_pushed_to_the_branch() {
    let w = walked("turn-push-others");
    let mini = w.checkout("mini");
    w.git(&mini, &["commit", "-q", "--allow-empty", "-m", "from mini"]);
    w.git(&mini, &["push", "-q", "origin", "HEAD:cloud/gamma-m55-b"]);
    let before = on_origin(&w, "cloud/gamma-m55-b");

    let out = turn(&w, "nuc", "m55-b", "verify");

    assert_eq!(out.status.code(), Some(2));
    assert!(
        complained(&out).contains("holds commits this checkout lacks"),
        "{}",
        complained(&out)
    );
    assert_eq!(on_origin(&w, "cloud/gamma-m55-b"), before);
}

#[test]
fn a_device_the_store_does_not_answer_takes_no_threads_turn() {
    let w = thread_holds("turn-thread-stale", 2);
    // The replica still names the thread before the one that holds the turn.
    nuc_reads_thread(&w, "session_01Z", 8);
    w.work.put("nuc/stuck", "");

    assert_eq!(
        turned(&w, "nuc", "m55-b", "take", 3),
        "turn: held by cloud session_01A; the hub cannot say whether it runs\n"
    );
}

#[test]
fn a_verify_outside_the_milestones_branch_pushes_nothing() {
    let w = walked("turn-push-main");
    let tree = tree(&w, "nuc", "m55-b");
    w.git(&tree, &["push", "-q", "origin", "cloud/gamma-m55-b"]);
    let before = on_origin(&w, "cloud/gamma-m55-b");

    let out = w
        .in_run("nuc", "m55-b", &["turn", "verify"])
        .env("MEM_MILESTONE", "m55-b")
        .current_dir(w.checkout("nuc"))
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    assert_eq!(on_origin(&w, "cloud/gamma-m55-b"), before);
}

/// A thread that parks between its rebase and its verify may not force the
/// push itself.
#[test]
fn a_give_pushes_the_branch_the_run_rebased() {
    let w = walked("turn-give-rebased");
    let tree = tree(&w, "nuc", "m55-b");
    w.git(&tree, &["push", "-q", "origin", "cloud/gamma-m55-b"]);
    w.git(&tree, &["commit", "-q", "--amend", "-m", "Build it anew"]);

    assert_eq!(turned(&w, "nuc", "m55-b", "give", 0), "turn: given up\n");

    assert_eq!(
        on_origin(&w, "cloud/gamma-m55-b"),
        w.git(&tree, &["rev-parse", "HEAD"])
    );
    assert_eq!(held(&w), "");
}

/// m1-a, m1-b and m2-a run in one session on nuc, m3-a on mini, which reads
/// the same records.
fn group_and_one(tag: &str) -> World {
    let w = World::new(
        tag,
        "- [ ] m1-a One\n- [ ] m1-b Two\n- [ ] m2-a Three\n- [ ] m3-a Four  [solo]\n",
    );
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    assert_eq!(said(&w.go("mini", &[])), "gamma-m3-a\n");
    w.local_hub("mini", "live");
    group_runs(&w, &["m1-a", "m1-b", "m2-a"], &[]);
    w
}

/// What mini reads of the session on nuc: its milestones, and which landed.
fn group_runs(w: &World, slugs: &[&str], landed: &[&str]) {
    let rows: Vec<String> = slugs
        .iter()
        .map(|slug| {
            let landed = landed.contains(slug);
            format!(
                r#"{{"machine":"nuc","id":"gamma-m1-a","milestone":"{slug}","landed":{landed}}}"#
            )
        })
        .collect();
    let file = "mini/projects.json";
    let mut doc: serde_json::Value = serde_json::from_str(&w.work.read(file)).unwrap();
    let runners = serde_json::from_str(&format!("[{}]", rows.join(","))).unwrap();
    doc["projects"][0]["runners"] = runners;
    w.work.put(file, &doc.to_string());
}

/// The others are in the middle of their walk.
#[test]
fn one_parked_milestone_of_a_group_keeps_its_turn() {
    let w = group_and_one("turn-group-parked");
    turned(&w, "nuc", "m1-a", "take", 0);
    std::thread::sleep(std::time::Duration::from_millis(5));
    w.handoff("mini", "m1-a", "parked: question #QSTN0001", 0);
    assert_eq!(
        turned(&w, "mini", "m3-a", "take", 3),
        "turn: held by nuc gamma-m1-a\n"
    );

    w.handoff("mini", "m1-b", "parked: question #QSTN0001", 0);
    w.handoff("mini", "m2-a", "parked: question #QSTN0001", 0);
    assert_eq!(turned(&w, "mini", "m3-a", "take", 0), "turn: yours\n");
}

/// The branch it stands on is that of its first milestone, which landed before
/// the one that waited for an answer.
#[test]
fn a_group_whose_first_milestone_landed_keeps_its_turn_for_the_rest() {
    let w = group_and_one("turn-group-landed");
    turned(&w, "nuc", "m1-a", "take", 0);
    let ticked = w
        .work
        .read("roadmap.md")
        .replace("- [ ] m1-a", "- [x] m1-a");
    w.work.put("roadmap.md", &ticked);
    group_runs(&w, &["m1-a", "m1-b"], &["m1-a"]);
    assert_eq!(
        turned(&w, "mini", "m3-a", "take", 3),
        "turn: held by nuc gamma-m1-a\n"
    );

    group_runs(&w, &["m1-a"], &["m1-a"]);
    assert_eq!(turned(&w, "mini", "m3-a", "take", 0), "turn: yours\n");
}
