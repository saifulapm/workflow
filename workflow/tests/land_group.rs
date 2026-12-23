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

/// The short sha the group's branch is at.
fn head(w: &World) -> String {
    w.git(
        &tree(w, "nuc", "m1-a"),
        &["rev-parse", "--short=10", "HEAD"],
    )
}

fn commit(w: &World, file: &str, text: &str) -> String {
    let at = tree(w, "nuc", "m1-a");
    std::fs::write(at.join(file), text).unwrap();
    w.git(&at, &["add", "."]);
    w.git(&at, &["commit", "-q", "-m", &format!("Change {file}")]);
    head(w)
}

/// Two commits of `slug` on the group's branch, logged as its merge.
fn merge(w: &World, slug: &str) {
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

#[test]
fn a_milestone_that_is_not_merged_stops_the_landing() {
    let w = started("group-unmerged");
    merge(&w, "m1-a");
    merge(&w, "m2-a");
    walk(&w, "m1-a");
    walk(&w, "m2-a");
    refused(&w, &["m1-b is not merged"]);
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
