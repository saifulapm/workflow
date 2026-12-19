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
            "[user]\n\tname = t\n\temail = t@t\n[init]\n\tdefaultBranch = main\n\
[protocol \"file\"]\n\tallow = always\n",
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
            w.work.script(
                &format!("{device}/mem"),
                r#"
dir=$(dirname "$0")
echo "$*" >>"$dir/mem.log"
case "$1" in
projects) cat "$dir/projects.json" ;;
roadmap)
	[ "$2" = --tick ] && { sed -i "s/^- \[ \] $3 /- [x] $3 /" "$dir/../roadmap.md"; exit; }
	cat "$dir/../roadmap.md" ;;
finding) [ -f "$dir/findings-$5.json" ] && cat "$dir/findings-$5.json" || echo '{"items":[]}' ;;
project)
	[ "$2" = current ] || exit 0
	printf '{"id":"01G","name":"gamma","root":"%s","verify":"%s"}' \
		"$(git rev-parse --show-toplevel)" "$(cat "$dir/verify" 2>/dev/null || echo true)" ;;
log) cat "$dir/log.json" ;;
sync)
	# What another machine wrote arrives with a sync, unless it is stuck.
	if [ -f "$dir/stuck" ]; then
		echo '{"sync":"not performed","outbox":2,"detail":"outbox 2, which the hub has not taken yet"}'
	else
		[ -f "$dir/arrives.md" ] && mv "$dir/arrives.md" "$dir/../roadmap.md"
		echo '{"sync":"performed","outbox":0}'
	fi ;;
handoff) cat "$dir/handoff-$MEM_MILESTONE.md" 2>/dev/null ;;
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
ls) printf '['; paste -sd, "$dir/agents" 2>/dev/null; printf ']' ;;
new)
	[ -f "$dir/new-fails" ] && { cat "$dir/new-fails" >&2; exit 1; }
	[ -f "$dir/new-kills" ] && kill -9 "$PPID" && exit 1
	printf '{"id":"%s","state":"working","task":"/goal Milestone %s of gamma is landed."}\n' \
		"$3" "${3#gamma-}" >>"$dir/agents"
	echo "started $3"
	;;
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
            .env_remove("MEM_MILESTONE")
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
    assert_eq!(said(&w.go("mini", &["--beside"])), "gamma-m1-c\n");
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

/// A milestone's worktree on a device.
fn tree(w: &World, device: &str, slug: &str) -> PathBuf {
    w.work
        .at(&format!("{device}/home/.cache/gamma-{slug}/tree"))
}

#[test]
fn a_milestone_builds_in_a_worktree_at_origins_main() {
    let w = World::new("par-tree", ROADMAP);
    // mini has not fetched what nuc pushed since: origin's main is the base.
    w.work.put("nuc/gamma/shared.txt", "two\n");
    w.git(&w.checkout("nuc"), &["commit", "-qam", "more"]);
    w.git(&w.checkout("nuc"), &["push", "-q", "origin", "HEAD:main"]);
    let origin = w.git(&w.work.at("origin.git"), &["rev-parse", "main"]);
    let main = w.checkout("mini");
    let before = w.git(&main, &["rev-parse", "HEAD"]);
    assert_ne!(before, origin);

    let out = w.go("mini", &[]);

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    let tree = tree(&w, "mini", "m55-b");
    assert_eq!(
        w.git(&tree, &["branch", "--show-current"]),
        "cloud/gamma-m55-b"
    );
    assert_eq!(w.git(&tree, &["rev-parse", "HEAD"]), origin);
    assert_eq!(w.git(&main, &["branch", "--show-current"]), "main");
    assert_eq!(w.git(&main, &["rev-parse", "HEAD"]), before);
    let new = w.work.read("mini/amx.log");
    assert!(new.contains(&format!("--dir {} ", tree.display())), "{new}");
}

