//! `workflow guard agent` on a walker's launch: its brief says where it walks
//! and at which commit, in a line `WALKS: <worktree path or address> at
//! <sha>`, and that place is not the session's own checkout, where the
//! orchestrator's fixes land mid-walk.

#[path = "../src/scratch.rs"]
mod scratch;

use std::io::Write;
use std::path::Path;
use std::process::{Output, Stdio};

use scratch::Scratch;
use serde_json::json;

const NO_LINE: &str = "WALKS: <worktree path or address> at <sha>";
const OWN_CHECKOUT: &str = "walk in a detached worktree";

fn git(cwd: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(cwd)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn launch(cwd: &Path, subagent: Option<&str>, prompt: &str) -> Output {
    let mut tool = json!({ "description": "walk", "prompt": prompt });
    if let Some(kind) = subagent {
        tool["subagent_type"] = json!(kind);
    }
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Agent",
        "tool_input": tool,
        "cwd": cwd,
    });
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", "agent"])
        .env("WORKFLOW_MEM", "/nonexistent/mem")
        .env("HOME", "/nonexistent")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn refused(out: &Output, says: &str) -> bool {
    let reason = String::from_utf8_lossy(&out.stderr);
    out.status.code() == Some(2)
        && reason.starts_with("workflow guard refused this on purpose: ")
        && reason.contains(says)
        && reason.trim_end().lines().count() <= 2
}

fn passes(out: &Output) -> bool {
    out.status.code() == Some(0) && out.stderr.is_empty() && out.stdout.is_empty()
}

/// A checkout with one commit and a detached worktree of it beside it.
fn checkout(w: &Scratch) -> (std::path::PathBuf, std::path::PathBuf) {
    let repo = w.mkdir("repo");
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "a"]);
    let walk = w.at("cache/walk");
    git(
        &repo,
        &["worktree", "add", "-q", "--detach", walk.to_str().unwrap()],
    );
    (repo, walk)
}

#[test]
fn a_dogfooder_launch_with_no_walks_line_is_refused() {
    let w = Scratch::new("guard-walks-none");
    let (repo, _) = checkout(&w);
    let out = launch(
        &repo,
        Some("dogfooder"),
        "Walk the Show path.\nSteps: 1. open it",
    );
    assert!(refused(&out, NO_LINE), "{out:?}");
}

#[test]
fn a_general_purpose_launch_that_loads_the_dogfood_skill_is_held_the_same_way() {
    let w = Scratch::new("guard-walks-gp");
    let (repo, _) = checkout(&w);
    for kind in [None, Some("general-purpose")] {
        let out = launch(&repo, kind, "Load the dogfood skill and walk these steps.");
        assert!(refused(&out, NO_LINE), "{kind:?}: {out:?}");
    }
}

#[test]
fn a_walk_of_an_address_or_a_detached_worktree_passes() {
    let w = Scratch::new("guard-walks-pass");
    let (repo, walk) = checkout(&w);
    for line in [
        "WALKS: https://staging.example.com at aecbf0d7".to_string(),
        format!("WALKS: {} at aecbf0d7", walk.display()),
        "  WALKS: ~/.cache/lathe-m56/walk at aecbf0d7".to_string(),
    ] {
        let out = launch(
            &repo,
            Some("dogfooder"),
            &format!("Walk it.\n{line}\nSteps: 1"),
        );
        assert!(passes(&out), "{line}: {out:?}");
    }
}

#[test]
fn a_walk_of_the_sessions_own_checkout_is_refused() {
    let w = Scratch::new("guard-walks-own");
    let (repo, _) = checkout(&w);
    let sub = w.mkdir("repo/apps/web");
    for (cwd, place) in [
        (&repo, repo.display().to_string()),
        (&sub, repo.display().to_string()),
        (&repo, ".".to_string()),
        (&repo, format!("{}/apps/web", repo.display())),
    ] {
        let prompt = format!("Load the dogfood skill.\nWALKS: {place} at aecbf0d7");
        let out = launch(cwd, Some("dogfooder"), &prompt);
        assert!(refused(&out, OWN_CHECKOUT), "{place} from {cwd:?}: {out:?}");
    }
}

#[test]
fn a_launch_that_is_no_walker_needs_no_walks_line() {
    let w = Scratch::new("guard-walks-other");
    let (repo, _) = checkout(&w);
    for (kind, prompt) in [
        ("scout", "Find where the dogfood skill makes its worktree."),
        (
            "reviewer",
            "Read the commits; the dogfood skill is out of scope.",
        ),
        ("general-purpose", "Summarise this file."),
    ] {
        let out = launch(&repo, Some(kind), prompt);
        assert!(passes(&out), "{kind}: {out:?}");
    }
}
