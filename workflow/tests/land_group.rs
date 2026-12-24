//! `workflow land` of a group: the milestones one orchestrator merged onto one
//! branch, the first one's, reach main together, through the real binary.

mod devices;

use devices::{World, complained, said, tree};

const ROADMAP: &str = "\
# roadmap: gamma

- [ ] m1-a One
- [ ] m1-b Two
- [ ] m2-a Three
";
const GROUP: [&str; 3] = ["m1-a", "m1-b", "m2-a"];

/// One orchestrator on nuc with the three milestones of [`ROADMAP`].
fn started(tag: &str) -> World {
    let w = World::new(tag, ROADMAP);
    let out = w.go("nuc", &["--wide"]);
    assert_eq!(said(&out), "gamma-m1-a\n", "{}", complained(&out));
    // Counts the pushes that moved main.
    w.git(
        &w.work.at("origin.git"),
        &["config", "core.logAllRefUpdates", "always"],
    );
    w
}

/// The sha the group's branch is at. Two of them in one log line are more than
/// mem keeps in its title.
fn head(w: &World) -> String {
    w.git(&tree(w, "nuc", "m1-a"), &["rev-parse", "HEAD"])
}

fn commit(w: &World, file: &str, text: &str) -> String {
    let at = tree(w, "nuc", "m1-a");
    std::fs::write(at.join(file), text).unwrap();
    w.git(&at, &["add", "."]);
    w.git(&at, &["commit", "-q", "-m", &format!("Change {file}")]);
    head(w)
}

fn review(w: &World, slug: &str) {
    w.log("nuc", &format!("reviewed {slug} at {}", head(w)));
}

/// `slug` reviewed and merged.
fn merge(w: &World, slug: &str) {
    review(w, slug);
    merge_only(w, slug);
}

/// Two commits of `slug` on the group's branch, logged as its merge.
fn merge_only(w: &World, slug: &str) {
    let from = head(w);
    commit(w, &format!("{slug}.txt"), "half\n");
    let to = commit(w, &format!("{slug}.txt"), "built\n");
    w.log("nuc", &format!("merged {slug} at {to} from {from}"));
}

fn walk(w: &World, slug: &str) {
    w.log("nuc", &format!("walked {slug} at {}", head(w)));
}

/// The three milestones merged and walked.
fn built(tag: &str) -> World {
    let w = started(tag);
    for slug in GROUP {
        merge(&w, slug);
    }
    for slug in GROUP {
        walk(&w, slug);
    }
    w
}

/// How many pushes moved origin's main since [`started`].
fn pushes(w: &World) -> usize {
    let at = w.work.at("origin.git/logs/refs/heads/main");
    std::fs::read_to_string(at).map_or(0, |log| log.lines().count())
}

fn ticked(w: &World) -> Vec<String> {
    let text = w.work.read("roadmap.md");
    text.lines()
        .filter_map(|line| line.strip_prefix("- [x] "))
        .map(|rest| rest.split(' ').next().unwrap().to_string())
        .collect()
}

/// A landing that touched nothing: main, the ticks and the claims are as they
/// were, and it said each of `reasons` and no other refusal.
#[track_caller]
fn refused(w: &World, reasons: &[&str]) {
    let out = w.land("nuc", "m1-a");
    let text = said(&out);
    assert_eq!(out.status.code(), Some(1), "{text}{}", complained(&out));
    let refusals: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("land: refused: "))
        .collect();
    assert_eq!(refusals.len(), reasons.len(), "{text}");
    for (said, reason) in refusals.iter().zip(reasons) {
        assert!(said.contains(reason), "{said} lacks {reason}");
    }
    assert_eq!(pushes(w), 0);
    assert!(ticked(w).is_empty());
    assert_eq!(w.claims().len(), 3);
}

#[test]
fn one_push_lands_every_merged_milestone() {
    let w = built("group-land");
    let added = w.work.read("roadmap.md") + "- [ ] m3-a Four\n";
    w.work.put("roadmap.md", &added);

    let out = w.land("nuc", "m1-a");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    for slug in GROUP {
        let line = format!("landed: {slug} of gamma\n");
        assert!(said(&out).contains(&line), "{}", said(&out));
    }
    assert_eq!(pushes(&w), 1);
    assert_eq!(w.on_main().len(), 7);
    assert_eq!(ticked(&w), GROUP);
    // Its last one starts what comes next.
    assert_eq!(w.started("nuc"), ["gamma-m1-a", "gamma-m3-a"]);
    assert_eq!(w.claims(), ["claim/gamma-m3-a"]);
    assert!(!tree(&w, "nuc", "m1-a").exists());
    let calls = w.work.read("nuc/mem.log");
    for slug in GROUP {
        let unset = format!("project unset runner --milestone {slug} ");
        assert!(calls.contains(&unset), "{calls}");
    }
}

