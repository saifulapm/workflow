//! `workflow check add <heading>` through the real binary, with a script in
//! the place of mem (`$WORKFLOW_MEM`): `wiki lessons` prints the lessons
//! page, and `plan checks-next` reads and, with --stdin, writes the stored
//! plan in a file, the way mem refuses a missing one (exit 1, "no stored
//! plan"). The write waits a little, so two adds started together overlap.

#[path = "../src/scratch.rs"]
mod scratch;

use std::process::{Child, Command, Output, Stdio};
use std::sync::RwLock;

use scratch::Scratch;

/// A child forked while another test's fake mem is still open for writing
/// holds that file open, and its exec then fails with "Text file busy".
static FORKS: RwLock<()> = RwLock::new(());

const PLAN_VALUES: &str =
    "2026-12-14: a plan named values the API does not take (ebdfy-admin m57, again)";

/// A lessons page with six unenforced Checks, one enforced and one judgement.
const LESSONS: &str = "# Lessons

Read at start.

## 2026-12-15: a parked handoff named the resuming task itself
Judgement: a parked handoff's resume test names only outside events.

## 2026-12-15: a commit subject over 72 characters cost a gate
Check: unenforced, so a task: `workflow guard` refuses a long subject.

## 2026-12-14: a rebase resolution committed git's diff3 base marker
Check: unenforced, so a task: hygiene refuses a staged `|||||||` line.

## 2026-12-14: a plan named values the API does not take (ebdfy-admin m57, again)
Check: unenforced, so a task: the plan skill checks each value a plan's Decisions list against the API schema.

## 2026-12-14: an orchestrator's cleanup deleted a walk's cited screenshots
Check: unenforced, so a task: `workflow guard` refuses an `rm -rf` of a cited folder.

## 2026-12-13: a worktree lacked codec.wasm, a sixth time
Check: unenforced, so a task: `workflow worktree create` copies ignored files a test loads.

## 2026-12-13: a lint check cut by head hid errors
Check: unenforced, so a task: `workflow guard` refuses a lint piped into head.

## 2026-12-11: a reaped wave suite parked a finished milestone
Check: enforced by workflow/src/guard_bash/suite.rs
";

/// Every unenforced heading of [`LESSONS`], oldest last as the page has them.
const HEADINGS: [&str; 6] = [
    "2026-12-15: a commit subject over 72 characters cost a gate",
    "2026-12-14: a rebase resolution committed git's diff3 base marker",
    PLAN_VALUES,
    "2026-12-14: an orchestrator's cleanup deleted a walk's cited screenshots",
    "2026-12-13: a worktree lacked codec.wasm, a sixth time",
    "2026-12-13: a lint check cut by head hid errors",
];

fn world(tag: &str) -> Scratch {
    let w = Scratch::new(tag);
    w.put("lessons.md", LESSONS);
    let _writing = FORKS.write().unwrap_or_else(|e| e.into_inner());
    w.script(
        "mem",
        r#"
dir=$(dirname "$0")
echo "$*" >>"$dir/mem.log"
case "$*" in
  "wiki lessons --project workflow") cat "$dir/lessons.md" ;;
  "plan checks-next --project workflow")
    [ -e "$dir/plan.md" ] || { echo "mem: no stored plan 'checks-next'" >&2; exit 1; }
    cat "$dir/plan.md" ;;
  "roadmap --project workflow")
    [ -f "$dir/roadmap-refused" ] && { echo "mem: refused" >&2; exit 1; }
    [ ! -f "$dir/roadmap.md" ] || cat "$dir/roadmap.md" ;;
  "roadmap --project workflow --untick checks-next")
    sed -i 's/^- \[x\] checks-next /- [ ] checks-next /' "$dir/roadmap.md" ;;
  "plan checks-next --project workflow --stdin")
    [ -f "$dir/plan-refused" ] && { echo "mem: refused" >&2; exit 2; }
    cat >"$dir/incoming"; sleep 0.3; mv "$dir/incoming" "$dir/plan.md" ;;
  "plan c3-walks --project workflow")
    [ -f "$dir/c3.md" ] || { echo "mem: no stored plan 'c3-walks'" >&2; exit 1; }
    cat "$dir/c3.md" ;;
  "wiki spec-retro#c3 --project workflow") cat "$dir/spec.md" ;;
  "wiki spec-retro#gone --project workflow")
    echo "mem: no section 'gone' in spec-retro" >&2; exit 1 ;;
  *) echo "fake mem: unexpected $*" >&2; exit 9 ;;
