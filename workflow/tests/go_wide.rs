//! `workflow go --wide` in a project set parallel: one orchestrator on a
//! group of milestones, through the real binary, on two devices.

mod devices;

use devices::{World, complained, said};

/// Two groups of milestones, their lines mixed, and a sixth that finds the
/// group full.
const ROADMAP: &str = "\
# roadmap: gamma

- [ ] m1-a One
- [ ] m2-a Two
- [ ] m1-b Three
- [ ] m2-b Four
- [ ] m1-c Five  [after: m1-b]
- [ ] m2-c Six
";

const GROUP: [&str; 5] = ["m1-a", "m1-b", "m1-c", "m2-a", "m2-b"];

/// The milestones the last agent started on a device was given, in order.
#[track_caller]
fn given(w: &World, device: &str) -> Vec<String> {
    let log = w.work.read(&format!("{device}/amx.log"));
    goal_of(log.lines().rfind(|line| line.starts_with("new ")).unwrap())
}

/// The milestones a goal in `line` names.
#[track_caller]
fn goal_of(line: &str) -> Vec<String> {
    let goal = line.split("/goal Milestone").nth(1).expect(line);
    let slugs = goal.trim_start_matches('s').split(" of gamma ").next();
    slugs.unwrap().split(',').map(|s| s.trim().into()).collect()
}

/// The milestones of `project set runner` calls on a device, in order, each
/// with the agent recorded for it.
fn recorded(w: &World, device: &str) -> Vec<(String, String)> {
    w.work
        .read(&format!("{device}/mem.log"))
        .lines()
        .filter_map(|line| line.strip_prefix("project set runner "))
        .map(|rest| {
            let words: Vec<&str> = rest.split_whitespace().collect();
            (words[3].to_string(), words[1].to_string())
        })
        .collect()
}

fn claims_of(slugs: &[&str]) -> Vec<String> {
    slugs.iter().map(|s| format!("claim/gamma-{s}")).collect()
}

/// `mem project set <key> on`, or unset, on a device: what its list says.
fn set_row(w: &World, device: &str, from: &str, to: &str) {
    let file = format!("{device}/projects.json");
    let row = w.work.read(&file);
    assert!(row.contains(from), "{row}");
    w.work.put(&file, &row.replace(from, to));
}

#[test]
fn one_orchestrator_starts_on_five_milestones() {
    let w = World::new("wide-five", ROADMAP);

    let out = w.go("nuc", &["--wide"]);

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(said(&out), "gamma-m1-a\n");
    assert_eq!(complained(&out), "");
    assert_eq!(w.started("nuc"), ["gamma-m1-a"]);
    assert_eq!(given(&w, "nuc"), GROUP);
    assert_eq!(w.claims(), claims_of(&GROUP));
    let all = GROUP.map(|slug| (slug.to_string(), "gamma-m1-a".to_string()));
    assert_eq!(recorded(&w, "nuc"), all);
    // mem reads each milestone off the folder a call stands in.
    let new = w.work.read("nuc/amx.log");
    assert!(new.contains(r#"{"env":{"MEM_PROJECT":"gamma"}}"#), "{new}");
}

#[test]
fn a_milestone_that_waits_on_one_outside_the_group_is_left_out() {
    let w = World::new(
        "wide-outside",
        "- [ ] m1-a One\n- [ ] m1-b Two  [after: m2-a]\n- [ ] m1-c Three\n\
- [ ] m2-a Four\n- [ ] m3-a Five\n- [ ] m3-b Six  [after: m3-a]\n",
    );
    // Another device runs m2-a, so what waits on it waits outside the group.
    assert_eq!(
        said(&w.go("mini", &["--milestone", "m2-a"])),
        "gamma-m2-a\n"
    );

    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");

    assert_eq!(given(&w, "nuc"), ["m1-a", "m1-c", "m3-a", "m3-b"]);
}

#[test]
fn the_group_holds_the_order_it_can_be_built_in() {
    let w = World::new(
        "wide-order",
        "- [ ] m1-a One\n- [ ] m1-b Two  [after: m1-c]\n- [ ] m1-c Three\n",
    );
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), ["m1-a", "m1-c", "m1-b"]);
}

#[test]
fn an_unapproved_roadmap_is_refused_and_leaves_no_setting() {
    let w = World::new("wide-draft", ROADMAP);
    set_row(&w, "nuc", "approved", "draft");

    let out = w.go("nuc", &["--wide"]);

    assert_eq!(out.status.code(), Some(2));
    assert!(complained(&out).contains("the roadmap is not approved"));
    assert!(w.claims().is_empty());
    assert!(!w.work.read("nuc/mem.log").contains("project set"));
}

#[test]
fn a_dry_run_names_the_group_and_leaves_nothing() {
    let w = World::new("wide-dry", ROADMAP);

    let out = w.go("nuc", &["--wide", "--dry-run"]);

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(said(&out).contains("--name gamma-m1-a "), "{}", said(&out));
    assert_eq!(goal_of(&said(&out)), GROUP);
    assert!(w.claims().is_empty());
    assert!(w.started("nuc").is_empty());
    let calls = w.work.read("nuc/mem.log");
    assert!(!calls.contains("project set"), "{calls}");
}

