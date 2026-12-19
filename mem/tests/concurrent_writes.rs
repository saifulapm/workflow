//! Processes that write one file of the store at the same moment: each write
//! lands, or its caller is told to read again, and none is lost in silence.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Output, Stdio};

use common::{World, code, mem, mem_command, stderr, stdout};
use serde_json::Value;

/// How often each race is run. With nothing held from the read to the write,
/// each loses a write in its first round.
const ROUNDS: usize = 5;

/// A clear loses only to a tick that has compared and not yet renamed, which
/// took up to 7 rounds to hit.
const CLEAR_ROUNDS: usize = 40;

#[track_caller]
fn ok(out: &Output) -> String {
    assert_eq!(code(out), 0, "{}", stderr(out));
    stdout(out)
}

/// The checkout of a project that shares its writes, as a real one does: each
/// write also goes to the outbox, between its compare and its rename.
fn shop(w: &World) -> PathBuf {
    let repo = w.repo("shop", None);
    ok(&mem(w, &repo, &["log", "started"]));
    ok(&mem(w, &repo, &["project", "set", "share"]));
    repo
}

/// Starts `mem` once for each argument list, then waits for them all.
fn together(w: &World, cwd: &Path, calls: &[Vec<&str>]) -> Vec<Output> {
    let started: Vec<Child> = calls
        .iter()
        .map(|args| {
            mem_command(w, cwd, args, &[])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    started
        .into_iter()
        .map(|child| child.wait_with_output().unwrap())
        .collect()
}

#[track_caller]
fn no_strays(w: &World, cwd: &Path) {
    let doctor: Value = serde_json::from_str(&ok(&mem(w, cwd, &["doctor", "--json"]))).unwrap();
    let found: Vec<&Value> = doctor["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| ["stray", "temp", "conflict"].contains(&f["check"].as_str().unwrap()))
        .collect();
    assert!(found.is_empty(), "{found:?}");
}

/// 24 open lines under `header`, each ticked by a process of its own.
#[track_caller]
fn every_tick_lands(w: &World, noun: &str, header: &str) {
    let repo = shop(w);
    let ids: Vec<String> = (1..=24).map(|n| format!("t{n}")).collect();
    let text = |mark: &str| {
        let lines: String = ids
            .iter()
            .map(|id| format!("- [{mark}] {id} Do it\n"))
            .collect();
        format!("{header}\n\n{lines}")
    };
    let path = w.dir.join("open.md");
    std::fs::write(&path, text(" ")).unwrap();
    let set = [noun, "--set-file", path.to_str().unwrap()];
    let ticks: Vec<Vec<&str>> = ids.iter().map(|id| vec![noun, "--tick", id]).collect();
    for round in 1..=ROUNDS {
        ok(&mem(w, &repo, &[noun, "--clear"]));
        ok(&mem(w, &repo, &set));
        for (id, out) in ids.iter().zip(together(w, &repo, &ticks)) {
            assert_eq!(code(&out), 0, "round {round}, {id}: {}", stderr(&out));
        }
        assert_eq!(
            ok(&mem(w, &repo, &[noun])),
            text("x"),
            "round {round} lost a tick"
        );
    }
    no_strays(w, &repo);
}

#[test]
fn milestones_ticked_at_the_same_moment_all_stay_ticked() {
    let w = World::new("race-roadmap");
    every_tick_lands(&w, "roadmap", "# roadmap: shop");
}

#[test]
fn tasks_ticked_at_the_same_moment_all_stay_ticked() {
    let w = World::new("race-plan");
    every_tick_lands(&w, "plan", "# plan: shop");
}

#[test]
fn a_checklist_cleared_while_its_tasks_are_ticked_stays_cleared() {
    let w = World::new("race-clear");
    let repo = shop(&w);
    let ids: Vec<String> = (1..=8).map(|n| format!("t{n}")).collect();
    let lines: String = ids.iter().map(|id| format!("- [ ] {id} Do it\n")).collect();
    let path = w.dir.join("open.md");
    std::fs::write(&path, format!("# plan: shop\n\n{lines}")).unwrap();
    let mut calls: Vec<Vec<&str>> = ids.iter().map(|id| vec!["plan", "--tick", id]).collect();
    calls.insert(4, vec!["plan", "--clear"]);
    for round in 1..=CLEAR_ROUNDS {
        ok(&mem(
            &w,
            &repo,
            &["plan", "--set-file", path.to_str().unwrap()],
        ));
        let outs = together(&w, &repo, &calls);
        ok(&outs[4]);
        let out = mem(&w, &repo, &["plan"]);
        assert_eq!(code(&out), 1, "round {round}: {}", stdout(&out));
    }
    no_strays(&w, &repo);
}

#[test]
fn one_of_several_writers_of_a_page_lands_and_the_others_are_told() {
    let w = World::new("race-wiki");
    let repo = shop(&w);
    let write = |base: Option<&str>| {
        let mut args = vec!["wiki", "pricing", "--stdin", "--note", "race"];
        args.extend(base.iter().flat_map(|base| ["--base", base]));
        mem_command(&w, &repo, &args, &[])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut first = write(None);
    let mut input = first.stdin.take().unwrap();
    input.write_all(b"# Pricing\n").unwrap();
    drop(input);
    ok(&first.wait_with_output().unwrap());
    // More than a pipe holds, so a text sent whole has a reader, which
    // looked at the page it replaces before it began to read.
    let filler = "a line of the page\n".repeat(10_000);

    for round in 1..=ROUNDS {
        let said = stderr(&mem(&w, &repo, &["wiki", "pricing"]));
        let base = said
            .split_whitespace()
            .last()
            .unwrap_or_else(|| panic!("no base in {said:?}"));
        let texts: Vec<String> = (1..=8)
            .map(|n| format!("# Pricing\n\nround {round}, writer {n}\n{filler}"))
            .collect();
        let mut writers: Vec<Child> = texts.iter().map(|_| write(Some(base))).collect();
        let inputs: Vec<ChildStdin> = writers
            .iter_mut()
            .zip(&texts)
            .map(|(child, text)| {
                let mut input = child.stdin.take().unwrap();
                input.write_all(text.as_bytes()).unwrap();
                input
            })
            .collect();
        // Each has read the whole text and waits for its end: now all go on.
        drop(inputs);
        let mut landed = Vec::new();
        for (n, child) in writers.into_iter().enumerate() {
            let out = child.wait_with_output().unwrap();
            match code(&out) {
                0 => landed.push(n),
                other => assert_eq!(other, 5, "round {round}: {}", stderr(&out)),
            }
        }
        assert_eq!(landed.len(), 1, "round {round}: {landed:?} all landed");
        let page = ok(&mem(&w, &repo, &["wiki", "pricing"]));
        assert!(page == texts[landed[0]], "round {round}: another's text");
    }
    no_strays(&w, &repo);
}

#[test]
fn project_keys_set_at_the_same_moment_are_all_there() {
    let w = World::new("race-keys");
    let repo = shop(&w);
    let keys = ["verify", "hygiene-exempt", "land-ci", "paused", "parallel"];
    for round in 1..=ROUNDS {
        for key in keys {
            ok(&mem(&w, &repo, &["project", "unset", key]));
        }
        let remote = format!("github.com/me/shop{round}");
        let calls: Vec<Vec<&str>> = [
            ["verify", "just test"],
            ["hygiene-exempt", "tests/**"],
            ["land-ci", "ci.yml"],
            ["paused", "saiful"],
            ["parallel", "on"],
            ["remote", &remote],
        ]
        .iter()
        .map(|pair| [&["project", "set"][..], pair].concat())
        .collect();
        for out in together(&w, &repo, &calls) {
            ok(&out);
        }
        let read =
            |args: &[&str]| -> Value { serde_json::from_str(&ok(&mem(&w, &repo, args))).unwrap() };
        let current = read(&["project", "current", "--json"]);
        let row = read(&["projects", "--json"])["projects"][0].clone();
        assert_eq!(current["verify"], "just test", "round {round}");
        assert_eq!(current["hygiene_exempt"], "tests/**", "round {round}");
        assert_eq!(current["land_ci"], "ci.yml", "round {round}");
        assert!(
            row["paused"]
                .as_str()
                .is_some_and(|p| p.ends_with("saiful")),
            "round {round}: {row}"
        );
        assert_eq!(row["parallel"], true, "round {round}");
        assert_eq!(row["remote"], remote.as_str(), "round {round}");
    }
    no_strays(&w, &repo);
}
