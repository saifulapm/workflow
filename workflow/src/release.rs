//! `workflow release`: a landed checks milestone pushes workflow's trunk,
//! pins it in the dotfiles and tells Saiful. Every check comes before the
//! first push, and a dotfiles push that is refused takes its pin commit back,
//! so a refused release moves no pin and tells nobody.

use std::path::{Path, PathBuf};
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
            Some((milestone, walk_sha(rest)?))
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
    // A `no walk` line names no commit. Its milestone's commits were made
    // before it, so one of them still unpushed is a commit on the trunk
    // dated at or before the line; commits made after it are later work.
    let unpushed: Vec<i64> = git
        .out(&["log", "--format=%ct", &format!("{origin_trunk}..HEAD")])
        .unwrap_or_default()
        .lines()
        .filter_map(|ct| ct.parse().ok())
        .collect();
    let unpushed_no_walk = lines.iter().any(|line| {
        line.title.starts_with("no walk")
            && match memcli::ulid_time(&line.id) {
                Some(at) => unpushed.iter().any(|&ct| ct <= at.as_second()),
                None => !unpushed.is_empty(),
            }
    });
    if unpushed_no_walk {
        return Err(Refused(format!(
            "a milestone logged no walk since origin's {trunk} and is not pushed"
        )));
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
    // The pin's push would carry them out too, and they have no yes of their own.
    if !ancestor(&dgit, "HEAD", &dots_origin) {
        return Err(Refused(format!(
            "the dotfiles' {branch} holds commits origin lacks; push them with a yes first"
        )));
    }
    let dots_head = dgit
        .out(&["rev-parse", "HEAD"])
        .ok_or_else(|| Failed(format!("{} has no commit", dots.display())))?;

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

    if let Err(why) = push(&top, &format!("HEAD:{trunk}")) {
        warn(&why);
        return Err(Refused(format!("origin refused {trunk}")));
    }
    let url = pin.url.replace("{version}", &head);
    let sha256 = archive_sha256(&url).map_err(|why| {
        Failed(format!(
            "workflow {new7} is pushed and the pin is unchanged: {why}"
        ))
    })?;
    let write = |text: &str| {
        std::fs::write(&file, text)
            .map_err(|err| Failed(format!("cannot write {}: {err}", file.display())))
    };
    write(&pinned(&old_text, &pin, &head, &sha256))?;
    let subject = format!("Pin workflow at {slug}");
    let committed = dgit.capture(&["commit", "-q", "-m", &subject, "--", "versions.toml"]);
    if !committed.ok {
        warn(String::from_utf8_lossy(&committed.stderr).trim());
        write(&old_text)?;
        return Err(Failed(format!(
            "workflow {new7} is pushed; the pin commit failed, so the pin is unchanged"
        )));
    }
    if let Err(why) = push(&dots, &format!("HEAD:{branch}")) {
        warn(&why);
        // Back to the dotfiles HEAD with the index kept, so a file another
        // session staged stays staged; then versions.toml alone goes back.
        let undone = dgit.quiet(&["reset", "-q", "--soft", &dots_head])
            && write(&old_text).is_ok()
            && dgit.quiet(&["reset", "-q", "--", "versions.toml"]);
        if !undone {
            return Err(Failed(format!(
                "the dotfiles' origin refused {branch}, and the pin commit could not be undone"
            )));
        }
        return Err(Refused(format!(
            "the dotfiles' origin refused {branch}; workflow {new7} is pushed, the pin is unchanged"
        )));
    }
    let told = Command::new(memcli::bin())
        .args(["tell", "--project", PROJECT, &text.join("\n")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !told {
        return Err(Failed(format!(
            "workflow {new7} is pinned and pushed, but mem tell failed"
        )));
    }
    println!("released {slug}: workflow {new7} pinned, was {old7}");
    Ok(())
}

/// `git push origin <refspec>`, never forced. The push hook lets it through
/// on this variable: a checks milestone carries a standing yes. On a refusal
/// it says git's reason.
fn push(dir: &Path, refspec: &str) -> Result<(), String> {
    let out = Command::new("git")
        .args(["push", "-q", "origin", refspec])
        .env("WORKFLOW_ALLOW_PUSH", "1")
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("cannot run git: {err}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The sha256 of the archive at `url`. GitHub serves a commit's archive a
/// moment after its push, so curl tries 5 more times, 2 seconds apart.
fn archive_sha256(url: &str) -> Result<String, String> {
    let path = std::env::temp_dir().join(format!("workflow-release-{}.tar.gz", std::process::id()));
    let got = Command::new("curl")
        .args([
            "-fsSL",
            "--retry",
            "5",
            "--retry-delay",
            "2",
            "--retry-all-errors",
        ])
        .arg(url)
        .arg("-o")
        .arg(&path)
        .stdin(Stdio::null())
        .output();
    let summed = match got {
        Ok(out) if out.status.success() => Command::new("sha256sum").arg(&path).output().ok(),
        _ => None,
    };
    let _ = std::fs::remove_file(&path);
    let summed = summed
        .filter(|out| out.status.success())
        .ok_or_else(|| format!("cannot download {url}"))?;
    let sum = String::from_utf8_lossy(&summed.stdout);
    let sum = sum.split_whitespace().next().unwrap_or("");
    if sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(sum.to_string())
    } else {
        Err(format!("cannot hash the archive of {url}"))
    }
}

/// `text` with the pin's version and sha256 set; every other byte stays.
fn pinned(text: &str, pin: &Pin, version: &str, sha256: &str) -> String {
    text.split_inclusive('\n')
        .enumerate()
        .map(|(i, line)| match i {
            _ if i == pin.version_line => set_value(line, version),
            _ if i == pin.sha256_line => set_value(line, sha256),
            _ => line.to_string(),
        })
        .collect()
}

/// `line` with its first quoted value replaced, so a trailing comment stays.
fn set_value(line: &str, value: &str) -> String {
    let Some(open) = line.find('"') else {
        return line.to_string();
    };
    let Some(len) = line[open + 1..].find('"') else {
        return line.to_string();
    };
    format!(
        "{}\"{value}\"{}",
        &line[..open],
        &line[open + 1 + len + 1..]
    )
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

/// The workflow `[[pin]]` of versions.toml: its version and url values, and
/// the indexes of its version and sha256 lines among the file's lines.
struct Pin {
    version: String,
    url: String,
    version_line: usize,
    sha256_line: usize,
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
        let (mut name, mut version, mut url, mut sha256) = (None, None, None, None);
        for (i, line) in lines.iter().enumerate().take(pair[1]).skip(pair[0] + 1) {
            match key_value(line) {
                Some(("name", v)) => name = Some(v),
                Some(("version", v)) => version = Some((i, v)),
                Some(("url", v)) => url = Some(v),
                Some(("sha256", _)) => sha256 = Some(i),
                _ => {}
            }
        }
        if name == Some(PROJECT) {
            let (version_line, version) = version?;
            return Some(Pin {
                version: version.to_string(),
                url: url?.to_string(),
                version_line,
                sha256_line: sha256?,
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

/// The sha a walk line names after `at `: a run of 7 to 40 hex digits that
/// ends the line or comes before whitespace or `:`. A ref such as `HEAD` or
/// `main` is no walk, since it names whatever commit is there now.
fn walk_sha(rest: &str) -> Option<&str> {
    let len = rest
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(rest.len());
    let ends = rest[len..]
        .chars()
        .next()
        .is_none_or(|c| c.is_whitespace() || c == ':');
    ((7..=40).contains(&len) && ends).then(|| &rest[..len])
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
