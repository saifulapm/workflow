//! Two clones of one bare origin that stand for two devices, each with a mem
//! and an amx of its own: scripts that record their calls. The tests of a
//! project set parallel share it, so each helper is used by some and not all.
#![allow(dead_code)]

#[path = "../../src/scratch.rs"]
mod scratch;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use scratch::Scratch;

const SYNC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mem-sync.sh");

pub const ROADMAP: &str = "\
# roadmap: gamma

- [x] m55-a One
- [ ] m55-b Two  [after: m55-a]
- [ ] m55-c Three  [after: m55-b]
- [ ] m56-a Four  [after: m55-a]
";

/// The clone a thread of the project's Claude Project stands in.
pub const CLOUD: &str = "cloud";

/// An origin whose main holds one commit, the clones `nuc` and `mini`, and
/// a cloud VM's, [`CLOUD`], which mem there lists no checkout for.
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
        for device in ["nuc", "mini", CLOUD] {
            let clone = w.checkout(device);
            let clone_arg = clone.to_str().unwrap();
            w.git(w.work.path(), &["clone", "-q", origin, clone_arg]);
            if device == "nuc" {
                w.work.put("nuc/gamma/shared.txt", "one\n");
                w.git(&clone, &["add", "."]);
                w.git(&clone, &["commit", "-q", "-m", "start"]);
                w.git(&clone, &["push", "-q", "origin", "HEAD:main"]);
            }
            if device == CLOUD {
                w.runs(&[]);
            } else {
                w.work.put(
                    &format!("{device}/projects.json"),
                    &format!(
                        r#"{{"projects":[{{"name":"gamma","parallel":true,"checkouts":["{clone_arg}"],"roadmap_status":"approved"}}]}}"#
                    ),
                );
            }
            w.work.script(
                &format!("{device}/mem"),
                r#"
dir=$(dirname "$0")
echo "$*" >>"$dir/mem.log"
case "$1" in
projects) cat "$dir/projects.json" ;;
roadmap)
	[ "$2" = --tick ] && [ -f "$dir/tick-fails" ] && grep -qx "$3" "$dir/tick-fails" && exit 1
	[ "$2" = --tick ] && { sed -i "s/^- \[ \] $3 /- [x] $3 /" "$dir/../roadmap.md"; exit; }
	# A replica that is behind reads a roadmap of its own.
	[ -f "$dir/roadmap.md" ] && cat "$dir/roadmap.md" || cat "$dir/../roadmap.md" ;;
finding) [ -f "$dir/findings-$5.json" ] && cat "$dir/findings-$5.json" || echo '{"items":[]}' ;;
project)
	# A thread's record lands in its replica, unless the store kept another's.
	if [ "$2 $3 $4" = "set runner cloud" ] && [ ! -f "$dir/runner-refused" ]; then
		python3 - "$dir/projects.json" "$5" "$7" <<'PY_EOF'
import datetime, json, sys
path, id, slug = sys.argv[1:4]
# The store keeps the record that reached it first, and the replica takes it.
try: id = open(path.replace("projects.json", "runner-winner")).read().strip()
except FileNotFoundError: pass
doc = json.load(open(path))
row = doc["projects"][0]
since = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
was = [r for r in row["runners"] if r["milestone"] == slug]
earlier = [s for r in was for s in r["earlier"] + [r["id"]] if s != id]
first = next((r["first"] for r in was if r["id"] == id), since)
row["runners"] = [r for r in row["runners"] if r["milestone"] != slug] + [
    {"machine": "cloud", "id": id, "since": since, "first": first, "earlier": earlier,
     "account": "main", "milestone": slug, "landed": False,
     "handoff_at": next((r["handoff_at"] for r in was), None)}]
json.dump(doc, open(path, "w"))
PY_EOF
	fi
	# A project key lands in the list every later call reads.
	case "$2 $3" in
	"set wide") sed -i 's/"parallel":true/"parallel":true,"wide":true/' "$dir/projects.json" ;;
	"unset wide") sed -i 's/,"wide":true//' "$dir/projects.json" ;;
	esac
	[ "$2" = current ] || exit 0
	printf '{"id":"01G","name":"gamma","root":"%s","verify":"%s"}' \
		"$(git rev-parse --show-toplevel)" "$(cat "$dir/verify" 2>/dev/null || echo true)" ;;
