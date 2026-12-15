//! `workflow release` through the real binary: a checks milestone pushes
//! workflow's trunk, pins it in the dotfiles and tells Saiful. Both origins
//! are bare repositories in the scratch folder, the archive the pin names is
//! a file there, and mem is a script (`$WORKFLOW_MEM`).

#[path = "../src/scratch.rs"]
mod scratch;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use scratch::Scratch;

/// The workflow pin's version before the release, and its first 7.
const OLD: &str = "0123456789abcdef0123456789abcdef01234567";
const OLD7: &str = "0123456";

/// The archive's bytes, and their sha256 as `sha256sum` prints it.
const ARCHIVE: &str = "workflow archive\n";
const ARCHIVE_SHA256: &str = "05ef5145bc2d537ead5d1a510c0dafbd68dd53f726a9c2bc189417e6957cb40c";

/// The versions.toml the dotfiles start with: the workflow pin between two
/// others, whose own version and sha256 lines must not move.
fn versions(archives: &Path, version: &str, sha256: &str) -> String {
    format!(
        r#"# Every pinned tool.

[[pin]]
name = "before"
version = "1.2.3"
repo = "someone/before"
url = "https://example.com/before/{{version}}.tar.gz"
sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"

[[pin]]
name = "workflow"
version = "{version}"
repo = "saifulapm/workflow"
track = "commit"
install = "~/.local/bin/workflow, built with cargo"
runs = "workflow --version"
url = "file://{archives}/{{version}}.tar.gz"
sha256 = "{sha256}" # the archive's

[[pin]]
name = "after"
version = "9.9.9"
sha256 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
"#,
        archives = archives.display()
    )
}

const OLD_SHA256: &str = "1111111111111111111111111111111111111111111111111111111111111111";

/// workflow's origin, whose main holds `start`, and its clone on main two
/// commits ahead: a non-checks milestone's, then the checks milestone's.
/// The dotfiles' origin and its clone, holding versions.toml. The archive of
/// the clone's HEAD is in `archives`.
struct World {
    work: Scratch,
}