esac
"#,
    );
    w
}

fn command(w: &Scratch, heading: &str) -> Command {
    workflow(w, &["check", "add", heading])
}

fn workflow(w: &Scratch, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_workflow"));
    cmd.args(args)
        .env("WORKFLOW_MEM", w.at("mem"))
        .env("HOME", w.path())
        .env_remove("XDG_STATE_HOME");
    cmd
}

fn add(w: &Scratch, heading: &str) -> Output {
    let _forking = FORKS.read().unwrap_or_else(|e| e.into_inner());
    command(w, heading).output().unwrap()
}

fn spawn(w: &Scratch, heading: &str) -> Child {
    let _forking = FORKS.read().unwrap_or_else(|e| e.into_inner());
    command(w, heading)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The stored plan's behaviour headings, as `### N. <heading>` lines.
fn behaviours(w: &Scratch) -> Vec<String> {
    std::fs::read_to_string(w.at("plan.md"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with("### "))
        .map(str::to_string)
        .collect()
}

#[test]
fn the_first_add_stores_the_plan_with_the_lessons_check() {
    let w = world("check-first");
    let out = add(&w, PLAN_VALUES);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), "checks-next holds 1\n");
    let plan = std::fs::read_to_string(w.at("plan.md")).unwrap();
    assert!(plan.starts_with("# plan: checks-next\n"), "{plan}");
    assert_eq!(behaviours(&w), [format!("### 1. {PLAN_VALUES}")]);
    assert!(
        plan.contains(
            "Check: unenforced, so a task: the plan skill checks each value a plan's Decisions list against the API schema."
        ),
        "{plan}"
    );
}

#[test]
fn a_heading_without_an_unenforced_check_is_refused() {
    let w = world("check-unknown");
    for heading in [
        "2026-12-11: a reaped wave suite parked a finished milestone",
        "2026-12-15: a parked handoff named the resuming task itself",
        "2026-12-01: no such lesson",
    ] {
        let out = add(&w, heading);
        assert_eq!(out.status.code(), Some(2), "{heading}");
        assert!(
            stderr(&out).contains("no unenforced Check with that heading"),
            "{heading}: {}",
            stderr(&out)
        );
    }
    assert!(!w.at("plan.md").exists());
}

#[test]
fn the_same_heading_twice_is_kept_once() {
    let w = world("check-twice");
    assert_eq!(add(&w, PLAN_VALUES).status.code(), Some(0));
    let out = add(&w, PLAN_VALUES);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), "already in checks-next\n");
    assert_eq!(behaviours(&w).len(), 1);
}

#[test]
fn the_fifth_add_names_the_line_to_run_and_a_sixth_is_refused() {
    let w = world("check-fifth");
    for (n, heading) in HEADINGS[..4].iter().enumerate() {
        let out = add(&w, heading);
        assert_eq!(stdout(&out), format!("checks-next holds {}\n", n + 1));
    }
    let fifth = add(&w, HEADINGS[4]);
    assert_eq!(fifth.status.code(), Some(0));
    assert_eq!(
        stdout(&fifth),
        "checks-next holds 5\nrun: workflow go workflow --milestone checks-next\n"
    );
    let sixth = add(&w, HEADINGS[5]);
    assert_eq!(sixth.status.code(), Some(2));
    assert!(
        stderr(&sixth).contains("checks-next is full (5); it runs first"),
        "{}",
        stderr(&sixth)
    );
    let held = behaviours(&w);
    assert_eq!(held.len(), 5);
    for (n, heading) in HEADINGS[..5].iter().enumerate() {
        assert_eq!(held[n], format!("### {}. {heading}", n + 1));
    }
}

