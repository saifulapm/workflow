//! `cloud/sync.sh`, run on a copy of the cloud kit with a scratch home. A
//! Project's thread runs none of the kit's hooks (#00WSF3X3), so a session's
//! start gets the device's own entry and no line that says the hooks ran.

#[path = "../src/scratch.rs"]
mod scratch;

use std::path::Path;
use std::process::Command;

use scratch::Scratch;
use serde_json::{Value, json};

fn kit() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../cloud")
}

/// A copy of the kit under `w` with a home whose global rules are `rules`.
fn kit_for(w: &Scratch, rules: &str, context: &Value) {
    w.put("home/.claude/CLAUDE.md", rules);
    w.put("home/.config/git/ignore", "*.log\n");
    w.put(
        "home/.claude/settings.json",
        &json!({"hooks": {"SessionStart": context, "Stop": []}}).to_string(),
    );
    for name in ["frontend-design", "pnpm", "vite", "vitest"] {
        w.put(&format!("skills/{name}/SKILL.md"), "# skill\n");
    }
    w.put(
        "cloud/sync.sh",
        &std::fs::read_to_string(kit().join("sync.sh")).unwrap(),
    );
}

/// Runs the kit's sync and gives back the file of the kit it wrote.
fn sync(w: &Scratch, file: &str) -> String {
    let out = Command::new("bash")
        .arg(w.at("cloud/sync.sh"))
        .env("HOME", w.at("home"))
        .env("SKILLS_SRC", w.at("skills"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    w.read(file)
}

/// A thread runs no guard, so the lines on what it refuses only take
/// attention from the rules that hold there.
#[test]
fn the_rules_a_thread_gets_leave_out_what_the_guard_refuses() {
    let before = "# rules\n\n- Write little code.\n\n";
    let guard = "## Shell calls `workflow guard` refuses (use the form after the arrow)\n\n\
                 - `pkill -f` matches its own shell → the pid you started.\n\
                 ### In a worktree\n\
                 - pnpm → the tool by path.\n\n";
    let after = "## Shell style\n\n- `workflow guard` is a program.\n\n# More\n\n- Ask first.\n";
    let context = json!([]);
    for (rules, expected) in [
        (
            format!("{before}{guard}{after}"),
            format!("{before}{after}"),
        ),
        (
            format!("{before}{guard}# More\n"),
            format!("{before}# More\n"),
        ),
        (format!("{before}{guard}"), before.to_string()),
        (format!("{before}{after}"), format!("{before}{after}")),
        // No newline at the end, and none added.
        (
            "# rules\n\n- Ask first.".into(),
            "# rules\n\n- Ask first.".into(),
        ),
    ] {
        let w = Scratch::new("kit-sync-rules");
        kit_for(&w, &rules, &context);
        assert_eq!(sync(&w, "cloud/rules.md"), expected, "from {rules}");
    }
}

#[test]
fn a_start_runs_mem_context_alone_after_one_sync_or_two() {
    let w = Scratch::new("kit-sync");
    let context = json!([{"hooks": [{"type": "command", "command": "mem context || true"}]}]);
    kit_for(&w, "# rules\n", &context);
    let first = sync(&w, "cloud/settings-hooks.json");
    let hooks: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(hooks["SessionStart"], context, "{hooks}");
    assert_eq!(sync(&w, "cloud/settings-hooks.json"), first);

    let shipped = std::fs::read_to_string(kit().join("settings-hooks.json")).unwrap();
    let shipped: Value = serde_json::from_str(&shipped).unwrap();
    assert_eq!(shipped["SessionStart"], context, "{shipped}");
}