impl World {
    fn new(tag: &str) -> World {
        let work = Scratch::new(tag);
        work.put(
            "gitconfig",
            "[user]\n\tname = t\n\temail = t@t\n[init]\n\tdefaultBranch = main\n",
        );
        let w = World { work };
        for (bare, seed, file) in [
            ("origin.git", "seed", "start.txt"),
            ("dots.git", "dotfiles", "other.txt"),
        ] {
            let bare = w.work.at(bare);
            let seed_dir = w.work.at(seed);
            w.git(
                w.work.path(),
                &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
            );
            w.git(
                w.work.path(),
                &[
                    "clone",
                    "-q",
                    bare.to_str().unwrap(),
                    seed_dir.to_str().unwrap(),
                ],
            );
            w.work.put(&format!("{seed}/{file}"), "one\n");
            if seed == "dotfiles" {
                let toml = versions(&w.work.at("archives"), OLD, OLD_SHA256);
                w.work.put("dotfiles/versions.toml", &toml);
            }
            w.git(&seed_dir, &["add", "."]);
            w.git(&seed_dir, &["commit", "-q", "-m", "start"]);
            w.git(&seed_dir, &["push", "-q", "origin", "HEAD:main"]);
        }
        let clone = w.clone_dir();
        let origin = w.work.at("origin.git");
        w.git(
            w.work.path(),
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                clone.to_str().unwrap(),
            ],
        );
        w.commit("rules.txt", "Build the rules");
        w.commit("checks.txt", "Build the checks");
        w.work
            .put(&format!("archives/{}.tar.gz", w.head()), ARCHIVE);
        w.work.put("log.json", r#"{"items":[]}"#);
        w.work.script(
            "mem",
            r#"
dir=$(dirname "$0")
case "$1" in
log) cat "$dir/log.json" ;;
plan) [ -f "$dir/plan-$2.md" ] || exit 1; cat "$dir/plan-$2.md" ;;
tell) echo "$2 $3" >>"$dir/tells"; printf '%s' "$4" >"$dir/tell.txt" ;;
esac
"#,
        );
        w
    }

    fn clone_dir(&self) -> PathBuf {
        self.work.at("wf")
    }

    fn dotfiles(&self) -> PathBuf {
        self.work.at("dotfiles")
    }

    fn commit(&self, file: &str, message: &str) {
        self.work
            .put(&format!("wf/{file}"), &format!("{message}\n"));
        self.git(&self.clone_dir(), &["add", "."]);
        self.git(&self.clone_dir(), &["commit", "-q", "-m", message]);
    }

    fn head(&self) -> String {
        self.git(&self.clone_dir(), &["rev-parse", "HEAD"])
    }

    fn head7(&self) -> String {
        self.head()[..7].to_string()
    }

    /// The fixture's own git, with no global hooks or config.
    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .env("GIT_CONFIG_GLOBAL", self.work.at("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn origin_main(&self) -> String {
        self.git(&self.work.at("origin.git"), &["rev-parse", "main"])
    }

    fn dots_origin_main(&self) -> String {
        self.git(&self.work.at("dots.git"), &["rev-parse", "main"])
    }

    fn dots_head(&self) -> String {
        self.git(&self.dotfiles(), &["rev-parse", "HEAD"])
    }

    fn versions_toml(&self) -> String {
        self.work.read("dotfiles/versions.toml")
    }

    /// `text` in workflow's log, newest first, as mem lists it.
    fn log(&self, text: &str) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        self.log_at(now, text);
    }

    /// `text` in workflow's log, its id made at `ms`.
    fn log_at(&self, ms: u64, text: &str) {
        let log: serde_json::Value = serde_json::from_str(&self.work.read("log.json")).unwrap();
        let mut items = log["items"].as_array().unwrap().clone();
        let id = ulid(ms, items.len() as u64);
        items.insert(
            0,
            serde_json::json!({"id": id, "kind": "log", "project": "workflow", "title": text}),
        );
        self.work.put(
            "log.json",
            &serde_json::json!({ "items": items }).to_string(),
        );
    }

    /// The checks milestone walked at HEAD.
    fn walk(&self) {
        self.log(&format!("walked c1-gates at {}", self.head7()));
    }

    /// A plan for c1-gates with two Checks.
    fn plan(&self) {
        self.work.put(
            "plan-c1-gates.md",
            "# plan: c1-gates\n\nGoal: gates.\n\n## Behaviours\n\n### 1. Subject length\nAcceptance:\n- [ ] x\n\n### 2. One full suite a machine\nAcceptance:\n- [ ] y\n",
        );
    }

    fn tells(&self) -> usize {
        if self.work.has("tells") {
            self.work.read("tells").lines().count()
        } else {
            0
        }
    }

    fn release(&self, slug: &str, dry_run: bool) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_workflow"));
        cmd.args(["release", "--milestone", slug]);
        if dry_run {
            cmd.arg("--dry-run");
        }
        cmd.env("WORKFLOW_MEM", self.work.at("mem"))
            .env("HOME", self.work.at("home"))
            .env("WORKFLOW_DOTFILES", self.dotfiles())
            .env("GIT_CONFIG_GLOBAL", self.work.at("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(self.clone_dir())
            .output()
            .unwrap()
    }
}

