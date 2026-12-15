//! `workflow release`: a landed checks milestone pushes workflow's trunk,
//! pins it in the dotfiles and tells Saiful. Every refusal comes before the
//! first push, so a refused release leaves both repos as they were.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::gitcmd::Git;
use crate::{exit, memcli, warn};

const PROJECT: &str = "workflow";

enum Stop {
    /// exit 2, `release: refused: <why>` on stdout.
    Refused(String),
    /// exit 1, the reason on stderr.
    Failed(String),
}

use Stop::{Failed, Refused};

/// `workflow release --milestone <slug> [--dry-run]`.
pub fn cmd_release(slug: &str, dry_run: bool) -> i32 {
    match release(slug, dry_run) {
        Ok(()) => exit::OK,
        Err(Refused(why)) => {
            println!("release: refused: {why}");
            exit::USAGE
        }
        Err(Failed(why)) => {
            warn(format!("release: {why}"));
            exit::FAILED
        }
    }
}

/// c1-, c2- and c3- milestones and checks-next carry a standing yes to push.
fn is_checks(slug: &str) -> bool {
    ["c1-", "c2-", "c3-"].iter().any(|p| slug.starts_with(p)) || slug == "checks-next"
}

fn release(slug: &str, dry_run: bool) -> Result<(), Stop> {
    if !is_checks(slug) {
        return Err(Refused(format!("{slug} is not a checks milestone")));
    }
    let top = Git::here()
        .toplevel()
        .ok_or_else(|| Failed("not in a git checkout".to_string()))?;
    let git = Git::at(&top);
    let trunk = git
        .out(&["branch", "--show-current"])
        .ok_or_else(|| Failed("HEAD is on no branch".to_string()))?;
    let head = git
        .out(&["rev-parse", "HEAD"])
        .ok_or_else(|| Failed("HEAD names no commit".to_string()))?;
    let lines = memcli::log_lines(PROJECT)
        .ok_or_else(|| Failed(format!("mem cannot list {PROJECT}'s log")))?;
    let walks: Vec<(&str, &str)> = lines
        .iter()
        .filter_map(|line| {
            let (milestone, rest) = line.title.strip_prefix("walked ")?.split_once(" at ")?;
            Some((milestone, rest.split_whitespace().next()?))
        })
        .collect();
    let walked_head = walks
        .iter()
        .any(|(m, sha)| *m == slug && commit(&git, sha).as_deref() == Some(head.as_str()));
    if !walked_head {
        return Err(Refused(format!("no walk line for {slug}")));
    }

    if !git.quiet(&["fetch", "-q", "origin"]) {
        return Err(Failed("cannot fetch origin".to_string()));
    }
    let origin_trunk = git
        .out(&[
            "rev-parse",
            "-q",
            "--verify",
            &format!("refs/remotes/origin/{trunk}"),
        ])
        .ok_or_else(|| Failed(format!("origin has no {trunk}")))?;
    // A walked milestone that still asks before its push must not ride out
    // on this one's standing yes.
    for (m, sha) in &walks {
        if is_checks(m) {
            continue;
        }
        let Some(sha) = commit(&git, sha) else {
            continue;
        };
        if ancestor(&git, &sha, "HEAD") && !ancestor(&git, &sha, &origin_trunk) {
            return Err(Refused(format!("{m} is on the trunk and not pushed")));
        }
    }
    if !ancestor(&git, &origin_trunk, "HEAD") {
        return Err(Refused(format!("origin/{trunk} has commits {trunk} lacks")));
    }

    let dots = dotfiles();
    let dgit = Git::at(&dots);
    let file = dots.join("versions.toml");
    let old_text = std::fs::read_to_string(&file)
        .map_err(|err| Failed(format!("cannot read {}: {err}", file.display())))?;
    let pin = workflow_pin(&old_text)
        .ok_or_else(|| Failed(format!("no workflow pin in {}", file.display())))?;
    let status = dgit.capture(&["status", "--porcelain", "--", "versions.toml"]);
    if !status.ok || !status.text().is_empty() {
        return Err(Refused(format!(
            "{} has a change of its own; commit or drop it first",
            file.display()
        )));
    }
    let branch = dgit
        .out(&["branch", "--show-current"])
        .ok_or_else(|| Failed(format!("{} is on no branch", dots.display())))?;
    if !dgit.quiet(&["fetch", "-q", "origin"]) {
        return Err(Failed(format!("cannot fetch {}'s origin", dots.display())));
    }
    let dots_origin = format!("refs/remotes/origin/{branch}");
    if !ancestor(&dgit, &dots_origin, "HEAD") {
        return Err(Refused(format!(
            "the dotfiles' origin/{branch} has commits {branch} lacks"
        )));
    }

    let (old7, new7) = (short(&pin.version), short(&head));
    let text = message(slug, new7, old7);
    if dry_run {
        println!("push: {trunk} {}..{new7} to origin", short(&origin_trunk));
        println!(
            "pin: versions.toml workflow {old7} -> {new7}, commit \"Pin workflow at {slug}\", push"
        );
        println!("tell: {}", text.join("; "));
        return Ok(());
    }
    Err(Failed("the release itself is not built yet".to_string()))
}

