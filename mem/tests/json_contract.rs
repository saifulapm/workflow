//! Every verb's `--json` output validates against the committed schema next to
//! it in `mem/schemas/`.
//!
//! The validator below is deliberately small — the schemas are written to the
//! subset it understands (see `mem/schemas/README.md`), because a JSON Schema
//! crate is not a dependency and a contract nobody can check is not a contract.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use common::{World, code, item, mem, mem_env, put, stderr};
use mem::item::Kind;
use serde_json::Value;

const P: &str = "01K2AAAAAAAAAAAAAAAAAAAAAA";

fn schema_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas")
}

fn load(name: &str) -> Value {
    let path = schema_dir().join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} is not JSON: {e}", path.display()))
}

/// Validates `value` against `schema`, collecting every complaint rather than
/// stopping at the first: a failing contract test should say everything that
/// drifted in one run.
fn check(schema: &Value, value: &Value, at: &str, problems: &mut Vec<String>) {
    if let Some(reference) = schema.get("$ref").and_then(|r| r.as_str()) {
        check(&load(reference), value, at, problems);
    }
    if let Some(types) = schema.get("type") {
        let wanted: Vec<&str> = match types {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(|t| t.as_str()).collect(),
            _ => Vec::new(),
        };
        let actual = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        // An integer is a number; the reverse is not true.
        let ok = wanted.contains(&actual) || (actual == "integer" && wanted.contains(&"number"));
        if !ok {
            problems.push(format!("{at}: expected {wanted:?}, got {actual} ({value})"));
        }
    }
    if let Some(Value::Array(allowed)) = schema.get("enum")
        && !allowed.contains(value)
    {
        problems.push(format!("{at}: {value} is not one of {allowed:?}"));
    }
    // As in JSON Schema, `required` speaks only to an object, so a nullable
    // object's null passes it.
    if let Some(Value::Array(required)) = schema.get("required")
        && value.is_object()
    {
        for key in required.iter().filter_map(|k| k.as_str()) {
            if value.get(key).is_none() {
                problems.push(format!("{at}: missing required key '{key}'"));
            }
        }
    }
    if let Some(Value::Object(properties)) = schema.get("properties")
        && let Some(object) = value.as_object()
    {
        for (key, sub) in properties {
            if let Some(found) = object.get(key) {
                check(sub, found, &format!("{at}.{key}"), problems);
            }
        }
        if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
            let known: BTreeSet<&String> = properties.keys().collect();
            for key in object.keys() {
                if !known.contains(key) {
                    problems.push(format!("{at}: unexpected key '{key}'"));
                }
            }
        }
    }
    if let Some(items) = schema.get("items")
        && let Some(array) = value.as_array()
    {
        for (n, element) in array.iter().enumerate() {
            check(items, element, &format!("{at}[{n}]"), problems);
        }
    }
}

/// Asserts one command's output against one schema, and returns the value so a
/// test can look closer.
#[track_caller]
fn validate(schema: &str, out: &std::process::Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let value: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|e| panic!("{schema}: output is not JSON ({e}): {text}"));
    let mut problems = Vec::new();
    check(
        &load(schema),
        &value,
        schema.trim_end_matches(".json"),
        &mut problems,
    );
    assert!(
        problems.is_empty(),
        "{schema}:\n  {}",
        problems.join("\n  ")
    );
    value
}

/// A store with one of everything, so the row shapes are exercised with real
/// values rather than empty arrays.
fn populated(tag: &str) -> (World, PathBuf) {
    let w = World::new(tag);
    let repo = w.repo("thing", Some("git@github.com:me/thing.git"));
    assert_eq!(
        code(&mem(
            &w,
            &repo,
            &[
                "save",
                "sessions use redis",
                "--type",
                "decision",
                "--tags",
                "redis,sessions"
            ]
        )),
        0
    );
    assert_eq!(code(&mem(&w, &repo, &["log", "ran the migration"])), 0);
    assert_eq!(
        code(&mem_env(
            &w,
            &repo,
            &["handoff", "--set", "stopped mid-migration; next: run it"],
            &[("MEM_SYNC_CMD", "true")]
        )),
        0
    );
    let plan = w.dir.join("plan.md");
    std::fs::write(&plan, "# plan: migrate\n- [ ] t1 run it\n").unwrap();
    assert_eq!(
        code(&mem(
            &w,
            &repo,
            &["plan", "--set-file", plan.to_str().unwrap()]
        )),
        0
    );
    (w, repo)
}

