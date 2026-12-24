//! `workflow go --wide` in a project set parallel: one orchestrator on a
//! group of milestones, through the real binary, on two devices.

mod devices;

use devices::{World, complained, said, tree};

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

/// A device's `go`, with a `git` before the real one on its PATH that runs
/// `script` first. `$claim` is the milestone whose claim it pushes, else
/// empty, and `$PPID` is the go.
fn go_through_git(w: &World, device: &str, args: &[&str], script: &str) -> std::process::Output {
    let path = std::env::var("PATH").unwrap();
    let real = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|git| git.exists())
        .unwrap();
    let bin = w.work.script(
        "bin/git",
        &format!(
            "claim=$(printf '%s\\n' \"$*\" | sed -n 's|^push .*:refs/heads/claim/gamma-\\([a-z0-9-]*\\).*|\\1|p')\n\
             real={}\nwork={}\n{script}\nexec \"$real\" \"$@\"",
            real.display(),
            w.work.path().display()
        ),
    );
    let path = format!("{}:{path}", bin.parent().unwrap().display());
    w.command(device, args).env("PATH", path).output().unwrap()
}

/// The agents of a device are gone, as after a reboot.
fn all_die(w: &World, device: &str) {
    std::fs::remove_file(w.work.at(&format!("{device}/agents"))).unwrap();
}

#[test]
fn a_go_killed_between_two_claims_is_taken_up_whole_by_the_next() {
    let w = World::new("wide-killed", ROADMAP);
    let killed = go_through_git(
        &w,
        "nuc",
        &["--wide"],
        "[ \"$claim\" = m1-c ] && kill -9 \"$PPID\" && exit 1",
    );
    assert_eq!(killed.status.code(), None, "{}", said(&killed));
    assert_eq!(w.claims(), claims_of(&["m1-a", "m1-b"]));
    assert!(w.started("nuc").is_empty());

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");

    assert_eq!(given(&w, "nuc"), GROUP);
    assert_eq!(w.claims(), claims_of(&GROUP));
}

/// A claim of mini's on `slug`, which origin holds no longer: its commit,
/// for a rival that is first.
fn rival(w: &World, slug: &str) -> String {
    assert_eq!(w.go("mini", &["--milestone", slug]).status.code(), Some(0));
    let origin = w.work.at("origin.git");
    let claim = format!("refs/heads/claim/gamma-{slug}");
    let sha = w.git(&origin, &["rev-parse", &claim]);
    w.git(&origin, &["update-ref", "-d", &claim]);
    sha
}

fn first_to(slug: &str, sha: &str) -> String {
    format!(
        "[ \"$claim\" = {slug} ] && \"$real\" --git-dir=\"$work/origin.git\" \
         update-ref refs/heads/claim/gamma-{slug} {sha}"
    )
}

#[test]
fn a_member_another_device_claims_first_is_left_out_with_what_waits_on_it() {
    let w = World::new("wide-lost", ROADMAP);
    let sha = rival(&w, "m1-b");

    let out = go_through_git(&w, "nuc", &["--wide"], &first_to("m1-b", &sha));

    assert_eq!(said(&out), "gamma-m1-a\n", "{}", complained(&out));
    assert_eq!(given(&w, "nuc"), ["m1-a", "m2-a", "m2-b"]);
    assert_eq!(w.claims(), claims_of(&["m1-a", "m1-b", "m2-a", "m2-b"]));
    let origin = w.work.at("origin.git");
    let now = w.git(&origin, &["rev-parse", "refs/heads/claim/gamma-m1-b"]);
    assert_eq!(now, sha, "the rival keeps its claim");
}

#[test]
fn a_group_whose_first_claim_is_lost_is_picked_again() {
    let w = World::new("wide-lost-first", ROADMAP);
    let sha = rival(&w, "m1-a");

    let out = go_through_git(&w, "nuc", &["--wide"], &first_to("m1-a", &sha));

    assert_eq!(said(&out), "gamma-m2-a\n", "{}", complained(&out));
    assert_eq!(given(&w, "nuc"), ["m2-a", "m2-b", "m2-c", "m1-b", "m1-c"]);
}

