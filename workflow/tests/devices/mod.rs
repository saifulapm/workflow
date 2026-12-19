//! Two clones of one bare origin that stand for two devices, each with a mem
//! and an amx of its own: scripts that record their calls. The tests of a
//! project set parallel share it, so each helper is used by some and not all.
#![allow(dead_code)]

#[path = "../../src/scratch.rs"]
mod scratch;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use scratch::Scratch;

pub const ROADMAP: &str = "\
# roadmap: gamma

- [x] m55-a One
- [ ] m55-b Two  [after: m55-a]
- [ ] m55-c Three  [after: m55-b]
- [ ] m56-a Four  [after: m55-a]
";

/// An origin whose main holds one commit, and the clones `nuc` and `mini`.
pub struct World {
    pub work: Scratch,
}

impl World {
    pub fn new(tag: &str, roadmap: &str) -> World {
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
            // As `df -Pk <path>` prints it, from the room a test gives.
            w.work.script(
                &format!("{device}/df"),
                r#"
echo 'Filesystem 1024-blocks Used Available Capacity Mounted on'
echo "/dev/nvme0n1p3 485673984 337363468 $(cat "$(dirname "$0")/free-kb") 71% /home"
"#,
            );
            w.room(device, 100.0, 32.0);
        }
        w
    }

    /// The free disk and the available memory of a device, in GB.
    pub fn room(&self, device: &str, disk: f64, memory: f64) {
        let kb = |gb: f64| (gb * 1024.0 * 1024.0) as u64;
        self.work
            .put(&format!("{device}/free-kb"), &kb(disk).to_string());
        self.work.put(
            &format!("{device}/proc/meminfo"),
            &format!("MemTotal: 65370288 kB\nMemAvailable: {} kB\n", kb(memory)),
        );
    }

    pub fn checkout(&self, device: &str) -> PathBuf {
        self.work.at(&format!("{device}/gamma"))
    }

    pub fn command(&self, device: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_workflow"));
        command
            .args(["go", "gamma"])
            .args(args)
            .env("WORKFLOW_MEM", self.work.at(&format!("{device}/mem")))
            .env("WORKFLOW_AMX", self.work.at(&format!("{device}/amx")))
            .env("WORKFLOW_MACHINE", device)
            .env("WORKFLOW_DF", self.work.at(&format!("{device}/df")))
            .env("WORKFLOW_PROC", self.work.at(&format!("{device}/proc")))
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

    pub fn go(&self, device: &str, args: &[&str]) -> Output {
        self.command(device, args).output().unwrap()
    }

    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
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
    pub fn claims(&self) -> Vec<String> {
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
    pub fn started(&self, device: &str) -> Vec<String> {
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

pub fn said(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

pub fn complained(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

/// A milestone's worktree on a device.
pub fn tree(w: &World, device: &str, slug: &str) -> PathBuf {
    w.work
        .at(&format!("{device}/home/.cache/gamma-{slug}/tree"))
}

impl World {
    /// The milestone's work, committed in its worktree and walked.
    pub fn build(&self, device: &str, slug: &str) -> PathBuf {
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

    /// `workflow <args>` as the milestone's orchestrator runs it, standing in
    /// its worktree.
    pub fn in_run(&self, device: &str, slug: &str, args: &[&str]) -> Command {
        let command = self.command(device, &[]);
        let mut run = Command::new(command.get_program());
        for (key, value) in command.get_envs() {
            match value {
                Some(value) => run.env(key, value),
                None => run.env_remove(key),
            };
        }
        run.args(args)
            .env_remove("WORKFLOW_ALLOW_PUSH")
            .env_remove("CLAUDE_CODE_REMOTE_SESSION_ID")
            .current_dir(tree(self, device, slug))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        run
    }

    pub fn land(&self, device: &str, slug: &str) -> Output {
        self.in_run(device, slug, &["land"]).output().unwrap()
    }

    pub fn on_main(&self) -> Vec<String> {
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