/// A ULID of `ms`, its last sixteen characters `n`.
fn ulid(ms: u64, n: u64) -> String {
    const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let digit =
        |v: u64, i: u32| CROCKFORD[(v.checked_shr(5 * i).unwrap_or(0) & 31) as usize] as char;
    (0..10)
        .rev()
        .map(|i| digit(ms, i))
        .chain((0..16).rev().map(|i| digit(n, i)))
        .collect()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

fn last_line(out: &Output) -> String {
    stdout(out).lines().last().unwrap_or("").to_string()
}

/// A refusal: exit 2, its line last, neither origin moved, versions.toml
/// as it was and no tell.
#[track_caller]
fn refused(w: &World, out: &Output, line: &str) {
    assert_eq!(out.status.code(), Some(2), "{}{}", stdout(out), stderr(out));
    assert_eq!(last_line(out), line);
    assert_eq!(
        w.git(&w.work.at("origin.git"), &["log", "--format=%s", "main"]),
        "start",
        "nothing was pushed"
    );
    assert_eq!(
        w.versions_toml(),
        versions(&w.work.at("archives"), OLD, OLD_SHA256)
    );
    assert_eq!(
        w.git(&w.work.at("dots.git"), &["log", "--format=%s", "main"]),
        "start"
    );
    assert_eq!(w.tells(), 0);
}

#[test]
fn a_milestone_that_is_not_a_checks_milestone_is_refused() {
    let w = World::new("release-not-checks");
    w.log(&format!("walked k2-rules at {}", w.head7()));
    let out = w.release("k2-rules", false);
    refused(
        &w,
        &out,
        "release: refused: k2-rules is not a checks milestone",
    );
}

#[test]
fn a_milestone_with_no_walk_line_at_head_is_refused() {
    let w = World::new("release-no-walk");
    let before = w.git(&w.clone_dir(), &["rev-parse", "--short=7", "HEAD~1"]);
    w.log(&format!("walked c1-gates at {before}"));
    let out = w.release("c1-gates", false);
    refused(&w, &out, "release: refused: no walk line for c1-gates");
}

#[test]
fn a_walked_milestone_that_still_asks_on_the_trunk_is_refused() {
    let w = World::new("release-unpushed");
    let rules = w.git(&w.clone_dir(), &["rev-parse", "--short=7", "HEAD~1"]);
    w.log(&format!("walked k2-rules at {rules}"));
    w.walk();
    let out = w.release("c1-gates", false);
    refused(
        &w,
        &out,
        "release: refused: k2-rules is on the trunk and not pushed",
    );
}

#[test]
fn a_walk_line_naming_a_ref_is_no_walk() {
    for (n, at) in ["HEAD", "main", "HEAD~0", "refs/heads/main", "4hex"]
        .into_iter()
        .enumerate()
    {
        let w = World::new(&format!("release-forged-{n}"));
        let at = if at == "4hex" {
            w.head()[..4].to_string()
        } else {
            at.to_string()
        };
        w.log(&format!("walked c1-gates at {at}"));
        let out = w.release("c1-gates", true);
        refused(&w, &out, "release: refused: no walk line for c1-gates");
    }
}

#[test]
fn a_walk_line_with_a_colon_after_its_sha_is_a_walk() {
    let w = World::new("release-walk-colon");
    w.log(&format!(
        "walked c1-gates at {}: walked on the scratch hub",
        w.head7()
    ));
    let out = w.release("c1-gates", true);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
}

#[test]
fn a_walk_that_still_asks_with_a_colon_after_its_sha_is_refused() {
    let w = World::new("release-unpushed-colon");
    let rules = w.git(&w.clone_dir(), &["rev-parse", "--short=7", "HEAD~1"]);
    w.log(&format!("walked k2-rules at {rules}: CLI run"));
    w.walk();
    let out = w.release("c1-gates", true);
    refused(
        &w,
        &out,
        "release: refused: k2-rules is on the trunk and not pushed",
    );
}

#[test]
fn a_no_walk_line_since_origins_tip_is_refused() {
    let w = World::new("release-no-walk-line");
    w.log("no walk: skills only");
    w.walk();
    let out = w.release("c1-gates", true);
    refused(
        &w,
        &out,
        "release: refused: a milestone logged no walk since origin's main and is not pushed",
    );
}

/// A milestone that logged no walk and was then pushed with Saiful's yes
/// leaves origin's tip older than its line; the checks milestone built
/// after it releases.
#[test]
fn a_no_walk_milestone_already_pushed_does_not_hold_back_the_release() {
    let w = World::new("release-no-walk-pushed");
    w.log("no walk: skills only");
    w.git(&w.clone_dir(), &["push", "-q", "origin", "HEAD:main"]);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    w.commit("later.txt", "Build a later check");
    w.walk();
    let out = w.release("c1-gates", true);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_no_walk_line_before_origins_tip_does_not_refuse() {
    let w = World::new("release-old-no-walk");
    let tip: u64 = w
        .git(
            &w.work.at("origin.git"),
            &["log", "-1", "--format=%ct", "main"],
        )
        .parse()
        .unwrap();
    w.log_at((tip - 60) * 1000, "no walk: skills only");
    w.walk();
    let out = w.release("c1-gates", true);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
}

#[test]
fn an_origin_that_moved_past_the_trunk_is_refused() {
    let w = World::new("release-origin-moved");
    w.walk();
    let seed = w.work.at("seed");
    w.work.put("seed/moved.txt", "moved\n");
    w.git(&seed, &["add", "."]);
    w.git(&seed, &["commit", "-q", "-m", "Move origin"]);
    w.git(&seed, &["push", "-q", "origin", "HEAD:main"]);
    let moved = w.origin_main();
    let out = w.release("c1-gates", false);
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
    assert_eq!(
        last_line(&out),
        "release: refused: origin/main has commits main lacks"
    );
    assert_eq!(w.origin_main(), moved, "nothing was pushed");
    assert_eq!(
        w.versions_toml(),
        versions(&w.work.at("archives"), OLD, OLD_SHA256)
    );
    assert_eq!(w.tells(), 0);
}

#[test]
fn dotfiles_commits_origin_lacks_are_refused() {
    let w = World::new("release-dots-ahead");
    w.walk();
    let dotfiles = w.dotfiles();
    w.work.put("dotfiles/other.txt", "unpushed\n");
    w.git(&dotfiles, &["commit", "-q", "-am", "Change other.txt"]);
    let out = w.release("c1-gates", false);
    refused(
        &w,
        &out,
        "release: refused: the dotfiles' main holds commits origin lacks; push them with a yes first",
    );
}

#[test]
fn a_dry_run_prints_the_three_steps_and_changes_neither_repo() {
    let w = World::new("release-dry-run");
    w.walk();
    w.plan();
    let (origin, dots_origin, dots_head) = (w.origin_main(), w.dots_origin_main(), w.dots_head());
    let out = w.release("c1-gates", true);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
    let new7 = w.head7();
    let old_trunk7 = &origin[..7];
    assert_eq!(
        stdout(&out),
        format!(
            "push: main {old_trunk7}..{new7} to origin\n\
             pin: versions.toml workflow {OLD7} -> {new7}, commit \"Pin workflow at c1-gates\", push\n\
             tell: workflow {new7} pinned, was {OLD7}; Subject length; One full suite a machine; apply: dots update\n"
        )
    );
    assert_eq!(w.origin_main(), origin);
    assert_eq!(w.dots_origin_main(), dots_origin);
    assert_eq!(w.dots_head(), dots_head);
    assert_eq!(
        w.versions_toml(),
        versions(&w.work.at("archives"), OLD, OLD_SHA256)
    );
    assert_eq!(w.tells(), 0);
}

#[test]
fn a_release_pushes_the_trunk_and_pins_it_in_the_dotfiles() {
    let w = World::new("release");
    w.walk();
    let out = w.release("c1-gates", false);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
    let head = w.head();
    assert_eq!(
        last_line(&out),
        format!(
            "released c1-gates: workflow {} pinned, was {OLD7}",
            w.head7()
        )
    );
    assert_eq!(w.origin_main(), head);
    assert_eq!(
        w.versions_toml(),
        versions(&w.work.at("archives"), &head, ARCHIVE_SHA256)
    );
    let dots = w.work.at("dots.git");
    assert_eq!(
        w.git(&dots, &["log", "-1", "--format=%s", "main"]),
        "Pin workflow at c1-gates"
    );
    assert_eq!(
        w.git(&dots, &["show", "--name-only", "--format=", "main"]),
        "versions.toml"
    );
    assert_eq!(w.dots_head(), w.dots_origin_main());
}

#[test]
fn the_pin_commit_leaves_other_changes_in_the_dotfiles_as_they_were() {
    let w = World::new("release-dirty-dotfiles");
    w.walk();
    let dotfiles = w.dotfiles();
    w.work.put("dotfiles/other.txt", "another session's\n");
    w.work
        .put("dotfiles/staged.txt", "staged by another session\n");
    w.git(&dotfiles, &["add", "staged.txt"]);
    let out = w.release("c1-gates", false);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
    let dots = w.work.at("dots.git");
    assert_eq!(
        w.git(&dots, &["show", "--name-only", "--format=", "main"]),
        "versions.toml"
    );
    assert_eq!(
        w.git(&dotfiles, &["status", "--porcelain"]),
        "M other.txt\nA  staged.txt"
    );
    assert_eq!(w.work.read("dotfiles/other.txt"), "another session's\n");
}

#[test]
fn the_tell_names_the_pin_each_check_and_how_to_apply_it() {
    let w = World::new("release-tell");
    w.walk();
    w.plan();
    let out = w.release("c1-gates", false);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
    assert_eq!(w.work.read("tells"), "--project workflow\n");
    assert_eq!(
        w.work.read("tell.txt"),
        format!(
            "workflow {} pinned, was {OLD7}\nSubject length\nOne full suite a machine\napply: dots update",
            w.head7()
        )
    );
}

#[test]
fn a_refused_dotfiles_push_puts_the_pin_back_and_tells_nobody() {
    let w = World::new("release-dots-refused");
    w.walk();
    let dotfiles = w.dotfiles();
    w.work
        .put("dotfiles/staged.txt", "staged by another session\n");
    w.git(&dotfiles, &["add", "staged.txt"]);
    w.work.script(
        "dots.git/hooks/pre-receive",
        "echo 'main is protected' >&2\nexit 1\n",
    );
    let (dots_head, dots_origin) = (w.dots_head(), w.dots_origin_main());
    let out = w.release("c1-gates", false);
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}{}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        last_line(&out).starts_with("release: refused: the dotfiles' origin refused main"),
        "{}",
        stdout(&out)
    );
    assert_eq!(w.dots_head(), dots_head);
    assert_eq!(w.dots_origin_main(), dots_origin);
    assert_eq!(
        w.versions_toml(),
        versions(&w.work.at("archives"), OLD, OLD_SHA256)
    );
    assert_eq!(
        w.git(&dotfiles, &["status", "--porcelain"]),
        "A  staged.txt"
    );
    assert_eq!(w.tells(), 0);
}