#[test]
fn a_group_parked_on_one_question_is_left_whole_and_resumed_whole() {
    for parked in ["m1-a", "m2-a"] {
        let w = World::new(&format!("wide-parked-{parked}"), ROADMAP);
        assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
        all_die(&w, "nuc");
        let handoff = format!("nuc/handoff-{parked}.md");
        w.work.put(&handoff, "parked: waits on #Q1\n");

        assert_eq!(said(&w.go("nuc", &[])), "gamma-m2-c\n", "{parked}");
        assert_eq!(given(&w, "nuc"), ["m2-c"], "{parked}");

        // Its answer starts it by the name of the milestone that asked, and
        // a setting taken back since does not split it.
        set_row(&w, "nuc", r#","wide":true"#, "");
        let resumed = w.go("nuc", &["--milestone", parked, "--beside"]);
        assert_eq!(said(&resumed), "gamma-m1-a\n", "{}", complained(&resumed));
        assert_eq!(given(&w, "nuc"), GROUP, "{parked}");
    }
}

/// It ran out of its hours, which grow with the group, and waits for nobody.
#[test]
fn a_group_stopped_at_its_hours_is_started_again() {
    let w = World::new("wide-hours", ROADMAP);
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    all_die(&w, "nuc");
    w.work
        .put("nuc/handoff-m2-a.md", "parked: 14-hour stop, at t4\n");

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), GROUP);
}

#[test]
fn a_dead_group_split_by_a_later_start_stays_split() {
    let w = World::new("wide-split", ROADMAP);
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    all_die(&w, "nuc");
    set_row(&w, "nuc", r#","wide":true"#, "");

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), ["m1-a"]);
    // The hub would show the others under the one agent that has their name
    // on record and does not build them.
    let calls = w.work.read("nuc/mem.log");
    for slug in &GROUP[1..] {
        let unset = format!("project unset runner --milestone {slug} --project gamma");
        assert!(calls.contains(&unset), "{calls}");
    }

    all_die(&w, "nuc");
    let again = w.go("nuc", &["--milestone", "m1-a"]);
    assert_eq!(said(&again), "gamma-m1-a\n", "{}", complained(&again));
    assert_eq!(given(&w, "nuc"), ["m1-a"]);
}

/// The worktree of a later member of a group, which its orchestrator makes.
fn make_tree(w: &World, device: &str, slug: &str) {
    let at = tree(w, device, slug);
    let branch = format!("cloud/gamma-{slug}");
    let clone = w.checkout(device);
    w.git(&clone, &["fetch", "-q", "origin"]);
    w.git(
        &clone,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &branch,
            at.to_str().unwrap(),
            "origin/main",
        ],
    );
}

/// `slug` built on the branch of the group's first milestone, m1-a, with the
/// log line of its merge.
fn merge(w: &World, slug: &str) {
    let at = tree(w, "nuc", "m1-a");
    let head = || w.git(&at, &["rev-parse", "HEAD"]);
    let from = head();
    std::fs::write(at.join(format!("{slug}.txt")), "built\n").unwrap();
    w.git(&at, &["add", "."]);
    w.git(&at, &["commit", "-q", "-m", &format!("Build {slug}")]);
    let to = head();
    w.log("nuc", &format!("reviewed {slug} at {to}"));
    w.log("nuc", &format!("merged {slug} at {to} from {from}"));
}

fn walk(w: &World, slug: &str) {
    let head = w.git(&tree(w, "nuc", "m1-a"), &["rev-parse", "HEAD"]);
    w.log("nuc", &format!("walked {slug} at {head}"));
}

