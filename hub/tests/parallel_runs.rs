//! A parallel project runs several milestones at once: its page and its card
//! list each one with its machine, its state and its ticks, and one that runs
//! alone shows as a serial project's does. Over a fake `mem` and two device
//! agents' polls.

mod common;

use common::{Hub, TempDir, body_of, fixture_bin, header_of, status_of};
use serde_json::{Value, json};

struct World {
    dir: TempDir,
}

/// One running milestone as `mem projects --json` lists it.
fn runner(slug: &str, machine: &str, ticks: (u64, u64), handoff: Option<&str>) -> Value {
    json!({"machine": machine, "id": format!("shop-{slug}"), "milestone": slug,
           "since": "2026-12-20T07:00:00Z", "landed": false,
           "plan_ticked": ticks.0, "plan_total": ticks.1,
           "handoff": handoff, "handoff_at": handoff.map(|_| "2026-12-20T08:00:00Z")})
}

fn two() -> Value {
    json!([
        runner("m55-b", "nuc", (3, 7), None),
        runner("m56-a", "mini", (1, 5), None),
    ])
}

impl World {
    fn new(tag: &str, runners: Value) -> World {
        let world = World {
            dir: TempDir::new(tag),
        };
        world.set(runners, None);
        let roadmap = json!({"status": "approved", "text":
            "# roadmap: shop\n\n- [x] m55-a Done\n- [ ] m55-b Cart\n- [ ] m56-a Pay\n- [ ] m57-a Ship\n"});
        fixture_bin(
            &world.dir.join("bin"),
            "mem",
            &format!(
                "p() {{ printf '%s\\n' \"$1\"; }}\n\
                 case \"$*\" in\n\
                 projects*) cat '{projects}' ;;\n\
                 *--all-projects*) p '{{\"questions\":[]}}' ;;\n\
                 roadmap*) p '{roadmap}' ;;\n\
                 plan\\ --list*) p '{{\"plans\":[{{\"slug\":\"m55-b\"}}]}}' ;;\n\
                 handoff*) p '{{\"body\":\"parked: the newest of any milestone\"}}' ;;\n\
                 *) p '{{\"items\":[]}}' ;;\n\
                 esac",
                projects = world.dir.join("projects.json").display(),
            ),
        );
        world
    }

    /// The project's row, its roadmap approved with three milestones open.
    fn set(&self, runners: Value, paused: Option<&str>) {
        let row = json!({"projects": [{
            "name": "shop", "roadmap_status": "approved", "checkouts": [],
            "milestone": "m55-b", "plan_slug": null, "milestones_done": 1,
            "milestones_total": 4, "plan_ticked": 0, "plan_total": 0,
            "parallel": true, "runner": null, "runners": runners, "paused": paused,
        }]});
        std::fs::write(self.dir.join("projects.json"), row.to_string()).unwrap();
    }

    fn hub(&self) -> Hub {
        let config = self.dir.join("config.toml");
        std::fs::write(
            &config,
            "topic = \"workflow-TESTTESTTESTTESTTESTTESTTE\"\n\
             ntfy_base = \"http://127.0.0.1:9\"\n",
        )
        .unwrap();
        Hub::spawn(
            &self.dir.join("home"),
            &[&self.dir.join("bin")],
            &["--port", "0", "--config", config.to_str().unwrap()],
        )
    }
}

/// One poll from `machine` listing each of `agents` in its state, and the
/// commands it is handed.
fn poll(hub: &Hub, machine: &str, agents: &[(&str, &str)]) -> Value {
    let agents: Vec<Value> = agents
        .iter()
        .map(|(id, state)| json!({"id": id, "state": state, "ended": 0, "created": 1}))
        .collect();
    let report = json!({"machine": machine, "agents": agents, "checkouts": ["shop"]});
    serde_json::from_str::<Value>(&hub.poll_agent(&report.to_string())).unwrap()["commands"].clone()
}

fn page(hub: &Hub, path: &str) -> String {
    let response = hub.get(path);
    assert_eq!(status_of(&response), 200, "{response}");
    body_of(&response).to_string()
}