#[test]
fn a_milestone_with_no_walk_line_stops_the_landing() {
    let w = started("group-unwalked");
    for slug in GROUP {
        merge(&w, slug);
    }
    walk(&w, "m1-a");
    walk(&w, "m2-a");
    refused(&w, &["no walk line for m1-b"]);

    // In a group the line has to say which milestone has nothing to open.
    w.log("nuc", "no walk: nothing to open");
    refused(&w, &["no walk line for m1-b"]);
    w.log("nuc", "no walk: m1-b has nothing to open");
    assert_eq!(w.land("nuc", "m1-a").status.code(), Some(0));
    assert_eq!(ticked(&w), GROUP);
}

#[test]
fn a_milestone_with_no_review_line_stops_the_landing() {
    let w = started("group-unreviewed");
    for slug in GROUP {
        merge_only(&w, slug);
    }
    for slug in GROUP {
        walk(&w, slug);
    }
    review(&w, "m1-a");
    review(&w, "m2-a");
    refused(&w, &["no review line for m1-b"]);

    review(&w, "m1-b");
    assert_eq!(w.land("nuc", "m1-a").status.code(), Some(0));
    assert_eq!(ticked(&w), GROUP);
}

/// A fix for one milestone's walk may break a page another one walked.
#[test]
fn a_change_after_the_walk_names_each_milestone_not_walked_since() {
    let w = built("group-stale");
    commit(&w, "page.txt", "fixed\n");
    walk(&w, "m1-b");

    refused(&w, &["re-walk the steps", "re-walk the steps"]);
    let out = said(&w.land("nuc", "m1-a"));
    assert!(out.contains("m1-a: page.txt changed after"), "{out}");
    assert!(out.contains("m2-a: page.txt changed after"), "{out}");
    assert!(!out.contains("m1-b"), "{out}");
}

/// All three were walked at one sha, so a line that names only the sha would
/// clear them all.
#[test]
fn a_change_is_let_through_for_the_milestone_a_line_names() {
    let w = built("group-cleared");
    let walked = head(&w);
    commit(&w, "page.txt", "fixed\n");
    walk(&w, "m1-b");
    w.log(
        "nuc",
        &format!("tests-only after {walked}: no step opens it"),
    );
    refused(&w, &["m1-a: page.txt", "m2-a: page.txt"]);

    w.log(
        "nuc",
        &format!("tests-only after {walked}: m2-a opens no page"),
    );
    refused(&w, &["m1-a: page.txt"]);
    let hint = format!("log 'tests-only after {walked}: m1-a <why>'");
    let out = said(&w.land("nuc", "m1-a"));
    assert!(out.contains(&hint), "{out}");
}

#[test]
fn a_milestone_that_is_not_merged_stops_the_landing() {
    let w = started("group-unmerged");
    merge(&w, "m1-a");
    merge(&w, "m2-a");
    walk(&w, "m1-a");
    walk(&w, "m2-a");
    refused(&w, &["m1-b is not merged"]);
}

/// Its orchestrator logged no merge, or one that names no range.
#[test]
fn a_group_with_no_merge_logged_does_not_land_as_one_milestone() {
    let w = started("group-unlogged");
    for slug in GROUP {
        commit(&w, &format!("{slug}.txt"), "built\n");
    }
    walk(&w, "m1-a");
    refused(
        &w,
        &[
            "m1-a is not merged",
            "m1-b is not merged",
            "m2-a is not merged",
        ],
    );
    w.log("nuc", &format!("merged m1-b at {}", head(&w)));
    refused(
        &w,
        &[
            "m1-a is not merged",
            "log 'merged m1-b at <sha> from <sha>'",
            "m2-a is not merged",
        ],
    );
}

