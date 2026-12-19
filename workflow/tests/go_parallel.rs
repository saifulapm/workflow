//! `workflow go` in a project set parallel, through the real binary. Two
//! clones of one bare origin stand for two devices, each with a mem and an
//! amx of its own: scripts that record their calls.

#[path = "../src/scratch.rs"]
mod scratch;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use scratch::Scratch;

const ROADMAP: &str = "\
# roadmap: gamma

- [x] m55-a One
- [ ] m55-b Two  [after: m55-a]
- [ ] m55-c Three  [after: m55-b]
- [ ] m56-a Four  [after: m55-a]
";

/// An origin whose main holds one commit, and the clones `nuc` and `mini`.
struct World {
    work: Scratch,
}

impl World {
    fn new(tag: &str, roadmap: &str) -> World {
        let work = Scratch::new(tag);
        work.put(
            "gitconfig",
            "[user]\n\tname = t\n\temail = t@t\n[init]\n\tdefaultBranch = main\n",
        );
        work.put("roadmap.md", roadmap);
        let w = World { work };
        let origin = w.work.at("origin.git");
        let origin = origin.to_str().unwrap();
        w.git(w.work.path(), &["init", "-q", "--bare", origin]);
        for device in ["nuc", "mini"] {
            let clone = w.checkout(device);
            let clone_arg = clone.to_str().unwrap();
            w.git(w.work.path(), &["clone", "-q", origin, clone_arg]);
            if device == "nuc" {
                w.work.put("nuc/gamma/shared.txt", "one\n");
                w.git(&clone, &["add", "."]);
                w.git(&clone, &["commit", "-q", "-m", "start"]);
                w.git(&clone, &["push", "-q", "origin", "HEAD:main"]);
            }
            w.work.put(
                &format!("{device}/projects.json"),
                &format!(
                    r#"{{"projects":[{{"name":"gamma","parallel":true,"checkouts":["{clone_arg}"],"roadmap_status":"approved"}}]}}"#
                ),
            );
            w.work.put(&format!("{device}/ls.json"), "[]");
            w.work.script(
                &format!("{device}/mem"),
                r#"
dir=$(dirname "$0")
echo "$*" >>"$dir/mem.log"
case "$1" in
projects) cat "$dir/projects.json" ;;
roadmap) cat "$dir/../roadmap.md" ;;
finding) [ -f "$dir/findings-$5.json" ] && cat "$dir/findings-$5.json" || echo '{"items":[]}' ;;
project) [ "$2" = set ] ;;
*) exit 1 ;;
esac
"#,
            );
            w.work.script(
                &format!("{device}/amx"),
                r#"
dir=$(dirname "$0")
echo "$*" >>"$dir/amx.log"
case "$1" in
ls) cat "$dir/ls.json" ;;
new) [ -f "$dir/new-fails" ] && { cat "$dir/new-fails" >&2; exit 1; }; echo "started $3" ;;
esac
"#,
            );
        }
        w
    }

    fn checkout(&self, device: &str) -> PathBuf {
        self.work.at(&format!("{device}/gamma"))
    }

    fn command(&self, device: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_workflow"));
        command
            .args(["go", "gamma"])
            .args(args)
            .env("WORKFLOW_MEM", self.work.at(&format!("{device}/mem")))
            .env("WORKFLOW_AMX", self.work.at(&format!("{device}/amx")))
            .env("WORKFLOW_MACHINE", device)
            .env("HOME", self.work.mkdir(&format!("{device}/home")))
            .env("XDG_STATE_HOME", self.work.at(&format!("{device}/state")))
            .env("GIT_CONFIG_GLOBAL", self.work.at("gitconfig"))
            .env_remove("AMX_ID")
            .current_dir(self.work.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn go(&self, device: &str, args: &[&str]) -> Output {
        self.command(device, args).output().unwrap()
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", self.work.at("gitconfig"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// The claims origin holds, by branch name.
    fn claims(&self) -> Vec<String> {
        let refs = self.git(
            &self.work.at("origin.git"),
            &[
                "for-each-ref",
                "--format=%(refname:short)",
                "refs/heads/claim",
            ],
        );
        refs.lines().map(str::to_string).collect()
    }

    /// The agents amx was asked to start on a device.
    fn started(&self, device: &str) -> Vec<String> {
        let log = format!("{device}/amx.log");
        if !self.work.has(&log) {
            return Vec::new();
        }
        self.work
            .read(&log)
            .lines()
            .filter_map(|line| line.strip_prefix("new --name "))
            .filter_map(|rest| rest.split_whitespace().next())
            .map(str::to_string)
            .collect()
    }
}

fn said(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn complained(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

#[test]
fn a_second_device_takes_the_ready_milestone_of_another_group() {
    let w = World::new("par-pick", ROADMAP);

    let first = w.go("nuc", &[]);
    assert_eq!(first.status.code(), Some(0), "{}", complained(&first));
    assert_eq!(said(&first), "gamma-m55-b\n");

    let second = w.go("mini", &[]);
    assert_eq!(second.status.code(), Some(0), "{}", complained(&second));
    assert_eq!(said(&second), "gamma-m56-a\n");

    assert_eq!(w.claims(), ["claim/gamma-m55-b", "claim/gamma-m56-a"]);
    assert_eq!(w.started("nuc"), ["gamma-m55-b"]);
    assert_eq!(w.started("mini"), ["gamma-m56-a"]);
}

#[test]
fn the_pick_prefers_a_group_nobody_works_in_over_roadmap_order() {
    let w = World::new(
        "par-group",
        "- [x] m1-a One\n- [ ] m1-b Two\n- [ ] m1-c Three\n- [ ] m2-a Four\n- [ ] m1-d Five\n",
    );
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m1-b\n");
    assert_eq!(said(&w.go("mini", &[])), "gamma-m2-a\n");
    // Each ready one's group is taken now, so roadmap order decides.
    assert_eq!(said(&w.go("mini", &[])), "gamma-m1-c\n");
}

#[test]
fn two_goes_at_the_same_moment_start_two_milestones() {
    for round in 0..5 {
        let w = World::new(&format!("par-race{round}"), ROADMAP);
        let runs: Vec<Child> = ["nuc", "mini"]
            .map(|device| w.command(device, &[]).spawn().unwrap())
            .into_iter()
            .collect();
        let mut names: Vec<String> = runs
            .into_iter()
            .map(|run| {
                let out = run.wait_with_output().unwrap();
                assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
                said(&out)
            })
            .collect();
        names.sort();
        assert_eq!(names, ["gamma-m55-b\n", "gamma-m56-a\n"]);
        assert_eq!(w.claims(), ["claim/gamma-m55-b", "claim/gamma-m56-a"]);
    }
}

#[test]
fn with_nothing_ready_it_names_what_each_one_waits_on() {
    let w = World::new(
        "par-none",
        "- [x] m55-a One\n- [ ] m55-b Two  [after: m55-a]\n- [ ] m55-c Three  [after: m55-b]\n",
    );
    assert_eq!(w.go("nuc", &[]).status.code(), Some(0));

    let out = w.go("mini", &[]);

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(said(&out), "nothing ready: m55-c waits on m55-b\n");
    assert!(w.started("mini").is_empty());
}

#[test]
fn an_origin_that_cannot_be_reached_starts_nothing() {
    let w = World::new("par-offline", ROADMAP);
    std::fs::rename(w.work.at("origin.git"), w.work.at("gone.git")).unwrap();

    let out = w.go("nuc", &[]);

    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(complained(&out).contains("origin"), "{}", complained(&out));
    assert!(w.started("nuc").is_empty());
}

#[test]
fn a_named_milestone_that_runs_or_waits_is_refused_by_name() {
    let w = World::new("par-named", ROADMAP);
    assert_eq!(w.go("nuc", &[]).status.code(), Some(0));

    let claimed = w.go("mini", &["--milestone", "m55-b"]);
    assert_eq!(claimed.status.code(), Some(2));
    let why = complained(&claimed);
    assert!(why.contains("gamma-m55-b on nuc"), "{why}");

    let waits = w.go("mini", &["--milestone", "m55-c"]);
    assert_eq!(waits.status.code(), Some(2));
    let why = complained(&waits);
    assert!(why.contains("m55-c waits on m55-b"), "{why}");
    assert!(w.started("mini").is_empty());
}

#[test]
fn a_dry_run_claims_nothing() {
    let w = World::new("par-dry", ROADMAP);

    let out = w.go("nuc", &["--dry-run"]);

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(said(&out).contains("--name gamma-m55-b "), "{}", said(&out));
    assert!(w.claims().is_empty());
    assert!(w.started("nuc").is_empty());
}

#[test]
fn an_agent_amx_would_not_start_leaves_no_claim() {
    let w = World::new("par-fails", ROADMAP);
    w.work.put("nuc/new-fails", "amx: no tmux server\n");

    let out = w.go("nuc", &[]);

    assert_eq!(out.status.code(), Some(1));
    assert!(complained(&out).contains("no tmux server"));
    assert!(w.claims().is_empty(), "{:?}", w.claims());
}

#[test]
fn the_session_and_the_runner_name_the_milestone() {
    let w = World::new("par-record", ROADMAP);

    assert_eq!(w.go("nuc", &[]).status.code(), Some(0));

    let new = w.work.read("nuc/amx.log");
    assert!(
        new.contains(r#"{"env":{"MEM_MILESTONE":"m55-b","MEM_PROJECT":"gamma"}}"#),
        "{new}"
    );
    let calls = w.work.read("nuc/mem.log");
    assert!(
        calls.contains("project set runner nuc gamma-m55-b --milestone m55-b --project gamma"),
        "{calls}"
    );
}

#[test]
fn a_paused_or_unapproved_parallel_project_starts_nothing() {
    let w = World::new("par-paused", ROADMAP);
    let projects = w.work.read("nuc/projects.json");
    w.work.put(
        "nuc/projects.json",
        &projects.replace(
            r#""parallel":true"#,
            r#""parallel":true,"paused":"2026-12-20T00:00:00Z by saiful""#,
        ),
    );
    let out = w.go("nuc", &[]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(said(&out), "gamma: paused\n");

    w.work
        .put("nuc/projects.json", &projects.replace("approved", "draft"));
    let out = w.go("nuc", &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(complained(&out).contains("not approved"));
    assert!(w.claims().is_empty());
}

#[test]
fn open_findings_of_the_milestone_it_builds_on_hold_it_back() {
    let w = World::new("par-findings", ROADMAP);
    w.work.put(
        "nuc/findings-m55-a.json",
        r#"{"items":[{"short_id":"ABC12345","title":"a cut word"}]}"#,
    );

    let out = w.go("nuc", &[]);

    assert_eq!(out.status.code(), Some(2));
    let why = complained(&out);
    assert!(
        why.contains("m55-a still has open findings (#ABC12345)"),
        "{why}"
    );
    assert!(w.claims().is_empty());
}