/// The tell's lines: the pin, one line a Check of the milestone's plan,
/// and how a machine takes the pin.
fn message(slug: &str, new7: &str, old7: &str) -> Vec<String> {
    let mut lines = vec![format!("workflow {new7} pinned, was {old7}")];
    lines.extend(checks(slug));
    lines.push("apply: dots update".to_string());
    lines
}

/// The `### N. ` headings of the milestone's plan, prefix off; none when mem
/// has no plan for it.
fn checks(slug: &str) -> Vec<String> {
    let Ok(out) = Command::new(memcli::bin())
        .args(["plan", slug, "--project", PROJECT])
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("### "))
        .map(|heading| {
            let rest = heading.trim_start_matches(|c: char| c.is_ascii_digit());
            match rest.strip_prefix(". ") {
                Some(text) if rest.len() < heading.len() => text.to_string(),
                _ => heading.to_string(),
            }
        })
        .collect()
}

/// `$WORKFLOW_DOTFILES`, else `$HOME/Codes/dotfiles`.
fn dotfiles() -> PathBuf {
    match std::env::var("WORKFLOW_DOTFILES") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Codes/dotfiles"),
    }
}

/// The workflow `[[pin]]` of versions.toml.
struct Pin {
    version: String,
}

fn workflow_pin(text: &str) -> Option<Pin> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut starts: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].starts_with("[["))
        .collect();
    starts.push(lines.len());
    for pair in starts.windows(2) {
        if lines[pair[0]].trim_end() != "[[pin]]" {
            continue;
        }
        let (mut name, mut version) = (None, None);
        for line in &lines[pair[0] + 1..pair[1]] {
            match key_value(line) {
                Some(("name", v)) => name = Some(v),
                Some(("version", v)) => version = Some(v),
                _ => {}
            }
        }
        if name == Some(PROJECT) {
            return Some(Pin {
                version: version?.to_string(),
            });
        }
    }
    None
}

/// `key = "value"` as its key and its value.
fn key_value(line: &str) -> Option<(&str, &str)> {
    let (key, rest) = line.split_once('=')?;
    let value = rest.trim_start().strip_prefix('"')?;
    Some((key.trim(), value.split_once('"')?.0))
}

/// The full sha of the commit `sha` names, None when it names none here.
fn commit(git: &Git, sha: &str) -> Option<String> {
    git.out(&["rev-parse", "-q", "--verify", &format!("{sha}^{{commit}}")])
}

fn ancestor(git: &Git, a: &str, b: &str) -> bool {
    git.quiet(&["merge-base", "--is-ancestor", a, b])
}

/// The first 7 characters of a sha: the old pin's need not be a commit here.
fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}