/// The one list item of `body` that names `slug` beside a pill, its tags off.
#[track_caller]
fn line<'a>(body: &'a str, slug: &str) -> &'a str {
    let runs = &body[body.find("<ul class=\"runs\">").expect(body)..];
    let runs = &runs[..runs.find("</ul>").unwrap()];
    let found: Vec<&str> = runs.split("<li").filter(|li| li.contains(slug)).collect();
    assert_eq!(found.len(), 1, "{slug} in {runs}");
    found[0]
}

#[track_caller]
fn holds(line: &str, words: &[&str]) {
    for word in words {
        assert!(line.contains(word), "{word} in {line}");
    }
}

#[test]
fn the_page_and_the_card_list_each_running_milestone() {
    let world = World::new("par-two", two());
    let hub = world.hub();
    poll(&hub, "nuc", &[("shop-m55-b", "working")]);
    poll(&hub, "mini", &[("shop-m56-a", "working")]);

    for path in ["/p/shop", "/"] {
        let body = page(&hub, path);
        holds(line(&body, "m55-b"), &["nuc", "3 of 7", "running"]);
        holds(line(&body, "m56-a"), &["mini", "1 of 5", "running"]);
    }
    let body = page(&hub, "/p/shop");
    // Starting one of several is not the hub's.
    assert!(!body.contains("value=\"go\""), "{body}");
    assert!(body.contains("value=\"pause\""), "{body}");
    // On the roadmap both are live, and the third is next.
    let roadmap = &body[body.find("<h2>Roadmap</h2>").expect(&body)..];
    assert_eq!(
        roadmap.matches("<li class=\"live\">").count(),
        2,
        "{roadmap}"
    );
    holds(
        roadmap,
        &[
            "3 of 7 tasks",
            "1 of 5 tasks",
            "m57-a <span class=\"pill mut\">next",
        ],
    );
}

/// Each run's state is its own: its machine's word on its own session, and
/// its own handoff, not the project's newest.
#[test]
fn a_dead_parked_or_away_run_shows_so_beside_a_live_one() {
    let runners = json!([
        runner("m55-b", "nuc", (3, 7), None),
        runner("m56-a", "mini", (1, 5), None),
        runner("m57-a", "mini", (2, 2), Some("parked: waiting on #Q1")),
        runner("m58-a", "macbook", (0, 4), None),
    ]);
    let world = World::new("par-states", runners);
    let hub = world.hub();
    poll(&hub, "nuc", &[("shop-m55-b", "working")]);
    poll(
        &hub,
        "mini",
        &[("shop-m56-a", "stopped"), ("shop-m57-a", "stopped")],
    );
    for path in ["/p/shop", "/"] {
        let body = page(&hub, path);
        holds(line(&body, "m55-b"), &[">running<"]);
        holds(line(&body, "m56-a"), &[">stalled<"]);
        holds(line(&body, "m57-a"), &[">parked<"]);
        holds(line(&body, "m58-a"), &[">away<", "macbook offline"]);
    }
}

/// What a landing left behind until its machine clears it.
#[test]
fn a_landed_milestones_runner_is_no_run() {
    let mut runners = two();
    runners[1]["landed"] = json!(true);
    let world = World::new("par-landed", runners);
    let hub = world.hub();
    poll(&hub, "nuc", &[("shop-m55-b", "working")]);
    poll(&hub, "mini", &[]);
    let body = page(&hub, "/p/shop");
    assert!(!body.contains("shop-m56-a"), "{body}");
    assert!(!body.contains("stalled"), "{body}");
}

