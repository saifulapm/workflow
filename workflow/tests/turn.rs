//! `workflow turn`: of the milestones of a project set parallel, one at a
//! time holds the walk turn, whichever device it runs on.

mod devices;

use std::process::Output;

use devices::{ROADMAP, World, complained, said};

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
    w.work.script(
        "bin/git",
        &format!(
            r#"
PATH=${{PATH#*:}}
if [ "$1" = push ] && [ ! -e "{once}" ]; then
	touch "{once}"
	git -C "{origin}" update-ref refs/heads/turn/gamma {minis}
fi
exec git "$@"
"#,
            once = w.work.at("once").display(),
            origin = w.work.at("origin.git").display(),
        ),
    );
    let path = format!(
        "{}:{}",
        w.work.at("bin").display(),
        std::env::var("PATH").unwrap()
    );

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