log)
	# With words of its own it writes a line, newer than every other.
	case "$2" in
	--*) cat "$dir/log.json" 2>/dev/null || echo '{"items":[]}' ;;
	*) python3 - "$dir/log.json" "$2" <<'PY_EOF'
import json, sys, time
path, title = sys.argv[1:3]
try: doc = json.load(open(path))
except FileNotFoundError: doc = {"items": []}
ms, at = int(time.time() * 1000), ""
for _ in range(10):
    at, ms = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"[ms & 31] + at, ms >> 5
id = at + "%016d" % len(doc["items"])
# As the real one: a title over 100 bytes is cut, and the file has it whole.
file = path.replace("log.json", id + ".md")
with open(file, "w") as item: item.write('+++\nid = "%s"\n+++\n\n%s\n' % (id, title))
if len(title) > 100: title = title[:97] + "\u2026"
doc["items"].append({"id": id, "project": "gamma", "title": title, "path": file})
json.dump(doc, open(path, "w"))
PY_EOF
	;;
	esac ;;
show) cat "$dir/q-$2.json" ;;
# With none, the real one prints an empty list and exits 1.
questions) cat "$dir/questions.json" 2>/dev/null || { echo '{"questions":[]}'; exit 1; } ;;
sync)
	# What another machine wrote arrives with a sync, unless it is stuck.
	n=0
	if [ -f "$dir/stuck" ]; then
		n=2
	else
		[ -f "$dir/arrives.md" ] && mv "$dir/arrives.md" "$dir/../roadmap.md"
		[ -d "$dir/arrives" ] && mv "$dir/arrives/"* "$dir"
	fi
	sh "$SYNC" $n "" "$(cat "$dir/seq" 2>/dev/null)" ;;