#[test]
fn the_worktree_has_the_ignored_build_files_and_the_submodules() {
    let w = World::new("par-fill", ROADMAP);
    let main = w.checkout("nuc");
    let engine = w.work.mkdir("engine");
    w.git(&engine, &["init", "-q"]);
    w.work.put("engine/engine.txt", "engine\n");
    w.git(&engine, &["add", "."]);
    w.git(&engine, &["commit", "-q", "-m", "engine"]);
    w.git(
        &main,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            engine.to_str().unwrap(),
            "vendor-engine",
        ],
    );
    w.work.put("nuc/gamma/.gitignore", "*.wasm\n");
    w.work.put("nuc/gamma/src/media/index.ts", "export {}\n");
    w.git(&main, &["add", "."]);
    w.git(&main, &["commit", "-q", "-m", "media"]);
    w.git(&main, &["push", "-q", "origin", "HEAD:main"]);
    w.work.put("nuc/gamma/src/media/codec.wasm", "wasm\n");

    let out = w.go("nuc", &[]);

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    let at = "nuc/home/.cache/gamma-m55-b/tree";
    assert_eq!(w.work.read(&format!("{at}/src/media/codec.wasm")), "wasm\n");
    assert_eq!(
        w.work.read(&format!("{at}/vendor-engine/engine.txt")),
        "engine\n"
    );
}