/// The trunk was made again without it, and its line still says merged.
#[test]
fn a_milestone_whose_commits_are_gone_stops_the_landing() {
    let w = started("group-gone");
    merge(&w, "m1-a");
    let kept = head(&w);
    merge(&w, "m1-b");
    w.git(&tree(&w, "nuc", "m1-a"), &["reset", "-q", "--hard", &kept]);
    merge(&w, "m2-a");
    for slug in GROUP {
        walk(&w, slug);
    }
    refused(&w, &["none of the commits of m1-b"]);
}

/// Stops a landing where a kill would: main is pushed, and the milestones
/// before `slug` are ticked.
fn dies_before_ticking(w: &World, slug: &str) {
    w.work.put("nuc/tick-fails", &format!("{slug}\n"));
    let out = w.land("nuc", "m1-a");
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert_eq!(pushes(w), 1);
    std::fs::remove_file(w.work.at("nuc/tick-fails")).unwrap();
}

fn finished(w: &World, out: &std::process::Output) {
    assert_eq!(out.status.code(), Some(0), "{}", complained(out));
    assert_eq!(pushes(w), 1);
    assert_eq!(ticked(w), GROUP);
    assert_eq!(w.claims(), Vec::<String>::new());
    for slug in GROUP {
        assert!(!tree(w, "nuc", slug).exists(), "{slug}");
    }
}

#[test]
fn a_landing_that_died_after_its_push_is_finished_by_the_next() {
    for (tag, dies_at, before) in [("group-died-1", "m1-b", 1), ("group-died-2", "m2-a", 2)] {
        let w = built(tag);
        dies_before_ticking(&w, dies_at);
        assert_eq!(ticked(&w), GROUP[..before]);

        let out = w.in_run("nuc", "m1-a", &["land"]).output().unwrap();

        finished(&w, &out);
        for slug in GROUP {
            let line = format!("landed: {slug} of gamma\n");
            assert!(said(&out).contains(&line), "{}", said(&out));
        }
    }
}

/// A fresh orchestrator is given what is still open, in a folder of its own,
/// and main has moved on meanwhile.
#[test]
fn a_fresh_orchestrator_finishes_a_landing_that_died() {
    let w = built("group-died-fresh");
    dies_before_ticking(&w, "m1-b");
    std::fs::write(w.work.at("nuc/agents"), "").unwrap();
    let clone = w.checkout("mini");
    w.git(&clone, &["pull", "-q"]);
    w.git(&clone, &["commit", "-q", "--allow-empty", "-m", "Later"]);
    w.git(&clone, &["push", "-q", "origin", "HEAD:main"]);
    let again = w.go("nuc", &[]);
    assert_eq!(said(&again), "gamma-m1-b\n", "{}", complained(&again));

    let out = w.in_run("nuc", "m1-b", &["land"]).output().unwrap();

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    // The other clone's is the second.
    assert_eq!(pushes(&w), 2);
    assert_eq!(ticked(&w), GROUP);
    assert_eq!(w.claims(), Vec::<String>::new());
}

/// The session died once all it landed was ticked, with one milestone parked.
/// That is its own to finish: another run lands its own milestone.
#[test]
fn another_run_does_not_finish_a_landing_that_died() {
    let w = started("group-died-other");
    let added = w.work.read("roadmap.md") + "- [ ] m3-a Four\n";
    w.work.put("roadmap.md", &added);
    for slug in ["m1-a", "m2-a"] {
        merge(&w, slug);
    }
    for slug in ["m1-a", "m2-a"] {
        walk(&w, slug);
    }
    park(&w, "m1-b");
    dies_before_ticking(&w, "m2-a");
    let last = w
        .work
        .read("roadmap.md")
        .replace("- [ ] m2-a", "- [x] m2-a");
    w.work.put("roadmap.md", &last);
    std::fs::write(w.work.at("nuc/agents"), "").unwrap();
    let next = w.go("nuc", &["--milestone", "m3-a"]);
    assert_eq!(said(&next), "gamma-m3-a\n", "{}", complained(&next));
    let out = said(&w.land("nuc", "m3-a"));
    assert!(out.contains("no walk line for m3-a"), "{out}");
    let at = tree(&w, "nuc", "m3-a");
    w.git(&at, &["commit", "-q", "--allow-empty", "-m", "Build m3-a"]);
    w.log("nuc", "no walk: nothing to open");

    let out = w.land("nuc", "m3-a");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(
        said(&out).contains("landed: m3-a of gamma"),
        "{}",
        said(&out)
    );
    assert_eq!(ticked(&w), ["m1-a", "m2-a", "m3-a"]);
    // The answer resumes the first run there.
    assert!(tree(&w, "nuc", "m1-a").exists());
}