#[test]
fn two_adds_at_once_both_keep_their_lines() {
    let w = world("check-race");
    let one = spawn(&w, HEADINGS[0]);
    let two = spawn(&w, HEADINGS[1]);
    let one = one.wait_with_output().unwrap();
    let two = two.wait_with_output().unwrap();
    assert_eq!(one.status.code(), Some(0), "{}", stderr(&one));
    assert_eq!(two.status.code(), Some(0), "{}", stderr(&two));
    let mut said = [stdout(&one), stdout(&two)];
    said.sort();
    assert_eq!(said, ["checks-next holds 1\n", "checks-next holds 2\n"]);
    assert_eq!(behaviours(&w).len(), 2);
}

#[test]
fn a_mem_that_fails_to_read_the_plan_writes_nothing() {
    let w = world("check-memfail");
    // A plan mem cannot read for another reason than its absence.
    std::fs::create_dir(w.at("plan.md")).unwrap();
    let out = add(&w, PLAN_VALUES);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(w.at("plan.md").is_dir());
}

fn refill(w: &Scratch) -> Output {
    let _forking = FORKS.read().unwrap_or_else(|e| e.into_inner());
    workflow(w, &["check", "refill"]).output().unwrap()
}

const LANDED: &str = "# roadmap: retro\n\n- [x] c3-walks Walks\n- [x] checks-next Checks\n";

#[test]
fn a_landed_checks_next_opens_again_with_the_oldest_five_checks() {
    let w = world("check-refill");
    w.put("roadmap.md", LANDED);
    w.put(
        "plan.md",
        "# plan: checks-next\n\n### 1. built already\nCheck: x\n",
    );
    let out = refill(&w);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        "checks-next holds 5\nrun: workflow go workflow --milestone checks-next\n"
    );
    let roadmap = std::fs::read_to_string(w.at("roadmap.md")).unwrap();
    assert!(roadmap.contains("- [ ] checks-next Checks"), "{roadmap}");
    let oldest: Vec<String> = HEADINGS[1..]
        .iter()
        .rev()
        .enumerate()
        .map(|(n, h)| format!("### {}. {h}", n + 1))
        .collect();
    assert_eq!(behaviours(&w), oldest);
}

#[test]
fn a_refill_with_two_checks_left_holds_two() {
    let w = world("check-refill-two");
    w.put("roadmap.md", LANDED);
    let two: String = LESSONS
        .split("\n## ")
        .filter(|lesson| !lesson.contains("Check: unenforced") || lesson.starts_with("2026-12-13"))
        .collect::<Vec<_>>()
        .join("\n## ");
    w.put("lessons.md", &two);
    let out = refill(&w);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), "checks-next holds 2\n");
    assert_eq!(behaviours(&w).len(), 2);
}

#[test]
fn a_checks_next_that_has_not_landed_is_not_refilled() {
    let w = world("check-refill-open");
    w.put(
        "roadmap.md",
        "# roadmap: retro\n\n- [ ] checks-next Checks\n",
    );
    let out = refill(&w);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("checks-next has not landed"),
        "{}",
        stderr(&out)
    );
    assert!(!w.at("plan.md").exists());

    w.put("roadmap.md", "# roadmap: retro\n\n- [x] c3-walks Walks\n");
    let out = refill(&w);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("no checks-next line on workflow's roadmap"),
        "{}",
        stderr(&out)
    );
}

/// An open line over the old plan, whose Checks are built, reads as full and
/// would start again: a plan mem refuses leaves the line ticked.
#[test]
fn a_refill_whose_plan_is_refused_leaves_the_line_ticked() {
    let w = world("check-refill-refused");
    w.put("roadmap.md", LANDED);
    w.put("plan-refused", "");
    let out = refill(&w);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let roadmap = std::fs::read_to_string(w.at("roadmap.md")).unwrap();
    assert!(roadmap.contains("- [x] checks-next Checks"), "{roadmap}");
}