#[test]
fn the_last_open_milestone_is_a_group_of_one() {
    let w = World::new("wide-one", "- [x] m1-a One\n- [ ] m1-b Two\n");

    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-b\n");

    assert_eq!(given(&w, "nuc"), ["m1-b"]);
    let new = w.work.read("nuc/amx.log");
    assert!(
        new.contains(r#"{"env":{"MEM_MILESTONE":"m1-b","MEM_PROJECT":"gamma"}}"#),
        "{new}"
    );
}

#[test]
fn a_project_not_set_parallel_is_told_how_to_be() {
    let w = World::new("wide-serial", ROADMAP);
    set_row(&w, "nuc", r#""parallel":true"#, r#""parallel":false"#);

    let out = w.go("nuc", &["--wide"]);

    assert_eq!(out.status.code(), Some(2), "{}", said(&out));
    let why = complained(&out);
    assert!(why.contains("`mem project set parallel on`"), "{why}");
    assert!(w.started("nuc").is_empty());
    assert!(!w.work.has("nuc/mem.log") || !w.work.read("nuc/mem.log").contains("project set"));
}

#[test]
fn a_solo_milestone_that_is_first_runs_alone() {
    let w = World::new(
        "wide-solo-first",
        "- [ ] m1-a One  [solo]\n- [ ] m1-b Two\n- [ ] m2-a Three\n",
    );
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), ["m1-a"]);
    assert_eq!(w.claims(), claims_of(&["m1-a"]));
}

#[test]
fn a_solo_milestone_and_what_waits_on_it_stay_out_of_a_group() {
    // The mark stands before or after what the milestone waits on, and a
    // title that speaks of it is no mark.
    for (at, line) in [
        ("last", "- [ ] m1-b Pay  [after: m0-a]  [solo]"),
        ("first", "- [ ] m1-b Pay  [solo]  [after: m0-a]"),
    ] {
        let roadmap = format!(
            "- [x] m0-a Zero\n- [ ] m1-a One\n{line}\n- [ ] m1-c Three  [after: m1-b]\n\
- [ ] m2-a The [solo] mark is shown\n"
        );
        let w = World::new(&format!("wide-solo-{at}"), &roadmap);
        assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
        assert_eq!(given(&w, "nuc"), ["m1-a", "m2-a"], "{line}");
    }
}

#[test]
fn every_later_start_takes_a_group_until_the_setting_is_unset() {
    let w = World::new("wide-kept", ROADMAP);
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    let calls = w.work.read("nuc/mem.log");
    assert!(
        calls.contains("project set wide on --project gamma"),
        "{calls}"
    );
    std::fs::remove_file(w.work.at("nuc/agents")).unwrap();

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), GROUP);

    std::fs::remove_file(w.work.at("nuc/agents")).unwrap();
    set_row(&w, "nuc", r#","wide":true"#, "");
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), ["m1-a"]);
}

#[test]
fn a_thread_of_the_claude_project_takes_one_whatever_the_setting_says() {
    let w = World::new("wide-thread", ROADMAP);
    set_row(
        &w,
        "cloud",
        r#""parallel":true"#,
        r#""parallel":true,"wide":true"#,
    );

    let prompt = said(&w.thread("cse_01A").output().unwrap());

    assert!(prompt.starts_with("Land milestone m1-a"), "{prompt}");
    assert_eq!(w.claims(), claims_of(&["m1-a"]));
}

#[test]
fn a_member_of_a_running_group_is_started_by_no_other_go() {
    let w = World::new("wide-running", ROADMAP);
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");

    // The other device gets what is left, and so does a start beside it.
    let named = w.go("mini", &["--milestone", "m1-b"]);
    assert_eq!(named.status.code(), Some(2), "{}", said(&named));
    let why = complained(&named);
    assert!(
        why.contains("m1-b is claimed by gamma-m1-a on nuc"),
        "{why}"
    );
    let here = w.go("nuc", &["--milestone", "m2-b", "--beside"]);
    assert_eq!(here.status.code(), Some(2), "{}", said(&here));

    let again = w.go("nuc", &["--wide"]);
    assert_eq!(again.status.code(), Some(2), "{}", said(&again));
    let why = complained(&again);
    assert!(why.contains("gamma-m1-a runs m1-a, m1-b"), "{why}");
    assert!(why.contains("--beside"), "{why}");

    assert_eq!(said(&w.go("nuc", &["--wide", "--beside"])), "gamma-m2-c\n");
    assert_eq!(given(&w, "nuc"), ["m2-c"]);
}

#[test]
fn a_group_amx_would_not_start_leaves_no_claim() {
    let w = World::new("wide-fails", ROADMAP);
    w.work.put("nuc/new-fails", "amx: no tmux server\n");

    let out = w.go("nuc", &["--wide"]);

    assert_eq!(out.status.code(), Some(1));
    assert!(w.claims().is_empty(), "{:?}", w.claims());
    assert!(recorded(&w, "nuc").is_empty());
}