/// Cut off before the next milestone was started, it is run again.
#[test]
fn a_landing_run_again_beside_the_parked_first_one_starts_the_next() {
    let w = started("group-again");
    for slug in ["m1-b", "m2-a"] {
        merge(&w, slug);
    }
    walk(&w, "m2-a");
    w.log("nuc", "no walk: m1-b has nothing to open");
    park(&w, "m1-a");
    let out = w.land("nuc", "m1-a");
    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    let added = w.work.read("roadmap.md") + "- [ ] m3-a Four\n";
    w.work.put("roadmap.md", &added);

    landed_without(&w, &w.land("nuc", "m1-a"), "m1-a");
}

#[test]
fn a_landing_whose_push_origin_refused_pushes_again() {
    let w = built("group-unpushed");
    w.work.script(
        "origin.git/hooks/pre-receive",
        "grep -q refs/heads/main && exit 1\nexit 0\n",
    );
    let out = w.land("nuc", "m1-a");
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(ticked(&w).is_empty());
    std::fs::remove_file(w.work.at("origin.git/hooks/pre-receive")).unwrap();

    finished(&w, &w.land("nuc", "m1-a"));
}

/// `slug` waits for Saiful: its handoff, written now, starts `parked:`.
fn park(w: &World, slug: &str) {
    let text = "parked: question #QSTN0001";
    w.handoff("nuc", slug, text, 0);
    w.work.put(&format!("nuc/handoff-{slug}.md"), text);
}

/// What a landing beside the parked `slug` leaves: the other two on main, this
/// one open and still this run's, and the next milestone started.
#[track_caller]
fn landed_without(w: &World, out: &std::process::Output, slug: &str) {
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        said(out),
        complained(out)
    );
    let others: Vec<&str> = GROUP.into_iter().filter(|other| *other != slug).collect();
    assert_eq!(ticked(w), others);
    assert_eq!(pushes(w), 1);
    let main = w.git(
        &w.work.at("origin.git"),
        &["ls-tree", "--name-only", "main"],
    );
    assert!(!main.contains(slug), "{main}");
    assert!(
        main.contains(others[0]) && main.contains(others[1]),
        "{main}"
    );
    let parked = format!("claim/gamma-{slug}");
    assert_eq!(w.claims(), [parked.as_str(), "claim/gamma-m3-a"]);
    assert_eq!(w.started("nuc"), ["gamma-m1-a", "gamma-m3-a"]);
    // The session its answer resumes stood there.
    assert!(tree(w, "nuc", "m1-a").exists());
}

#[test]
fn a_parked_milestone_holds_back_neither_the_others_nor_the_next() {
    let w = started("group-parked");
    let added = w.work.read("roadmap.md") + "- [ ] m3-a Four\n";
    w.work.put("roadmap.md", &added);
    for slug in ["m1-a", "m2-a"] {
        merge(&w, slug);
    }
    for slug in ["m1-a", "m2-a"] {
        walk(&w, slug);
    }
    park(&w, "m1-b");

    landed_without(&w, &w.land("nuc", "m1-a"), "m1-b");
}

/// It is the milestone whose branch and folder the group is built in.
#[test]
fn the_first_milestone_may_be_the_parked_one() {
    let w = started("group-parked-first");
    let added = w.work.read("roadmap.md") + "- [ ] m3-a Four\n";
    w.work.put("roadmap.md", &added);
    for slug in ["m1-b", "m2-a"] {
        merge(&w, slug);
    }
    for slug in ["m1-b", "m2-a"] {
        walk(&w, slug);
    }
    park(&w, "m1-a");

    landed_without(&w, &w.land("nuc", "m1-a"), "m1-a");
}