/// A milestone was parked when the others were pushed, and its answer came
/// before the landing, cut off there, was run again.
#[test]
fn a_landing_goes_on_with_its_group_and_the_last_one_starts_the_next() {
    let w = World::new("wide-land", "- [ ] m1-a One\n- [ ] m1-b Two\n");
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), ["m1-a", "m1-b"]);
    let added = w.work.read("roadmap.md") + "- [ ] m2-a Three\n- [ ] m2-b Four\n";
    w.work.put("roadmap.md", &added);
    merge(&w, "m1-a");
    walk(&w, "m1-a");
    w.work.put("nuc/handoff-m1-b.md", "parked: waits on #Q1\n");
    w.work.put("nuc/tick-fails", "m1-a\n");
    assert_eq!(w.land("nuc", "m1-a").status.code(), Some(1));
    std::fs::remove_file(w.work.at("nuc/tick-fails")).unwrap();
    std::fs::remove_file(w.work.at("nuc/handoff-m1-b.md")).unwrap();

    let out = w.land("nuc", "m1-a");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(said(&out).contains("landed: m1-a of gamma"));
    assert!(said(&out).contains("goes on with m1-b"), "{}", said(&out));
    assert_eq!(w.started("nuc"), ["gamma-m1-a"]);
    assert_eq!(w.claims(), claims_of(&["m1-b"]));
    // The orchestrator stands there.
    assert!(tree(&w, "nuc", "m1-a").exists());

    merge(&w, "m1-b");
    walk(&w, "m1-b");
    let out = w.land("nuc", "m1-a");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(w.started("nuc"), ["gamma-m1-a", "gamma-m2-a"]);
    assert_eq!(given(&w, "nuc"), ["m2-a", "m2-b"]);
    assert_eq!(w.claims(), claims_of(&["m2-a", "m2-b"]));
    for slug in ["m1-a", "m1-b"] {
        assert!(!tree(&w, "nuc", slug).exists(), "{slug}");
    }
}

/// A later member's folder is made by its orchestrator, not by a go, and
/// nothing there says that go brought everything in.
#[test]
fn a_dead_groups_uncommitted_work_in_a_later_folder_stays() {
    let w = World::new("wide-uncommitted", "- [ ] m1-a One\n- [ ] m1-b Two\n");
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    make_tree(&w, "nuc", "m1-b");
    let work = tree(&w, "nuc", "m1-b").join("half.txt");
    std::fs::write(&work, "half done\n").unwrap();
    all_die(&w, "nuc");
    let ticked = w
        .work
        .read("roadmap.md")
        .replace("- [ ] m1-a", "- [x] m1-a");
    w.work.put("roadmap.md", &ticked);

    let out = w.go("nuc", &[]);

    assert_eq!(said(&out), "gamma-m1-b\n", "{}", complained(&out));
    assert_eq!(std::fs::read_to_string(&work).unwrap(), "half done\n");
}

