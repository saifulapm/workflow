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

#[test]
fn a_start_runs_mem_context_alone_after_one_sync_or_two() {
    let w = Scratch::new("kit-sync");
    let context = json!([{"hooks": [{"type": "command", "command": "mem context || true"}]}]);
    w.put("home/.claude/CLAUDE.md", "# rules\n");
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
    let sync = || {
        let out = Command::new("bash")
            .arg(w.at("cloud/sync.sh"))
            .env("HOME", w.at("home"))
            .env("SKILLS_SRC", w.at("skills"))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        w.read("cloud/settings-hooks.json")
    };
    let first = sync();
    let hooks: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(hooks["SessionStart"], context, "{hooks}");
    assert_eq!(sync(), first);

    let shipped = std::fs::read_to_string(kit().join("settings-hooks.json")).unwrap();
    let shipped: Value = serde_json::from_str(&shipped).unwrap();
    assert_eq!(shipped["SessionStart"], context, "{shipped}");
}