/// Its walk failed twice after it was merged, so the branch is made again
/// without it, and the others are walked again where it was in the way.
#[test]
fn a_milestone_parked_after_its_merge_has_to_leave_the_branch() {
    let w = started("group-left");
    let added = w.work.read("roadmap.md") + "- [ ] m3-a Four\n";
    w.work.put("roadmap.md", &added);
    let start = head(&w);
    merge(&w, "m1-a");
    let first = head(&w);
    merge(&w, "m1-b");
    let second = head(&w);
    merge(&w, "m2-a");
    for slug in ["m1-a", "m2-a"] {
        walk(&w, slug);
    }
    std::thread::sleep(std::time::Duration::from_millis(5));
    park(&w, "m1-b");
    assert_ne!(start, first);
    refused(&w, &["m1-b is parked, but its commits"]);

    let at = tree(&w, "nuc", "m1-a");
    w.git(&at, &["rebase", "-q", "--onto", &first, &second]);
    refused(
        &w,
        &[
            "m1-a: m1-b.txt changed after",
            "m2-a: m1-b.txt changed after",
        ],
    );

    walk(&w, "m1-a");
    walk(&w, "m2-a");
    landed_without(&w, &w.land("nuc", "m1-a"), "m1-b");
}

#[test]
fn a_milestone_merged_after_its_park_lands() {
    let w = started("group-answered");
    w.handoff("nuc", "m1-b", "parked: question #QSTN0001", 60);
    w.work
        .put("nuc/handoff-m1-b.md", "parked: question #QSTN0001");
    for slug in GROUP {
        merge(&w, slug);
    }
    for slug in GROUP {
        walk(&w, slug);
    }

    finished(&w, &w.land("nuc", "m1-a"));
}

/// What waits on a parked milestone was not begun, and another run may have it
/// once the parked one is through.
#[test]
fn a_milestone_that_waits_on_a_parked_one_is_given_back() {
    let w = World::new(
        "group-waits",
        &ROADMAP.replace("m2-a Three", "m2-a Three  [after: m1-b]"),
    );
    assert_eq!(said(&w.go("nuc", &["--wide"])), "gamma-m1-a\n");
    merge(&w, "m1-a");
    walk(&w, "m1-a");
    park(&w, "m1-b");
    let out = w.land("nuc", "m1-a");
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let hint = "or run workflow claim give m2-a";
    assert!(said(&out).contains(hint), "{}", said(&out));

    let give = ["claim", "give", "m2-a"];
    let out = w.in_run("nuc", "m1-a", &give).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    let out = w.land("nuc", "m1-a");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(ticked(&w), ["m1-a"]);
    assert_eq!(w.claims(), ["claim/gamma-m1-b"]);
    assert_eq!(w.started("nuc"), ["gamma-m1-a"]);
}

/// Given back after its merge, it is nobody's to tick, and its code would be
/// on main all the same.
#[test]
fn the_commits_of_a_milestone_given_back_stop_the_landing() {
    let w = built("group-given-back");
    let give = ["claim", "give", "m1-b"];
    let out = w.in_run("nuc", "m1-a", &give).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));

    let out = w.land("nuc", "m1-a");

    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let why = "m1-b is not this run's, but its commits";
    assert!(said(&out).contains(why), "{}", said(&out));
    assert_eq!(pushes(&w), 0);
}

/// The lines of a landing close with it: a milestone opened again on purpose
/// is built again.
#[test]
fn a_milestone_opened_again_is_not_ticked_by_its_old_landing() {
    let w = built("group-reopened");
    finished(&w, &w.land("nuc", "m1-a"));
    opened_again(&w, "m1-b.txt changed after");
}

/// mem would not take the line that closes the landing, so its merge is still
/// the last one logged.
#[test]
fn a_landing_that_was_not_closed_does_not_tick_a_milestone_opened_again() {
    let w = built("group-unclosed");
    finished(&w, &w.land("nuc", "m1-a"));
    let open = w.work.read("nuc/log.json").replace("landed ", "lost ");
    w.work.put("nuc/log.json", &open);
    opened_again(&w, "none of the commits of m1-b");
}

#[track_caller]
fn opened_again(w: &World, refusal: &str) {
    let open = w.work.read("roadmap.md").replace("[x] m1-b", "[ ] m1-b");
    w.work.put("roadmap.md", &open);
    std::fs::write(w.work.at("nuc/agents"), "").unwrap();
    let again = w.go("nuc", &["--milestone", "m1-b"]);
    assert_eq!(said(&again), "gamma-m1-b\n", "{}", complained(&again));
    let at = tree(w, "nuc", "m1-b");
    std::fs::write(at.join("m1-b.txt"), "half of the second try\n").unwrap();
    w.git(&at, &["commit", "-q", "-a", "-m", "Try again"]);

    let out = w.land("nuc", "m1-b");

    assert!(said(&out).contains(refusal), "{}", said(&out));
    assert_eq!(ticked(w), ["m1-a", "m2-a"]);
}