/// The spec section c3-walks' plan names cites the lessons of 12-13; a
/// Decisions line of the plan cites that of 12-15. A date with no "lesson"
/// before it, and one in a behaviour, cite none.
const SPEC: &str =
    "## c3\n\n13. **Worktrees.** They hold it (#AB; lessons 2026-11-23, 12-13 and 12-04).\n";
const C3: &str = "# plan: c3-walks

Spec: spec-retro#c3

## Decisions
- The subject is cut at 72 (lesson 2026-12-15). (agent, #CD, read 2026-12-14 at e8c656c)

## Behaviours

### 1. Not the lesson 2026-12-14
After: none
";
const C3_OPEN: &str = "# roadmap: retro\n\n- [ ] c3-walks Walks\n- [x] checks-next Checks\n";

/// c2-briefs and c3-walks each found behaviours of their own plans built
/// already by checks-next, which had taken the same lessons first.
#[test]
fn a_lesson_an_open_milestones_plan_holds_is_not_added() {
    let w = world("check-held");
    w.put("roadmap.md", C3_OPEN);
    w.put("c3.md", C3);
    w.put("spec.md", SPEC);
    for heading in [HEADINGS[0], HEADINGS[4]] {
        let out = add(&w, heading);
        assert_eq!(out.status.code(), Some(0), "{heading}: {}", stderr(&out));
        assert_eq!(
            stdout(&out),
            format!("skipped, c3-walks builds it: {heading}\n")
        );
    }
    assert!(!w.at("plan.md").exists());
    let out = add(&w, PLAN_VALUES);
    assert_eq!(stdout(&out), "checks-next holds 1\n", "{}", stderr(&out));
}

#[test]
fn a_landed_milestones_plan_holds_no_lesson_back() {
    let w = world("check-held-landed");
    w.put("roadmap.md", LANDED);
    w.put("c3.md", C3);
    w.put("spec.md", SPEC);
    let out = add(&w, HEADINGS[0]);
    assert_eq!(stdout(&out), "checks-next holds 1\n", "{}", stderr(&out));
}

#[test]
fn a_refill_passes_over_the_lessons_an_open_milestones_plan_holds() {
    let w = world("check-refill-held");
    w.put("roadmap.md", C3_OPEN);
    w.put("c3.md", C3);
    w.put("spec.md", SPEC);
    let out = refill(&w);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!(
            "skipped, c3-walks builds it: {}\nskipped, c3-walks builds it: {}\nskipped, c3-walks builds it: {}\nchecks-next holds 3\n",
            HEADINGS[5], HEADINGS[4], HEADINGS[0]
        )
    );
    assert_eq!(
        behaviours(&w),
        [
            format!("### 1. {}", HEADINGS[3]),
            format!("### 2. {}", HEADINGS[2]),
            format!("### 3. {}", HEADINGS[1]),
        ]
    );
}

/// A section's anchor holds its heading's ids, so an id added to the heading
/// breaks the plans that cite it: two of k1's four no longer resolve. The
/// refill runs after the tick, so a failure there left checks-next closed.
#[test]
fn a_spec_section_that_is_gone_is_named_and_stops_nothing() {
    let w = world("check-spec-gone");
    w.put("roadmap.md", C3_OPEN);
    w.put(
        "c3.md",
        &C3.replace("spec-retro#c3", "spec-retro#gone, spec-retro#c3"),
    );
    w.put("spec.md", SPEC);
    let out = add(&w, HEADINGS[4]);
    assert_eq!(
        stdout(&out),
        format!("skipped, c3-walks builds it: {}\n", HEADINGS[4]),
        "{}",
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("mem cannot read c3-walks's spec spec-retro#gone"),
        "{}",
        stderr(&out)
    );
    let out = refill(&w);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).ends_with("checks-next holds 3\n"), "{out:?}");
}

#[test]
fn a_roadmap_mem_cannot_read_adds_nothing() {
    let w = world("check-roadmap-refused");
    w.put("roadmap-refused", "");
    let out = add(&w, PLAN_VALUES);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(!w.at("plan.md").exists());
}