/// A project set parallel after it ran serially: the runner and the checklist
/// of its last serial milestone stay on record, and run nothing now.
#[test]
fn the_runner_from_before_a_project_was_parallel_is_no_run() {
    let world = World::new("par-switched", json!([]));
    let file = world.dir.join("projects.json");
    let switched = |runners: Value| {
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let row = &mut doc["projects"][0];
        row["runner"] = json!({"machine": "nuc", "id": "shop-m55-a", "milestone": null,
                               "since": "2026-12-19T07:00:00Z"});
        row["plan_slug"] = json!("m55-b");
        row["plan_ticked"] = json!(6);
        row["plan_total"] = json!(6);
        row["runners"] = runners;
        std::fs::write(&file, doc.to_string()).unwrap();
    };
    switched(json!([]));
    let hub = world.hub();
    for machine in ["nuc", "mini"] {
        poll(&hub, machine, &[("shop-m55-a", "stopped")]);
    }
    let body = page(&hub, "/p/shop");
    holds(&body, &["Start on nuc", "Start on mini", ">execution<"]);
    for wrong in ["stalled", "6 of 6", "dogfooding"] {
        assert!(!body.contains(wrong), "{wrong} in {body}");
    }
    let response = hub.post_form("/p/shop/control", "do=go&machine=mini");
    assert_eq!(status_of(&response), 303, "{response}");
    assert_eq!(
        poll(&hub, "mini", &[]),
        json!([{"kind": "start", "project": "shop"}]),
        "workflow go picks the ready one"
    );

    switched(two());
    let hub = world.hub();
    let home = page(&hub, "/");
    assert!(!home.contains("6 of 6"), "{home}");
}