#[test]
fn every_verb_matches_its_committed_schema() {
    let (w, repo) = populated("json-contract");
    let quiet = [("MEM_SYNC_CMD", "true")];

    validate("context.json", &mem(&w, &repo, &["context", "--json"]));
    validate("projects.json", &mem(&w, &repo, &["projects", "--json"]));
    validate(
        "project-current.json",
        &mem(&w, &repo, &["project", "current", "--json"]),
    );
    // And again once a verifier is declared: the optional field is part of the
    // same contract, and a schema nobody validates with it present is a guess.
    assert_eq!(
        code(&mem(&w, &repo, &["project", "set", "verify", "just test"])),
        0
    );
    let current = validate(
        "project-current.json",
        &mem(&w, &repo, &["project", "current", "--json"]),
    );
    assert_eq!(current["verify"], serde_json::json!("just test"));
    assert!(current.get("machine").is_none(), "{current}");
    assert_eq!(
        code(&mem(
            &w,
            &repo,
            &["project", "set", "hygiene-exempt", "tests/**"]
        )),
        0
    );
    let current = validate(
        "project-current.json",
        &mem(&w, &repo, &["project", "current", "--json"]),
    );
    assert_eq!(current["hygiene_exempt"], serde_json::json!("tests/**"));
    assert_eq!(
        code(&mem(&w, &repo, &["project", "set", "land-ci", "ci.yml"])),
        0
    );
    let current = validate(
        "project-current.json",
        &mem(&w, &repo, &["project", "current", "--json"]),
    );
    assert_eq!(current["land_ci"], serde_json::json!("ci.yml"));
    validate("plan.json", &mem(&w, &repo, &["plan", "--json"]));
    // The roadmap prints through the same shape, with its status beside it.
    let roadmap = w.dir.join("roadmap.md");
    std::fs::write(&roadmap, "# roadmap: thing\n\n- [ ] m1-auth Sign-in\n").unwrap();
    let set = |args: &[&str]| assert_eq!(code(&mem(&w, &repo, args)), 0, "{args:?}");
    set(&["roadmap", "--set-file", roadmap.to_str().unwrap()]);
    set(&["roadmap", "--status", "approved"]);
    let doc = validate("plan.json", &mem(&w, &repo, &["roadmap", "--json"]));
    assert_eq!(doc["status"], "approved", "{doc}");
    validate(
        "plan-tick.json",
        &mem(&w, &repo, &["plan", "--tick", "t1", "--json"]),
    );
    validate("log.json", &mem(&w, &repo, &["log", "--json"]));
    validate("handoff.json", &mem(&w, &repo, &["handoff", "--json"]));
    validate(
        "search.json",
        &mem(&w, &repo, &["search", "redis", "--json"]),
    );
    validate(
        "precompact.json",
        &mem(&w, &repo, &["precompact", "--json"]),
    );
    validate("reindex.json", &mem(&w, &repo, &["reindex", "--json"]));
    validate("snapshot.json", &mem(&w, &repo, &["snapshot", "--json"]));
    validate("prune.json", &mem(&w, &repo, &["prune", "--json"]));
    validate("doctor.json", &mem(&w, &repo, &["doctor", "--json"]));

    let written = validate(
        "written.json",
        &mem(&w, &repo, &["save", "another fact", "--json"]),
    );
    validate(
        "show.json",
        &mem(
            &w,
            &repo,
            &["show", written["short_id"].as_str().unwrap(), "--json"],
        ),
    );

    let asked = validate(
        "ask.json",
        &mem_env(
            &w,
            &repo,
            &[
                "ask",
                "deploy on friday?",
                "--options",
                "yes,no",
                "--recommend",
                "no",
                "--json",
            ],
            &quiet,
        ),
    );
    let question = asked["short_id"].as_str().unwrap().to_string();
    validate(
        "questions.json",
        &mem(&w, &repo, &["questions", "--pending", "--json"]),
    );
    validate(
        "written.json",
        &mem_env(&w, &repo, &["answer", &question, "no", "--json"], &quiet),
    );
    validate(
        "questions-wait.json",
        &mem_env(
            &w,
            &repo,
            &[
                "questions",
                "--wait",
                &question,
                "--timeout",
                "5s",
                "--json",
            ],
            &quiet,
        ),
    );
}