handoff)
	on=$(git branch --show-current 2>/dev/null)
	case "$on" in cloud/gamma-*) on=${on#cloud/gamma-} ;; *) on= ;; esac
	on=${MEM_MILESTONE:-$on}
	case "$*" in
	*--json*) cat "$dir/handoff-$on.json" 2>/dev/null ;;
	*) cat "$dir/handoff-$on.md" 2>/dev/null ;;
	esac ;;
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
	name=$3
	[ -f "$dir/new-fails" ] && { cat "$dir/new-fails" >&2; exit 1; }
	[ -f "$dir/new-kills" ] && kill -9 "$PPID" && exit 1
	# The goal's first sentence, which is what names the milestones it runs.
	shift 12
	printf '{"id":"%s","state":"working","task":"%slanded."}\n' \
		"$name" "${1%%landed.*}" >>"$dir/agents"
	echo "started $name"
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

    /// The row a thread's mem gives for gamma, with `runners`. The rest is
    /// what palmshop's row held when it was set parallel: the runner of its
    /// last serial milestone, and the first open milestone, which a device
    /// builds.
    pub fn runs(&self, runners: &[String]) {
        self.work.put(
            &format!("{CLOUD}/projects.json"),
            &format!(
                r#"{{"projects":[{{"name":"gamma","parallel":true,"checkouts":[],"roadmap_status":"approved",
"remote":"github.com-lareys/me/gamma","milestone":"m55-b","handoff_at":"2026-12-19T22:27:08Z",
"runner":{{"machine":"nuc","id":"gamma-m55-a","since":"2026-12-19T22:27:15Z","first":"2026-12-19T22:27:15Z","earlier":[],"milestone":null,"account":null}},
"runners":[{}]}}]}}"#,
                runners.join(",")
            ),
        );
    }

    /// `workflow go gamma --cloud --print` in the thread `session`.
    pub fn thread(&self, session: &str) -> Command {
        self.in_thread(session, &["go", "gamma", "--cloud", "--print"])
    }

    /// `workflow <args>` in the thread `session`, standing in its clone.
    pub fn in_thread(&self, session: &str, args: &[&str]) -> Command {
        let mut run = self.same_machine(CLOUD, args);
        run.env("CLAUDE_CODE_REMOTE_SESSION_ID", session)
            .env("WORKFLOW_ACCOUNT", "main")
            .current_dir(self.checkout(CLOUD));
        run
    }

    /// `workflow <args>` with the environment [`World::command`] gives.
    fn same_machine(&self, device: &str, args: &[&str]) -> Command {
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
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        run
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
            .env("SYNC", SYNC)
            .env("MEM_SYNC_WAIT_MS", "300")
            .env("WORKFLOW_DF", self.work.at(&format!("{device}/df")))
            .env("WORKFLOW_PROC", self.work.at(&format!("{device}/proc")))
            .env("HOME", self.work.mkdir(&format!("{device}/home")))
            .env("XDG_STATE_HOME", self.work.at(&format!("{device}/state")))
            .env("GIT_CONFIG_GLOBAL", self.work.at("gitconfig"))
            .env_remove("HUB_LOCAL_SOCKET")
            .env_remove("CLAUDE_CODE_REMOTE_SESSION_ID")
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

    /// A handoff of `slug` written `ago` seconds ago, as `mem handoff --json`
    /// gives it, in `at`: a device's folder, or `<device>/arrives` for one
    /// its next sync brings.
    pub fn handoff(&self, at: &str, slug: &str, text: &str, ago: u64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let id = ulid(now.as_millis() as u64 - ago * 1000);
        self.work.put(
            &format!("{at}/handoff-{slug}.json"),
            &format!(r#"{{"id":"{id}","kind":"handoff","body":"\n{text}\n"}}"#),
        );
    }

    /// A device's local hub, which answers each `GET /run` about the other
    /// device with `state`, and keeps the request lines it got in
    /// `<device>/hub.log`. A hub knows a machine by the name in its
    /// qshell/machine, which for mini is not its tailnet name: any other name
    /// is a machine no peer answers for.
    pub fn local_hub(&self, device: &str, state: &str) {
        let hub = self.work.mkdir(&format!("{device}/state/hub"));
        let _ = std::fs::remove_file(hub.join("local.sock"));
        let listener = UnixListener::bind(hub.join("local.sock")).unwrap();
        let log = self.work.at(&format!("{device}/hub.log"));
        let peer = match device {
            "nuc" => "machine=mac-mini-m2&",
            _ => "machine=nuc&",
        };
        let state = state.to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut line = String::new();
                let _ = BufReader::new(&stream).read_line(&mut line);
                let known = line.contains(peer);
                let body = format!(
                    r#"{{"state":"{}"}}"#,
                    if known { &state } else { "offline" }
                );
                let before = std::fs::read_to_string(&log).unwrap_or_default();
                let _ = std::fs::write(&log, before + line.trim_end() + "\n");
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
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

/// A mem id made at `ms`: a ULID, whose first ten characters are its time.
pub fn ulid(ms: u64) -> String {
    const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let time: String = (0..10)
        .rev()
        .map(|n| CROCKFORD[(ms >> (5 * n)) as usize & 31] as char)
        .collect();
    format!("{time}XXXXXXXXXXXXXXXX")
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

    /// `mem log "<text>"` on a device.
    pub fn log(&self, device: &str, text: &str) {
        let mem = self.work.at(&format!("{device}/mem"));
        let done = Command::new(mem).args(["log", text]).status().unwrap();
        assert!(done.success());
    }

    /// The log lines of a device, oldest first.
    pub fn logged(&self, device: &str) -> Vec<String> {
        let text = self.work.read(&format!("{device}/log.json"));
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        let items = doc["items"].as_array().unwrap();
        items
            .iter()
            .map(|item| item["title"].as_str().unwrap().to_string())
            .collect()
    }

    /// `workflow <args>` as the milestone's orchestrator runs it, standing in
    /// its worktree.
    pub fn in_run(&self, device: &str, slug: &str, args: &[&str]) -> Command {
        let mut run = self.same_machine(device, args);
        run.current_dir(tree(self, device, slug));
        run
    }

    /// `workflow land` in the walk turn, which it takes first.
    pub fn land(&self, device: &str, slug: &str) -> Output {
        let took = self.in_run(device, slug, &["turn", "take"]).output();
        assert_eq!(said(&took.unwrap()), "turn: yours\n");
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