/// The rows of `runners` for a group, as mem lists them on a device.
fn runners(w: &World, device: &str, slugs: &[&str], id: &str) {
    let rows: Vec<String> = slugs
        .iter()
        .map(|slug| format!(r#"{{"machine":"{device}","id":"{id}","milestone":"{slug}"}}"#))
        .collect();
    let to = format!(r#""parallel":true,"runners":[{}]"#, rows.join(","));
    set_row(w, device, r#""parallel":true"#, &to);
}

/// The hub names whichever milestone of the session it reads first, not the
/// one that asked.
#[test]
fn a_parked_group_carries_on_under_a_pause_by_any_of_its_names() {
    let w = World::new("wide-paused", ROADMAP);
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    all_die(&w, "nuc");
    runners(&w, "nuc", &GROUP, "gamma-m1-a");
    set_row(
        &w,
        "nuc",
        r#""parallel":true"#,
        r#""parallel":true,"paused":"2026-12-20T00:00:00Z by saiful""#,
    );
    let named = ["--milestone", "m1-a", "--beside"];
    assert_eq!(said(&w.go("nuc", &named)), "gamma: paused\n");

    w.work.put("nuc/handoff-m2-a.md", "parked: waits on #Q1\n");
    let other = w.go("nuc", &["--milestone", "m2-c", "--beside"]);
    assert_eq!(said(&other), "gamma: paused\n");
    assert_eq!(said(&w.go("nuc", &named)), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), GROUP);
}

#[test]
fn a_restart_that_fails_leaves_a_dead_group_its_claims() {
    let w = World::new("wide-refails", ROADMAP);
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    all_die(&w, "nuc");
    w.work.put("nuc/handoff-m1-a.md", "parked: waits on #Q1\n");
    w.work.put("nuc/new-fails", "amx: no tmux server\n");

    let out = w.go("nuc", &["--milestone", "m1-a"]);

    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert_eq!(w.claims(), claims_of(&GROUP));
    // Still the one parked run, which no start takes a part of.
    std::fs::remove_file(w.work.at("nuc/new-fails")).unwrap();
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m2-c\n");
}

#[test]
fn a_landing_that_cannot_ask_amx_leaves_the_folder_and_starts_nothing() {
    let w = World::new("wide-land-blind", "- [ ] m1-a One\n");
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");
    let added = w.work.read("roadmap.md") + "- [ ] m2-a Three\n";
    w.work.put("roadmap.md", &added);
    w.build("nuc", "m1-a");
    // It lands by its branch alone, and amx answers again by the time a start
    // would ask it.
    let real = w.work.read("nuc/amx");
    let silent = "asked=$(dirname \"$0\")/asked\n\
        [ \"$(cat \"$asked\" 2>/dev/null)\" = 11 ] || { printf 1 >>\"$asked\"; exit 1; }\n";
    w.work
        .script("nuc/amx", &real.replacen("#!/bin/sh\n", silent, 1));

    let out = w.land("nuc", "m1-a");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(tree(&w, "nuc", "m1-a").exists());
    assert_eq!(w.started("nuc"), ["gamma-m1-a"]);
    let why = complained(&out);
    assert!(why.contains("run workflow go gamma"), "{why}");
}

#[test]
fn a_running_group_finishes_after_the_setting_is_unset() {
    let w = World::new("wide-unset-live", "- [ ] m1-a One\n- [ ] m1-b Two\n");
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    let added = w.work.read("roadmap.md") + "- [ ] m2-a Three\n- [ ] m2-b Four\n";
    w.work.put("roadmap.md", &added);
    set_row(&w, "nuc", r#","wide":true"#, "");

    merge(&w, "m1-a");
    merge(&w, "m1-b");
    walk(&w, "m1-a");
    walk(&w, "m1-b");
    let out = w.land("nuc", "m1-a");
    assert_eq!(out.status.code(), Some(0), "{}", said(&out));
    assert_eq!(given(&w, "nuc"), ["m2-a"]);
}

/// What an orchestrator hands back is another run's: its claim says so.
#[test]
fn a_member_handed_back_is_neither_waited_for_nor_cleared() {
    let w = World::new("wide-handed", "- [ ] m1-a One\n- [ ] m1-b Two\n");
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    let first = tree(&w, "nuc", "m1-a");
    w.git(
        &first,
        &["commit", "-q", "--allow-empty", "-m", "Only here"],
    );
    let origin = w.work.at("origin.git");
    w.git(
        &origin,
        &["update-ref", "-d", "refs/heads/claim/gamma-m1-a"],
    );
    make_tree(&w, "nuc", "m1-b");
    w.build("nuc", "m1-b");

    let out = w.land("nuc", "m1-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(!said(&out).contains("goes on with"), "{}", said(&out));
    let log = w.git(
        &w.checkout("nuc"),
        &["log", "--format=%s", "cloud/gamma-m1-a"],
    );
    assert!(log.contains("Only here"), "{log}");
}

/// `workflow claim give <slug>` as the group's orchestrator, which stands in
/// the folder of its first milestone.
fn give(w: &World, slug: &str) -> std::process::Output {
    w.in_run("nuc", "m1-a", &["claim", "give", slug])
        .output()
        .unwrap()
}

#[test]
fn a_member_given_back_is_free_for_another_run() {
    let w = World::new("wide-give", "- [ ] m1-a One\n- [ ] m1-b Two\n");
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    let none = "nothing ready: each open milestone of gamma runs\n";
    assert_eq!(said(&w.go("mini", &[])), none);

    let out = give(&w, "m1-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(said(&out), "claim: m1-b of gamma is given back\n");
    assert_eq!(w.claims(), claims_of(&["m1-a"]));
    let calls = w.work.read("nuc/mem.log");
    assert!(
        calls.contains("project unset runner --milestone m1-b "),
        "{calls}"
    );
    assert_eq!(said(&w.go("mini", &[])), "gamma-m1-b\n");
}

#[test]
fn only_a_later_member_of_this_run_is_given_back() {
    let w = World::new(
        "wide-give-not",
        "- [ ] m1-a One\n- [ ] m1-b Two\n- [ ] m2-a Three  [solo]\n",
    );
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    assert_eq!(said(&w.go("mini", &[])), "gamma-m2-a\n");
    let before = w.claims();

    // Another start would put a second session in the folder of this one.
    let out = give(&w, "m1-a");
    assert_eq!(out.status.code(), Some(2));
    let why = complained(&out);
    assert!(why.contains("give the others back"), "{why}");
    let out = give(&w, "m2-a");
    assert_eq!(out.status.code(), Some(2));
    let why = complained(&out);
    assert!(why.contains("m2-a is not claimed by this run"), "{why}");

    assert_eq!(w.claims(), before);
}

#[test]
fn a_member_another_run_here_took_up_is_not_waited_for() {
    let w = World::new("wide-taken-up", "- [ ] m1-a One\n- [ ] m1-b Two\n");
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    let origin = w.work.at("origin.git");
    w.git(
        &origin,
        &["update-ref", "-d", "refs/heads/claim/gamma-m1-b"],
    );
    let taken = w.go("nuc", &["--milestone", "m1-b", "--beside"]);
    assert_eq!(said(&taken), "gamma-m1-b\n", "{}", complained(&taken));
    let added = w.work.read("roadmap.md") + "- [ ] m2-a Three\n";
    w.work.put("roadmap.md", &added);

    w.build("nuc", "m1-a");
    let out = w.land("nuc", "m1-a");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(
        w.started("nuc"),
        ["gamma-m1-a", "gamma-m1-b", "gamma-m2-a"],
        "{}",
        said(&out)
    );
}

/// The hub records a run again as it resumes it, so a park from before that
/// holds nothing once the agent has died.
#[test]
fn a_group_that_died_after_its_answer_is_started_again() {
    let w = World::new("wide-answered", ROADMAP);
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    all_die(&w, "nuc");
    w.work.put("nuc/handoff-m1-b.md", "parked: waits on #Q1\n");
    runners(&w, "nuc", &GROUP, "gamma-m1-a");
    let times = |handoff: &str| {
        format!(r#""milestone":"m1-b","since":"2026-12-23T15:43:48Z","handoff_at":"{handoff}""#)
    };
    let parked = times("2026-12-23T16:00:00.5Z");
    set_row(&w, "nuc", r#""milestone":"m1-b""#, &parked);
    assert_eq!(goal_of(&said(&w.go("nuc", &["--dry-run"]))), ["m2-c"]);

    set_row(&w, "nuc", &parked, &times("2026-12-23T15:42:56.5Z"));

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-a\n");
    assert_eq!(given(&w, "nuc"), GROUP);
}