#[test]
fn the_maintenance_verbs_match_theirs_too() {
    // Pruning and syncing both need a world arranged around them, so they get
    // their own test rather than a shared one that is half setup.
    let w = World::new("json-maint");
    let cwd = w.plain_dir("cwd");
    w.project(P, "thing");
    let store = w.store();
    let mut old = item(Kind::Log, "an ancient log line", "body");
    let long_ago =
        jiff::Timestamp::from_second(jiff::Timestamp::now().as_second() - 200 * 86_400).unwrap();
    old.meta.created = long_ago;
    old.meta.modified = long_ago;
    put(&store, Some(P), &old);

    let candidates = validate("prune.json", &mem(&w, &cwd, &["prune", "--json"]));
    let short = candidates["candidates"][0]["short_id"]
        .as_str()
        .expect("a stale log is a candidate")
        .to_string();
    let applied = validate(
        "prune-apply.json",
        &mem(&w, &cwd, &["prune", "--apply", &short, "--json"]),
    );
    assert_eq!(applied["archived"][0], serde_json::json!(short));

    let out = mem(&w, &cwd, &["sync", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let synced = validate("sync.json", &out);
    assert_eq!(synced["sync"], serde_json::json!("not performed"));
}

#[test]
fn the_hook_envelopes_match_the_shapes_the_runtime_validates() {
    let w = World::new("json-hooks");
    w.project(P, "thing");
    put(
        &w.store(),
        Some(P),
        &item(Kind::Handoff, "stopped mid-migration", "next: run it"),
    );
    let cwd = w.plain_dir("cwd");

    let hook = [
        "context",
        "thing",
        "--brief",
        "--hook-json",
        "--session-id",
        "s1",
    ];
    // The first batch only records the brief; a changed one is emitted.
    mem(&w, &cwd, &hook);
    put(
        &w.store(),
        Some(P),
        &item(Kind::Handoff, "migration landed", "next: tag it"),
    );
    validate("hook-post-tool-batch.json", &mem(&w, &cwd, &hook));
}

#[test]
fn an_empty_filtered_read_still_answers_with_a_document() {
    // Exit 1, and an empty array on stdout — the caller for whom empty
    // is a fine answer tests the array, not the code.
    let w = World::new("json-empty");
    let repo = w.repo("thing", None);
    assert_eq!(code(&mem(&w, &repo, &["save", "a fact"])), 0);

    for (schema, args, key) in [
        (
            "search.json",
            vec!["search", "nothingmatchesthis", "--json"],
            "hits",
        ),
        (
            "log.json",
            vec!["log", "--kind", "ruling", "--type", "no-verifier", "--json"],
            "items",
        ),
        (
            "questions.json",
            vec!["questions", "--pending", "--json"],
            "questions",
        ),
    ] {
        let out = mem(&w, &repo, &args);
        assert_eq!(code(&out), 1, "{args:?} matched nothing, so exit 1");
        let value = validate(schema, &out);
        assert_eq!(
            value[key],
            serde_json::json!([]),
            "{args:?} must still print its array"
        );
    }

    // A read that resolves nothing at all prints nothing: there is no half
    // document to parse.
    let out = mem(&w, &repo, &["show", "ZZZZZZZZ", "--json"]);
    assert_eq!(code(&out), 1);
    assert!(out.stdout.is_empty());
    let out = mem(&w, &repo, &["project", "current", "--json"]);
    assert_eq!(code(&out), 0, "this checkout was registered by the save");
    assert!(!out.stdout.is_empty());
}

#[test]
fn projects_carry_the_summary_a_project_page_reads() {
    let (w, repo) = populated("json-contract-projects");
    let row = |w: &World| {
        let out = validate("projects.json", &mem(w, &repo, &["projects", "--json"]));
        out["projects"][0].clone()
    };

    // Nothing but the plan yet: every other field is null, zero or false.
    let p = row(&w);
    assert!(p.get("has_brief").is_none(), "{p}");
    assert_eq!(p.get("runner"), Some(&serde_json::Value::Null), "{p}");
    assert_eq!(p.get("paused"), Some(&serde_json::Value::Null), "{p}");
    assert!(p["roadmap_status"].is_null(), "{p}");
    assert!(p["milestone"].is_null(), "{p}");
    assert_eq!(p["milestones_done"], 0);
    assert_eq!(p["milestones_total"], 0);
    assert_eq!(p["plan_slug"], "migrate");
    assert_eq!(p["plan_ticked"], 0);
    assert_eq!(p["plan_total"], 1);
    assert!(p["last_activity"].as_str().unwrap().ends_with('Z'), "{p}");
    assert_eq!(p["has_research"], false);
    assert_eq!(p["has_research_summary"], false);
    assert_eq!(p["has_spec"], false);

    let roadmap = w.dir.join("roadmap.md");
    std::fs::write(
        &roadmap,
        "# roadmap: thing\n\n- [ ] m1-auth Sign-in\n- [ ] m2-billing Billing\n",
    )
    .unwrap();
    let set = |args: &[&str]| assert_eq!(code(&mem(&w, &repo, args)), 0, "{args:?}");
    set(&["roadmap", "--set-file", roadmap.to_str().unwrap()]);
    set(&["roadmap", "--status", "draft"]);
    set(&["brief", "--set", "a shop that sells one thing"]);
    let id = mem::project::Registry::load(&w.store()).projects[0]
        .id
        .clone();
    let wiki = w.store().wiki_dir(&id);
    std::fs::create_dir_all(&wiki).unwrap();
    std::fs::write(wiki.join("research-competitors.md"), "# Competitors\n").unwrap();
    std::fs::write(wiki.join("spec.md"), "# Spec\n").unwrap();

    let p = row(&w);
    assert!(p.get("has_brief").is_none(), "{p}");
    assert_eq!(p["roadmap_status"], "draft");
    assert_eq!(p["milestone"], "m1-auth");
    assert_eq!(p["milestones_done"], 0);
    assert_eq!(p["milestones_total"], 2);
    assert_eq!(p["has_research"], true);
    assert_eq!(p["has_research_summary"], false);
    assert_eq!(p["has_spec"], true);

    set(&["roadmap", "--tick", "m1-auth"]);
    let p = row(&w);
    assert_eq!(p["milestone"], "m2-billing");
    assert_eq!(p["milestones_done"], 1);

    // The standing checks-next is unticked again once it lands, and the
    // roadmap keeps its status.
    set(&["roadmap", "--untick", "m1-auth"]);
    let p = row(&w);
    assert_eq!(p["milestone"], "m1-auth");
    assert_eq!(p["milestones_done"], 0);
    assert_eq!(p["roadmap_status"], "draft");
    set(&["roadmap", "--untick", "m1-auth"]);
    set(&["roadmap", "--tick", "m1-auth"]);

    // A pause is "<rfc3339 UTC> by <who>", stamped by mem, and unset clears it.
    let quiet = |args: &[&str]| {
        let out = mem_env(&w, &repo, args, &[("MEM_SYNC_CMD", "true")]);
        assert_eq!(code(&out), 0, "{args:?}");
    };
    quiet(&["project", "set", "paused", "saiful"]);
    let p = row(&w);
    let paused = p["paused"].as_str().unwrap_or_else(|| panic!("{p}"));
    let (stamp, who) = paused.split_once(" by ").unwrap_or_else(|| panic!("{p}"));
    assert_eq!(who, "saiful", "{p}");
    let b = stamp.as_bytes();
    assert!(
        b.len() > 11
            && b[..4].iter().all(u8::is_ascii_digit)
            && b[4] == b'-'
            && b[5..7].iter().all(u8::is_ascii_digit)
            && b[7] == b'-'
            && b[8..10].iter().all(u8::is_ascii_digit)
            && b[10] == b'T'
            && stamp.ends_with('Z'),
        "{p}"
    );
    quiet(&["project", "unset", "paused"]);
    let p = row(&w);
    assert_eq!(p.get("paused"), Some(&serde_json::Value::Null), "{p}");

    // No machine carries a project to the cloud any more: its Claude Project
    // does. The key still reads null, and unset still clears an old one.
    assert_eq!(p.get("cloud"), Some(&serde_json::Value::Null), "{p}");
    let out = mem_env(
        &w,
        &repo,
        &["project", "set", "cloud", "mac-mini-m2"],
        &[("MEM_SYNC_CMD", "true")],
    );
    assert_eq!(code(&out), 2, "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("the Claude Project carries every cloud run"),
        "{out:?}"
    );
    assert_eq!(row(&w).get("cloud"), Some(&serde_json::Value::Null));
    quiet(&["project", "unset", "cloud"]);
}

/// checks-next is a standing roadmap line that stays unticked. It counts as a
/// milestone only once its stored plan holds 5 behaviours.
#[test]
fn a_checks_next_that_is_not_full_is_no_milestone() {
    let (w, repo) = populated("json-contract-checks-next");
    let row = |w: &World| {
        let out = validate("projects.json", &mem(w, &repo, &["projects", "--json"]));
        out["projects"][0].clone()
    };
    let roadmap = |text: &str| {
        let path = w.dir.join("roadmap.md");
        std::fs::write(&path, text).unwrap();
        let out = mem(
            &w,
            &repo,
            &["roadmap", "--set-file", path.to_str().unwrap()],
        );
        assert_eq!(code(&out), 0, "{out:?}");
    };
    let id = mem::project::Registry::load(&w.store()).projects[0]
        .id
        .clone();
    let store_plan = |behaviours: usize| {
        let slot = w.store().plan_slot(&id, "checks-next");
        std::fs::create_dir_all(slot.parent().unwrap()).unwrap();
        let body: String = (1..=behaviours)
            .map(|n| format!("### {n}. 2026-12-14: a plan named values\n\ntext\n\n"))
            .collect();
        std::fs::write(slot, format!("# plan: checks-next\n\n{body}")).unwrap();
    };
    let done_two = "# roadmap: r\n\n- [x] a\n- [x] b\n- [ ] checks-next holds Checks\n";

    roadmap(done_two);
    let p = row(&w);
    assert_eq!(p["milestones_done"], 2, "no plan: {p}");
    assert_eq!(p["milestones_total"], 2, "no plan: {p}");

    store_plan(1);
    let p = row(&w);
    assert_eq!(p["milestones_done"], 2, "{p}");
    assert_eq!(p["milestones_total"], 2, "{p}");
    assert!(p["milestone"].is_null(), "{p}");

    store_plan(5);
    let p = row(&w);
    assert_eq!(p["milestones_done"], 2, "{p}");
    assert_eq!(p["milestones_total"], 3, "{p}");
    assert_eq!(p["milestone"], "checks-next", "{p}");

    store_plan(1);
    roadmap("# roadmap: r\n\n- [ ] k2 Next\n- [ ] checks-next holds Checks\n");
    let p = row(&w);
    assert_eq!(p["milestones_total"], 1, "{p}");
    assert_eq!(p["milestone"], "k2", "{p}");
}

/// A full checks-next runs first, so it is the milestone even with other
/// open lines before it; a short one is left out and the first open line wins.
#[test]
fn a_full_checks_next_is_the_milestone_before_other_open_lines() {
    let (w, repo) = populated("json-contract-checks-next-first");
    let row = |w: &World| {
        let out = validate("projects.json", &mem(w, &repo, &["projects", "--json"]));
        out["projects"][0].clone()
    };
    let path = w.dir.join("roadmap.md");
    std::fs::write(
        &path,
        "# roadmap: r\n\n- [x] a done\n- [ ] k2 Next\n- [ ] checks-next holds Checks\n",
    )
    .unwrap();
    let out = mem(
        &w,
        &repo,
        &["roadmap", "--set-file", path.to_str().unwrap()],
    );
    assert_eq!(code(&out), 0, "{out:?}");
    let id = mem::project::Registry::load(&w.store()).projects[0]
        .id
        .clone();
    let store_plan = |behaviours: usize| {
        let slot = w.store().plan_slot(&id, "checks-next");
        std::fs::create_dir_all(slot.parent().unwrap()).unwrap();
        let body: String = (1..=behaviours)
            .map(|n| format!("### {n}. 2026-12-14: a plan named values\n\ntext\n\n"))
            .collect();
        std::fs::write(slot, format!("# plan: checks-next\n\n{body}")).unwrap();
    };

    store_plan(5);
    let p = row(&w);
    assert_eq!(p["milestone"], "checks-next", "{p}");
    assert_eq!(p["milestones_done"], 1, "{p}");
    assert_eq!(p["milestones_total"], 3, "{p}");

    store_plan(1);
    let p = row(&w);
    assert_eq!(p["milestone"], "k2", "{p}");
    assert_eq!(p["milestones_total"], 2, "{p}");

    // A runner on another open line is mid-milestone: checks-next waits
    // behind it, so the hub matches that runner and reads it alive. A
    // runner on a ticked line is a predecessor idling.
    store_plan(5);
    let set = |args: &[&str]| assert_eq!(code(&mem(&w, &repo, args)), 0, "{args:?}");
    set(&[
        "project",
        "set",
        "runner",
        "mini",
        "thing-k2",
        "--milestone",
        "k2",
    ]);
    let p = row(&w);
    assert_eq!(p["milestone"], "k2", "{p}");
    set(&[
        "project",
        "set",
        "runner",
        "mini",
        "thing-a",
        "--milestone",
        "a",
    ]);
    let p = row(&w);
    assert_eq!(p["milestone"], "checks-next", "{p}");
}

#[test]
fn an_indented_checkbox_is_no_milestone_but_still_a_plan_task() {
    let (w, repo) = populated("json-contract-indented");
    let row = |w: &World| {
        let out = validate("projects.json", &mem(w, &repo, &["projects", "--json"]));
        out["projects"][0].clone()
    };
    let file = |name: &str, text: &str| {
        let path = w.dir.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    };
    let set = |args: &[&str]| assert_eq!(code(&mem(&w, &repo, args)), 0, "{args:?}");
    let roadmap = file(
        "roadmap.md",
        "# roadmap: r\n\n- [x] a\n  - [ ] x\n- [ ] b\n",
    );
    set(&["roadmap", "--set-file", &roadmap]);
    let plan = file("plan.md", "# plan: b\n\n- [ ] t1 One\n  - [ ] t2 Two\n");
    set(&["plan", "--set-file", &plan]);
    set(&["plan", "--tick", "t2"]);

    let p = row(&w);
    assert_eq!(p["milestone"], "b");
    assert_eq!(p["milestones_done"], 1);
    assert_eq!(p["milestones_total"], 2);
    assert_eq!(p["plan_total"], 2);
    assert_eq!(p["plan_ticked"], 1);
}

#[test]
fn every_schema_is_covered_by_this_test() {
    // A schema nobody validates is a document, not a contract.
    let mut files: BTreeSet<String> = std::fs::read_dir(schema_dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".json"))
        .collect();
    let source =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file!())).unwrap();
    // item.json is reached through $ref from the verbs that carry rows.
    files.remove("item.json");
    let missing: Vec<&String> = files
        .iter()
        .filter(|name| !source.contains(&format!("\"{name}\"")))
        .collect();
    assert!(missing.is_empty(), "never validated: {missing:?}");
    assert!(
        source.contains("item.json"),
        "item.json must stay reachable"
    );
}