#[test]
fn a_second_milestone_on_one_device_needs_beside() {
    let w = World::new("par-beside", ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");

    let alone = w.go("nuc", &[]);
    assert_eq!(alone.status.code(), Some(2));
    let why = complained(&alone);
    assert!(why.contains("m55-b"), "{why}");
    assert!(why.contains("--beside"), "{why}");
    assert_eq!(w.claims(), ["claim/gamma-m55-b"]);

    let beside = w.go("nuc", &["--beside"]);
    assert_eq!(beside.status.code(), Some(0), "{}", complained(&beside));
    assert_eq!(said(&beside), "gamma-m56-a\n");
    assert!(tree(&w, "nuc", "m55-b").is_dir());
    assert!(tree(&w, "nuc", "m56-a").is_dir());
}

#[test]
fn an_orchestrator_whose_milestone_is_ticked_is_not_in_the_way() {
    let w = World::new("par-idle", ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    w.work
        .put("roadmap.md", &ROADMAP.replace("- [ ] m55-b", "- [x] m55-b"));

    let next = w.go("nuc", &[]);

    assert_eq!(next.status.code(), Some(0), "{}", complained(&next));
    assert_eq!(said(&next), "gamma-m55-c\n");
}

#[test]
fn a_milestone_another_device_pushed_work_on_carries_on_from_it() {
    let w = World::new("par-carry", ROADMAP);
    let nuc = w.checkout("nuc");
    w.git(&nuc, &["checkout", "-q", "-b", "cloud/gamma-m55-b"]);
    w.git(&nuc, &["commit", "-q", "--allow-empty", "-m", "Land t1"]);
    w.git(&nuc, &["push", "-q", "origin", "cloud/gamma-m55-b"]);
    let tip = w.git(&nuc, &["rev-parse", "HEAD"]);

    let out = w.go("mini", &[]);

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(
        w.git(&tree(&w, "mini", "m55-b"), &["rev-parse", "HEAD"]),
        tip
    );
}

#[test]
fn a_start_that_fails_leaves_no_worktree_or_branch() {
    let w = World::new("par-fail-tree", ROADMAP);
    w.work.put("nuc/new-fails", "amx: no tmux server\n");

    assert_eq!(w.go("nuc", &[]).status.code(), Some(1));

    assert!(!tree(&w, "nuc", "m55-b").exists());
    let branches = w.git(&w.checkout("nuc"), &["branch", "--list", "cloud/*"]);
    assert_eq!(branches, "");
}

/// Start nuc's m55-b, then lose its agent without a word.
fn dead_run(tag: &str) -> World {
    let w = World::new(tag, ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    std::fs::remove_file(w.work.at("nuc/agents")).unwrap();
    w
}

fn claim_sha(w: &World, slug: &str) -> String {
    let name = format!("claim/gamma-{slug}");
    w.git(&w.work.at("origin.git"), &["rev-parse", &name])
}

#[test]
fn a_go_killed_before_its_agent_started_is_taken_over_by_the_next() {
    let w = World::new("par-killed", ROADMAP);
    w.work.put("nuc/new-kills", "");
    let killed = w.go("nuc", &[]);
    assert_eq!(killed.status.code(), None, "{}", complained(&killed));
    assert_eq!(w.claims(), ["claim/gamma-m55-b"]);
    let before = claim_sha(&w, "m55-b");
    std::fs::remove_file(w.work.at("nuc/new-kills")).unwrap();

    let next = w.go("nuc", &[]);

    assert_eq!(next.status.code(), Some(0), "{}", complained(&next));
    assert_eq!(said(&next), "gamma-m55-b\n");
    assert_eq!(w.claims(), ["claim/gamma-m55-b"]);
    assert_ne!(claim_sha(&w, "m55-b"), before);
}

#[test]
fn another_devices_claim_is_never_called_dead() {
    let w = dead_run("par-other");

    let named = w.go("mini", &["--milestone", "m55-b"]);
    assert_eq!(named.status.code(), Some(2));
    assert!(complained(&named).contains("gamma-m55-b on nuc"));

    assert_eq!(said(&w.go("mini", &[])), "gamma-m56-a\n");
}

#[test]
fn a_run_parked_on_a_question_is_left_unless_it_is_named() {
    let w = dead_run("par-parked");
    w.work
        .put("nuc/handoff-m55-b.md", "parked: t2 waits on a question\n");

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m56-a\n");
    let named = w.go("nuc", &["--beside", "--milestone", "m55-b"]);
    assert_eq!(said(&named), "gamma-m55-b\n", "{}", complained(&named));
}

#[test]
fn a_run_stopped_at_its_six_hours_is_carried_on() {
    let w = dead_run("par-six");
    w.work
        .put("nuc/handoff-m55-b.md", "parked: 6-hour stop, at t4\n");

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
}

impl World {
    /// The milestone's work, committed in its worktree and walked.
    fn build(&self, device: &str, slug: &str) -> PathBuf {
        let tree = tree(self, device, slug);
        std::fs::write(tree.join(format!("{slug}.txt")), "built\n").unwrap();
        self.git(&tree, &["add", "."]);
        self.git(&tree, &["commit", "-q", "-m", &format!("Build {slug}")]);
        let sha = self.git(&tree, &["rev-parse", "HEAD"]);
        self.work.put(
            &format!("{device}/log.json"),
            &format!(
                r#"{{"items":[{{"id":"01KXXXXXXXXXXXXXXXXXXXXXXX","project":"gamma","title":"walked {slug} at {sha}"}}]}}"#
            ),
        );
        tree
    }

    /// `workflow land` as the milestone's orchestrator runs it, standing in
    /// its worktree.
    fn land(&self, device: &str, slug: &str) -> Output {
        let command = self.command(device, &[]);
        let mut land = Command::new(command.get_program());
        for (key, value) in command.get_envs() {
            match value {
                Some(value) => land.env(key, value),
                None => land.env_remove(key),
            };
        }
        land.arg("land")
            .env_remove("WORKFLOW_ALLOW_PUSH")
            .env_remove("CLAUDE_CODE_REMOTE_SESSION_ID")
            .current_dir(tree(self, device, slug))
            .output()
            .unwrap()
    }

    fn on_main(&self) -> Vec<String> {
        let log = self.git(
            &self.work.at("origin.git"),
            &["log", "--format=%p|%s", "main"],
        );
        // A merge commit would show two parents before the bar.
        log.lines()
            .map(|line| {
                let (parents, subject) = line.split_once('|').unwrap();
                assert!(!parents.contains(' '), "a merge commit: {line}");
                subject.to_string()
            })
            .collect()
    }
}

#[test]
fn two_milestones_of_one_device_both_land_on_main() {
    let w = World::new("par-both", ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    assert_eq!(said(&w.go("nuc", &["--beside"])), "gamma-m56-a\n");
    w.build("nuc", "m55-b");

    // The roadmap's first open line is m55-b; m56-a lands by its branch.
    w.build("nuc", "m56-a");
    let first = w.land("nuc", "m56-a");
    assert_eq!(first.status.code(), Some(0), "{}", complained(&first));
    assert!(
        said(&first).contains("landed: m56-a of gamma"),
        "{}",
        said(&first)
    );
    assert!(said(&first).contains("nothing ready: m55-c waits on m55-b"));
    assert_eq!(w.claims(), ["claim/gamma-m55-b"]);

    let tree = tree(&w, "nuc", "m55-b");
    let sha = w.git(&tree, &["rev-parse", "HEAD"]);
    w.work.put(
        "nuc/log.json",
        &format!(
            r#"{{"items":[{{"id":"01KXXXXXXXXXXXXXXXXXXXXXXX","project":"gamma","title":"walked m55-b at {sha}"}}]}}"#
        ),
    );
    let second = w.land("nuc", "m55-b");
    assert_eq!(second.status.code(), Some(0), "{}", complained(&second));

    assert_eq!(w.on_main(), ["Build m55-b", "Build m56-a", "start"]);
    let roadmap = w.work.read("roadmap.md");
    assert!(roadmap.contains("- [x] m55-b"), "{roadmap}");
    assert!(roadmap.contains("- [x] m56-a"), "{roadmap}");
    // What waited on it starts in its place.
    assert!(said(&second).contains("gamma-m55-c\n"), "{}", said(&second));
    assert_eq!(w.claims(), ["claim/gamma-m55-c"]);
}

#[test]
fn a_landing_clears_its_worktrees_and_keeps_its_walk() {
    let w = World::new("par-clear", ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    let tree = w.build("nuc", "m55-b");
    let run = "nuc/home/.cache/gamma-m55-b";
    w.work.put(&format!("{run}/walk.log"), "step 1\n");
    w.work.put(&format!("{run}/step-1.png"), "png\n");
    let main = w.checkout("nuc");
    let walk = w.work.at(&format!("{run}/walk"));
    w.git(
        &main,
        &["worktree", "add", "-q", "--detach", walk.to_str().unwrap()],
    );

    let out = w.land("nuc", "m55-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(!tree.exists());
    assert!(!walk.exists());
    let listed = w.git(&main, &["worktree", "list"]);
    assert!(!listed.contains("gamma-m55-b"), "{listed}");
    assert_eq!(w.work.read(&format!("{run}/walk.log")), "step 1\n");
    assert_eq!(w.work.read(&format!("{run}/step-1.png")), "png\n");
    let calls = w.work.read("nuc/mem.log");
    assert!(
        calls.contains("project unset runner --milestone m55-b --project gamma"),
        "{calls}"
    );
}

#[test]
fn a_worktree_with_an_uncommitted_file_stays_and_is_named() {
    let w = World::new("par-kept", ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    let tree = w.build("nuc", "m55-b");
    // The tree is clean when land starts; its test command leaves a file.
    w.work.put("nuc/verify", "echo left >left.txt");

    let out = w.land("nuc", "m55-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(tree.join("left.txt").exists());
    let kept = format!("land: kept {}", tree.canonicalize().unwrap().display());
    assert!(said(&out).contains(&kept), "{}", said(&out));
    assert!(!w.claims().contains(&"claim/gamma-m55-b".to_string()));
}

#[test]
fn a_worktree_with_a_submodule_goes_too() {
    let w = World::new("par-submodule", ROADMAP);
    let main = w.checkout("nuc");
    let engine = w.work.mkdir("engine");
    w.git(&engine, &["init", "-q"]);
    w.git(&engine, &["commit", "-q", "--allow-empty", "-m", "engine"]);
    let engine = engine.to_str().unwrap();
    let file = "protocol.file.allow=always";
    w.git(
        &main,
        &["-c", file, "submodule", "--quiet", "add", engine, "engine"],
    );
    w.git(&main, &["commit", "-q", "-m", "Add the engine"]);
    w.git(&main, &["push", "-q", "origin", "HEAD:main"]);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    let tree = w.build("nuc", "m55-b");
    assert!(tree.join("engine/.git").exists());

    let out = w.land("nuc", "m55-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(!tree.exists(), "{}", said(&out));
}

#[test]
fn a_landing_that_died_after_its_push_is_finished_by_the_next() {
    let w = World::new("par-again", ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    let tree = w.build("nuc", "m55-b");
    w.git(&tree, &["push", "-q", "origin", "HEAD:main"]);
    w.work
        .put("roadmap.md", &ROADMAP.replace("- [ ] m55-b", "- [x] m55-b"));

    let out = w.land("nuc", "m55-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert!(!tree.exists());
    assert_eq!(w.on_main(), ["Build m55-b", "start"]);
    assert_eq!(w.claims(), ["claim/gamma-m55-c"]);
}

#[test]
fn a_start_that_fails_keeps_commits_only_this_device_has() {
    let w = World::new("par-fail-ahead", ROADMAP);
    let main = w.checkout("nuc");
    w.git(&main, &["branch", "cloud/gamma-m55-b"]);
    let work = w.work.at("nuc/elsewhere");
    let work = work.to_str().unwrap();
    w.git(&main, &["worktree", "add", "-q", work, "cloud/gamma-m55-b"]);
    let elsewhere = w.work.at("nuc/elsewhere");
    w.git(
        &elsewhere,
        &["commit", "-q", "--allow-empty", "-m", "Only here"],
    );
    let tip = w.git(&elsewhere, &["rev-parse", "HEAD"]);
    w.git(&main, &["worktree", "remove", work]);
    w.work.put("nuc/new-fails", "amx: no tmux server\n");

    assert_eq!(w.go("nuc", &[]).status.code(), Some(1));

    assert!(!tree(&w, "nuc", "m55-b").exists());
    assert_eq!(w.git(&main, &["rev-parse", "cloud/gamma-m55-b"]), tip);
}

#[test]
fn a_milestone_that_landed_elsewhere_is_not_built_again() {
    let w = World::new("par-landed", ROADMAP);
    // Another machine landed m55-b: its claim is gone, and its tick has not
    // been read here yet.
    let landed = ROADMAP.replace("- [ ] m55-b", "- [x] m55-b");
    w.work.put("nuc/arrives.md", &landed);

    let out = w.go("nuc", &[]);

    assert_eq!(said(&out), "gamma-m55-c\n", "{}", complained(&out));
}

#[test]
fn a_go_that_cannot_reach_the_store_starts_nothing() {
    let w = World::new("par-stuck", ROADMAP);
    w.work.put("nuc/stuck", "");

    let out = w.go("nuc", &[]);

    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    let why = complained(&out);
    assert!(
        why.contains("outbox 2, which the hub has not taken"),
        "{why}"
    );
    assert!(w.claims().is_empty());
    assert!(w.started("nuc").is_empty());
}

#[test]
fn a_landing_keeps_its_claim_until_the_store_has_its_tick() {
    let w = World::new("par-unsent", ROADMAP);
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    w.build("nuc", "m55-b");
    w.work.put("nuc/stuck", "");

    let out = w.land("nuc", "m55-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(w.on_main(), ["Build m55-b", "start"]);
    assert_eq!(w.claims(), ["claim/gamma-m55-b"]);
    assert!(complained(&out).contains("the claim on m55-b stays on origin"));
}

#[test]
fn a_worktree_a_killed_go_left_half_filled_is_made_again() {
    let w = World::new("par-half", ROADMAP);
    w.work.put("nuc/gamma/.gitignore", "*.wasm\n");
    let main = w.checkout("nuc");
    w.git(&main, &["add", "."]);
    w.git(&main, &["commit", "-q", "-m", "ignore"]);
    w.git(&main, &["push", "-q", "origin", "HEAD:main"]);
    w.work.put("nuc/gamma/codec.wasm", "wasm\n");
    // The first cp kills the go that runs it.
    w.work
        .script("bin/cp", "kill -9 \"$PPID\"\nsleep 1\nexit 1");
    let path = format!(
        "{}:{}",
        w.work.at("bin").display(),
        std::env::var("PATH").unwrap()
    );
    let killed = w.command("nuc", &[]).env("PATH", path).output().unwrap();
    assert_eq!(killed.status.code(), None, "{}", complained(&killed));
    let at = "nuc/home/.cache/gamma-m55-b/tree";
    assert!(w.work.has(&format!("{at}/.git")));
    assert!(!w.work.has(&format!("{at}/codec.wasm")));

    let next = w.go("nuc", &[]);

    assert_eq!(said(&next), "gamma-m55-b\n", "{}", complained(&next));
    assert_eq!(w.work.read(&format!("{at}/codec.wasm")), "wasm\n");
}

#[test]
fn a_milestone_opened_again_starts_at_origins_main() {
    let w = World::new("par-reopened", ROADMAP);
    let nuc = w.checkout("nuc");
    w.git(&nuc, &["push", "-q", "origin", "HEAD:cloud/gamma-m55-b"]);
    w.git(&nuc, &["commit", "-q", "--allow-empty", "-m", "later"]);
    w.git(&nuc, &["push", "-q", "origin", "HEAD:main"]);
    let main = w.git(&nuc, &["rev-parse", "HEAD"]);

    assert_eq!(said(&w.go("mini", &[])), "gamma-m55-b\n");

    let tree = tree(&w, "mini", "m55-b");
    assert_eq!(w.git(&tree, &["rev-parse", "HEAD"]), main);
}

#[test]
fn the_root_install_is_a_copy_in_a_milestones_worktree() {
    let w = World::new("par-install", ROADMAP);
    w.work.put("nuc/gamma/node_modules/.bin/tool", "tool\n");

    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");

    let copied = tree(&w, "nuc", "m55-b").join("node_modules");
    assert!(!copied.is_symlink());
    assert_eq!(
        std::fs::read_to_string(copied.join(".bin/tool")).unwrap(),
        "tool\n"
    );
}

/// A world whose project has the submodule `engine`, checked out on nuc, and
/// the engine's own repository.
fn with_engine(tag: &str) -> (World, PathBuf) {
    let w = World::new(tag, ROADMAP);
    let main = w.checkout("nuc");
    let engine = w.work.mkdir("engine");
    w.git(&engine, &["init", "-q"]);
    w.git(&engine, &["commit", "-q", "--allow-empty", "-m", "engine"]);
    let url = engine.to_str().unwrap();
    w.git(&main, &["submodule", "--quiet", "add", url, "engine"]);
    w.git(&main, &["commit", "-q", "-m", "Add the engine"]);
    w.git(&main, &["push", "-q", "origin", "HEAD:main"]);
    (w, engine)
}

/// mini moves the engine to a commit nuc's checkout has never seen.
fn engine_moves(w: &World, engine: &Path) {
    w.work.put("engine/new.txt", "new\n");
    w.git(engine, &["add", "."]);
    w.git(engine, &["commit", "-q", "-m", "new engine"]);
    let mini = w.checkout("mini");
    w.git(&mini, &["pull", "-q", "origin", "main"]);
    w.git(&mini, &["submodule", "--quiet", "update", "--init"]);
    w.git(&mini.join("engine"), &["pull", "-q", "origin", "main"]);
    w.git(&mini, &["commit", "-qam", "Move the engine"]);
    w.git(&mini, &["push", "-q", "origin", "HEAD:main"]);
}

#[test]
fn a_submodule_moved_on_main_is_the_one_the_landing_tests() {
    let (w, engine) = with_engine("par-engine-land");
    assert_eq!(said(&w.go("nuc", &[])), "gamma-m55-b\n");
    let tree = w.build("nuc", "m55-b");
    engine_moves(&w, &engine);
    w.work.put("nuc/verify", "test -f engine/new.txt");

    let out = w.land("nuc", "m55-b");

    assert_eq!(out.status.code(), Some(0), "{}", complained(&out));
    assert_eq!(w.on_main()[0], "Build m55-b");
    assert!(!tree.exists(), "{}", said(&out));
}

#[test]
fn a_submodule_newer_than_the_main_checkouts_copy_comes_up() {
    let (w, engine) = with_engine("par-engine-start");
    engine_moves(&w, &engine);

    let out = w.go("nuc", &[]);

    assert_eq!(said(&out), "gamma-m55-b\n", "{}", complained(&out));
    let tree = tree(&w, "nuc", "m55-b");
    assert!(tree.join("engine/new.txt").exists(), "{}", complained(&out));
}