/// Alone, a run is drawn as a serial project's: the same page but for the
/// milestone a Resume names.
#[test]
fn one_running_milestone_shows_the_page_a_serial_project_shows() {
    let world = World::new("par-one", json!([runner("m55-b", "nuc", (3, 7), None)]));
    let serial = World::new("par-serial", json!([]));
    let row = json!({"projects": [{
        "name": "shop", "roadmap_status": "approved", "checkouts": [],
        "milestone": "m55-b", "plan_slug": "m55-b", "milestones_done": 1,
        "milestones_total": 4, "plan_ticked": 3, "plan_total": 7,
        "parallel": false, "runners": [],
        "runner": {"machine": "nuc", "id": "shop-m55-b", "since": "2026-12-20T07:00:00Z"},
    }]});
    std::fs::write(serial.dir.join("projects.json"), row.to_string()).unwrap();
    let (one, as_before) = (world.hub(), serial.hub());
    for hub in [&one, &as_before] {
        poll(hub, "nuc", &[("shop-m55-b", "working")]);
    }
    for path in ["/p/shop", "/"] {
        let drawn = |hub: &Hub| {
            page(hub, path)
                .lines()
                .filter(|l| !l.contains("/api/stamp") && !l.contains("/p/shop/plan"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(drawn(&one), drawn(&as_before), "{path}");
    }
}

/// Its Resume starts that milestone and no other.
#[test]
fn a_lone_dead_runs_resume_names_its_milestone() {
    let world = World::new(
        "par-resume",
        json!([runner("m56-a", "mini", (1, 5), Some("t1 done"))]),
    );
    let hub = world.hub();
    poll(&hub, "mini", &[("shop-m56-a", "stopped")]);
    let body = page(&hub, "/p/shop");
    holds(&body, &[">stalled<", ">Resume</button>"]);
    let response = hub.post_form("/p/shop/control", "do=go&machine=mini");
    assert_eq!(status_of(&response), 303, "{response}");
    assert_eq!(header_of(&response, "location"), Some("/p/shop"));
    assert_eq!(
        poll(&hub, "mini", &[("shop-m56-a", "stopped")]),
        json!([{"kind": "start", "project": "shop", "milestone": "m56-a"}])
    );
}

/// An older mem lists no ticks, no handoff and no landing.
#[test]
fn a_row_from_an_older_mem_still_lists_its_runners() {
    let bare = |slug: &str, machine: &str| {
        json!({"machine": machine, "id": format!("shop-{slug}"), "milestone": slug,
               "since": "2026-12-20T07:00:00Z"})
    };
    let runners = json!([bare("m55-b", "nuc"), {"machine": 7}, bare("m56-a", "mini")]);
    let world = World::new("par-older", runners);
    let hub = world.hub();
    poll(&hub, "nuc", &[("shop-m55-b", "working")]);
    poll(&hub, "mini", &[("shop-m56-a", "working")]);
    for path in ["/p/shop", "/"] {
        let body = page(&hub, path);
        holds(line(&body, "m55-b"), &["nuc", "running"]);
        holds(line(&body, "m56-a"), &["mini", "running"]);
        assert!(!line(&body, "m55-b").contains("0 of 0"), "{body}");
    }
}

#[test]
fn a_pause_reads_pausing_until_the_last_run_ends() {
    let alone = json!([runner("m56-a", "mini", (1, 5), None)]);
    for (case, runners, word) in [
        ("both", two(), "pausing"),
        ("last", alone, "pausing"),
        ("none", json!([]), "paused"),
    ] {
        let world = World::new(&format!("par-pause-{case}"), runners.clone());
        world.set(runners, Some("2026-12-20T08:00:00Z by saiful"));
        let hub = world.hub();
        poll(&hub, "nuc", &[("shop-m55-b", "working")]);
        poll(&hub, "mini", &[("shop-m56-a", "working")]);
        let body = page(&hub, "/p/shop");
        for pill in ["pausing", "paused"] {
            let shown = body.contains(&format!(">{pill}<"));
            assert_eq!(shown, pill == word, "{case}: {pill} in {body}");
        }
        assert!(body.contains("value=\"unpause\""), "{case}: {body}");
        assert!(!body.contains("value=\"go\""), "{case}: {body}");
    }
}

/// Paused with one run dead and the other live: the live one still holds
/// the pause open, and once no run lives nothing is pausing any more.
#[test]
fn a_run_that_died_under_a_pause_does_not_hold_it_open() {
    for (case, state, word) in [
        ("live", "working", "pausing"),
        ("dead", "stopped", "paused"),
    ] {
        let world = World::new(&format!("par-pause-died-{case}"), two());
        world.set(two(), Some("2026-12-20T08:00:00Z by saiful"));
        let hub = world.hub();
        poll(&hub, "nuc", &[("shop-m55-b", state)]);
        poll(&hub, "mini", &[("shop-m56-a", "stopped")]);
        let body = page(&hub, "/p/shop");
        for pill in ["pausing", "paused"] {
            let shown = body.contains(&format!(">{pill}<"));
            assert_eq!(shown, pill == word, "{case}: {pill} in {body}");
        }
    }
}

const FIVE: [&str; 5] = ["m1-a", "m1-b", "m1-c", "m2-a", "m2-b"];

/// Five milestones one agent runs, named after the first, the `parked` one
/// with a parked handoff, and a sixth that an agent of its own runs.
fn five_and_one(parked: Option<&str>) -> Value {
    let mut rows: Vec<Value> = FIVE
        .iter()
        .map(|slug| {
            let handoff = (parked == Some(*slug)).then_some("parked: waiting on #Q1");
            let mut row = runner(slug, "nuc", (1, 4), handoff);
            row["id"] = json!("shop-m1-a");
            row
        })
        .collect();
    rows.push(runner("m3-a", "mini", (2, 6), None));
    json!(rows)
}

#[test]
fn the_milestones_one_agent_runs_each_read_as_it_does() {
    for (case, state, parked, word) in [
        ("live", "working", None, ">running<"),
        ("dead", "stopped", None, ">stalled<"),
        ("parked", "stopped", Some("m1-c"), ">parked<"),
    ] {
        let world = World::new(&format!("par-group-{case}"), five_and_one(parked));
        let hub = world.hub();
        poll(&hub, "nuc", &[("shop-m1-a", state)]);
        poll(&hub, "mini", &[("shop-m3-a", "working")]);
        for path in ["/p/shop", "/"] {
            let body = page(&hub, path);
            for slug in FIVE {
                // Its name alone: each line also holds the agent's.
                holds(
                    line(&body, &format!("<b>{slug}</b>")),
                    &[word, "nuc · shop-m1-a · 1 of 4 tasks"],
                );
            }
            holds(
                line(&body, "<b>m3-a</b>"),
                &[
                    ">running<",
                    "<span class=\"meta\">mini · 2 of 6 tasks</span>",
                ],
            );
        }
    }
}