/// The hub page on Cloudflare lists projects from the store, through
/// hubweb's memview, not through mem: a key mem's listing gains and memview
/// lacks breaks the page there (`cloud` on 2026-11-01, `cloud_write_at` on
/// 2026-11-15), which only the slow tests/t144-memview.sh caught. Every key
/// the projects schema requires is named in memview.
#[test]
fn every_project_key_mem_lists_is_one_memview_lists_too() {
    let schema = load("projects.json");
    let required = schema["properties"]["projects"]["items"]["required"]
        .as_array()
        .expect("the project row's required keys");
    let memview = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hubweb/src/memview.rs");
    let memview = std::fs::read_to_string(&memview).unwrap();
    let missing: Vec<&str> = required
        .iter()
        .filter_map(Value::as_str)
        .filter(|key| !memview.contains(&format!("\"{key}\"")))
        .collect();
    assert!(missing.is_empty(), "memview never names {missing:?}");
}

/// The keys of each object memview.rs writes with a `machine`, a project's
/// `runner` and a row of its `runners`, the first of them the shorter.
fn memview_runner_keys() -> Vec<BTreeSet<String>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hubweb/src/memview.rs");
    let source = std::fs::read_to_string(path).unwrap();
    let mut found: Vec<BTreeSet<String>> = source
        .split("json!({")
        .skip(1)
        .map(|rest| {
            let mut open = 1;
            let end = rest.find(|c: char| {
                open += i32::from(c == '{') - i32::from(c == '}');
                open == 0
            });
            &rest[..end.unwrap()]
        })
        .filter(|object| object.contains("\"machine\":"))
        .map(|object| {
            object
                .lines()
                .filter_map(|line| line.trim().strip_prefix('"')?.split_once("\":"))
                .map(|(key, _)| key.to_string())
                .collect()
        })
        .collect();
    found.sort_by_key(BTreeSet::len);
    found
}

/// The same gap one level down: `runners` rows gained three keys that
/// memview did not, and only t144 said so, at the end of a 33 minute suite.
/// The rows are mem's own, held to the schema on the way.
#[test]
fn every_key_of_a_runner_is_one_memview_gives_too() {
    let (w, repo) = populated("json-contract-runner");
    let set = |args: &[&str]| {
        let out = mem_env(&w, &repo, args, &[("MEM_SYNC_CMD", "true")]);
        assert_eq!(code(&out), 0, "{args:?}: {out:?}");
    };
    let row = || {
        let out = validate("projects.json", &mem(&w, &repo, &["projects", "--json"]));
        out["projects"][0].clone()
    };
    let keys = |object: &Value| -> BTreeSet<String> {
        let object = object.as_object().unwrap_or_else(|| panic!("{object}"));
        object.keys().cloned().collect()
    };
    set(&["project", "set", "runner", "mini", "thing-1"]);
    let runner = keys(&row()["runner"]);
    set(&["project", "set", "parallel", "on"]);
    set(&[
        "project",
        "set",
        "runner",
        "mini",
        "thing-2",
        "--milestone",
        "m1-auth",
    ]);
    let runners = keys(&row()["runners"][0]);
    assert_eq!(memview_runner_keys(), [runner, runners]);
}
