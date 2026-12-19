//! `workflow worktree create`, the WorktreeCreate hook, through the real
//! binary. `fixtures/worktree-create.json` is the input a real
//! `isolation: worktree` spawn handed the hook (Claude Code 2.1.316), its
//! ids and folders scrubbed: `name` is `agent-` and the Agent tool's id.

#[path = "../src/scratch.rs"]
mod scratch;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use scratch::Scratch;
use serde_json::Value;

const NAME: &str = "agent-a248710c831042813";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null"])
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository at `rel` with one commit on main.
fn repo(w: &Scratch, rel: &str) -> PathBuf {
    let dir = w.mkdir(rel);
    git(&dir, &["init", "-q", "-b", "main"]);
    w.put(&format!("{rel}/a.txt"), "a\n");
    git(&dir, &["add", "a.txt"]);
    git(&dir, &["commit", "-qm", "First file"]);
    dir.canonicalize().unwrap()
}

fn hook(action: &str, input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["worktree", action])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn create(cwd: &Path) -> Output {
    let mut input: Value =
        serde_json::from_str(include_str!("fixtures/worktree-create.json")).unwrap();
    input["cwd"] = cwd.to_str().unwrap().into();
    hook("create", &input.to_string())
}

/// The last non-empty line of stdout, which Claude Code reads as the path.
fn printed(out: &Output) -> PathBuf {
    let text = String::from_utf8_lossy(&out.stdout);
    PathBuf::from(text.lines().rev().find(|l| !l.trim().is_empty()).unwrap())
}

#[test]
fn a_new_worktree_branches_from_head_where_orchestrate_looks() {
    let w = Scratch::new("wt-create");
    let main = repo(&w, "repo");
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert_eq!(dir, main.join(".claude/worktrees").join(NAME));
    assert_eq!(
        git(&dir, &["branch", "--show-current"]),
        format!("worktree-{NAME}")
    );
    assert_eq!(
        git(&dir, &["rev-parse", "HEAD"]),
        git(&main, &["rev-parse", "HEAD"])
    );
}

#[test]
fn a_session_in_another_apps_worktree_branches_from_that_checkout() {
    let w = Scratch::new("wt-create-app");
    let main = repo(&w, "repo");
    let app = w.at("app");
    git(
        &main,
        &["worktree", "add", "-q", "-b", "app", app.to_str().unwrap()],
    );
    w.put("app/b.txt", "b\n");
    git(&app, &["add", "b.txt"]);
    git(&app, &["commit", "-qm", "Second file"]);

    let out = create(&app);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert_eq!(dir, main.join(".claude/worktrees").join(NAME));
    assert_eq!(
        git(&dir, &["rev-parse", "HEAD"]),
        git(&app, &["rev-parse", "HEAD"])
    );
}

#[test]
fn a_failed_git_worktree_add_fails_with_gits_message_and_no_folder() {
    let w = Scratch::new("wt-create-fail");
    let main = repo(&w, "repo");
    git(&main, &["branch", &format!("worktree-{NAME}")]);
    let out = create(&main);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("already exists"), "{err}");
    assert!(!main.join(".claude/worktrees").join(NAME).exists());
    assert!(
        has_branch(&main, &format!("worktree-{NAME}")),
        "a branch it found stays"
    );
}

#[test]
fn a_failed_add_takes_back_the_branch_it_made() {
    let w = Scratch::new("wt-create-stray");
    let main = repo(&w, "repo");
    w.put(&format!("repo/.claude/worktrees/{NAME}/stray.txt"), "x\n");
    let out = create(&main);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert!(!has_branch(&main, &format!("worktree-{NAME}")));
}

/// A pnpm monorepo's trunk checkout with its installs: the root
/// node_modules holds the store, and each workspace package's own
/// node_modules links its siblings by relative links, as pnpm makes them.
fn pnpm_repo(w: &Scratch, rel: &str) -> PathBuf {
    let dir = repo(w, rel);
    w.put(&format!("{rel}/.gitignore"), "node_modules\nvendor\n");
    w.put(&format!("{rel}/package.json"), "{}\n");
    w.put(&format!("{rel}/apps/web/package.json"), "{}\n");
    w.put(&format!("{rel}/packages/ui/package.json"), "{}\n");
    w.put(&format!("{rel}/packages/ui/index.js"), "export {}\n");
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "Workspace"]);
    w.put(&format!("{rel}/node_modules/.pnpm/react/index.js"), "\n");
    w.put(&format!("{rel}/packages/ui/node_modules/.bin/tool"), "\n");
    w.mkdir(&format!("{rel}/apps/web/node_modules/@scope"));
    std::os::unix::fs::symlink(
        "../../../../packages/ui",
        dir.join("apps/web/node_modules/@scope/ui"),
    )
    .unwrap();
    dir
}

/// palmshop m19: four implementer worktrees came up with the engine
/// submodule empty, so its tests and tsc could not run there. A submodule
/// the trunk has checked out comes up checked out, cloned from the trunk's
/// own copy, so no network or login is asked for; one the trunk left empty
/// stays empty.
#[test]
fn the_submodules_the_trunk_checked_out_come_up_checked_out() {
    let w = Scratch::new("wt-submodule");
    let engine = repo(&w, "engine");
    let docs = repo(&w, "docs");
    let main = repo(&w, "repo");
    for (url, path) in [(&engine, "lib/engine"), (&docs, "lib/docs")] {
        git(
            &main,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                url.to_str().unwrap(),
                path,
            ],
        );
    }
    git(&main, &["commit", "-qm", "Add the engine and the docs"]);
    git(&main, &["submodule", "deinit", "-q", "lib/docs"]);
    // The engine's own origin is gone: only the trunk's copy can serve it.
    std::fs::rename(&engine, w.path().join("engine-gone")).unwrap();

    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert!(dir.join("lib/engine/a.txt").is_file(), "{out:?}");
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert!(!dir.join("lib/docs/a.txt").exists());
    // The trunk's own record of where the engine comes from is untouched.
    assert!(git(&main, &["config", "submodule.lib/engine.url"]).ends_with("/engine"));
}

#[test]
fn the_root_node_modules_links_the_trunks_and_nested_ones_are_copied() {
    let w = Scratch::new("wt-pnpm");
    let main = pnpm_repo(&w, "repo");
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);

    assert_eq!(
        std::fs::read_link(dir.join("node_modules")).unwrap(),
        main.join("node_modules")
    );
    for nested in ["apps/web/node_modules", "packages/ui/node_modules"] {
        let meta = std::fs::symlink_metadata(dir.join(nested)).unwrap();
        assert!(meta.is_dir(), "{nested} is a real folder");
    }
    assert!(dir.join("packages/ui/node_modules/.bin/tool").exists());
    assert_eq!(
        dir.join("apps/web/node_modules/@scope/ui")
            .canonicalize()
            .unwrap(),
        dir.join("packages/ui")
    );
}

#[test]
fn a_session_in_another_apps_worktree_links_that_checkouts_node_modules() {
    let w = Scratch::new("wt-pnpm-app");
    let main = pnpm_repo(&w, "repo");
    let app = w.at("app");
    git(
        &main,
        &["worktree", "add", "-q", "-b", "app", app.to_str().unwrap()],
    );
    w.put("app/node_modules/.pnpm/react/index.js", "\n");
    let out = create(&app);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        std::fs::read_link(printed(&out).join("node_modules")).unwrap(),
        app.join("node_modules")
    );
}

#[test]
fn vendor_is_a_real_folder() {
    let w = Scratch::new("wt-composer");
    let main = repo(&w, "repo");
    w.put("repo/.gitignore", "vendor\n");
    w.put("repo/composer.json", "{}\n");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "Composer"]);
    w.put("repo/vendor/autoload.php", "<?php\n");
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert!(
        std::fs::symlink_metadata(dir.join("vendor"))
            .unwrap()
            .is_dir()
    );
    assert!(dir.join("vendor/autoload.php").exists());
}

#[test]
fn a_repo_with_no_installs_gets_none() {
    let w = Scratch::new("wt-bare");
    let main = repo(&w, "repo");
    w.put("repo/package.json", "{}\n");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "Package"]);
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let dir = printed(&out);
    assert!(std::fs::symlink_metadata(dir.join("node_modules")).is_err());
    assert!(std::fs::symlink_metadata(dir.join("vendor")).is_err());
}

#[test]
fn generated_types_come_with_the_trunks_bytes() {
    let w = Scratch::new("wt-types");
    let main = pnpm_repo(&w, "repo");
    w.put("repo/apps/admin/package.json", "{}\n");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "Admin"]);
    w.put("repo/apps/web/.react-router/types/+routes.ts", "routes\n");
    w.put("repo/apps/web/worker-configuration.d.ts", "worker\n");
    w.put("repo/apps/admin/.cloudflare/types/env.d.ts", "env\n");
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    let read = |rel: &str| std::fs::read_to_string(dir.join(rel)).unwrap();
    assert_eq!(read("apps/web/.react-router/types/+routes.ts"), "routes\n");
    assert_eq!(read("apps/web/worker-configuration.d.ts"), "worker\n");
    assert_eq!(read("apps/admin/.cloudflare/types/env.d.ts"), "env\n");
}

#[test]
fn a_tracked_file_of_the_same_name_is_never_overwritten() {
    let w = Scratch::new("wt-types-tracked");
    let main = repo(&w, "repo");
    w.put("repo/package.json", "{}\n");
    w.put("repo/worker-configuration.d.ts", "tracked\n");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "Worker types"]);
    w.put("repo/worker-configuration.d.ts", "regenerated\n");
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert_eq!(
        std::fs::read_to_string(dir.join("worker-configuration.d.ts")).unwrap(),
        "tracked\n"
    );
}

/// A trunk whose ignored files sit beside tracked ones in `apps/api/src/media`
/// and at the root, plus a wholly ignored `data/target` folder.
fn ignored_repo(w: &Scratch) -> PathBuf {
    let main = pnpm_repo(w, "repo");
    w.put(
        "repo/.gitignore",
        "node_modules\nvendor\n*.wasm\n.dev.vars\ndata/target/\n*.bin\n",
    );
    w.put("repo/apps/api/src/media/a.ts", "export {}\n");
    w.put("repo/data/keep.txt", "k\n");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "Media"]);
    main
}

#[test]
fn an_ignored_file_beside_a_tracked_one_comes_with_the_trunks_bytes() {
    let w = Scratch::new("wt-ignored");
    let main = ignored_repo(&w);
    let wasm: &[u8] = &[0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 0xff];
    std::fs::write(main.join("apps/api/src/media/codec.wasm"), wasm).unwrap();
    w.put("repo/.dev.vars", "KEY=1\n");
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert_eq!(
        std::fs::read(dir.join("apps/api/src/media/codec.wasm")).unwrap(),
        wasm
    );
    assert_eq!(
        std::fs::read_link(dir.join("node_modules")).unwrap(),
        main.join("node_modules")
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(".dev.vars")).unwrap(),
        "KEY=1\n"
    );
    for other in ["apps/api", "apps/api/src", "apps/api/src/media", "apps/web"] {
        assert!(!dir.join(other).join(".dev.vars").exists(), "{other}");
    }
}

#[test]
fn a_wholly_ignored_folder_is_left_out() {
    let w = Scratch::new("wt-ignored-folder");
    let main = ignored_repo(&w);
    w.put("repo/data/target/x.bin", "x\n");
    // `apps` holds tracked folders, but no tracked file of its own.
    w.put("repo/apps/stray.bin", "x\n");
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert!(!dir.join("data/target").exists());
    assert!(!dir.join("apps/stray.bin").exists());
}

#[test]
fn an_ignored_file_of_21_mb_is_left_out_and_named_on_stderr() {
    let w = Scratch::new("wt-ignored-big");
    let main = ignored_repo(&w);
    std::fs::write(main.join("data/big.bin"), vec![0u8; 21 * 1024 * 1024]).unwrap();
    let out = create(&main);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    assert!(!dir.join("data/big.bin").exists());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("data/big.bin"), "{err}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 1);
}

fn remove(dir: &Path) -> Output {
    let input = serde_json::json!({
        "hook_event_name": "WorktreeRemove",
        "cwd": dir,
        "worktree_path": dir,
    });
    hook("remove", &input.to_string())
}

fn has_branch(repo: &Path, name: &str) -> bool {
    !git(repo, &["branch", "--list", name]).is_empty()
}

#[test]
fn a_worktree_holding_no_work_goes_with_its_branch_and_the_trunk_keeps_its_installs() {
    let w = Scratch::new("wt-remove");
    let main = pnpm_repo(&w, "repo");
    let dir = printed(&create(&main));
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(!dir.exists());
    assert!(!has_branch(&main, &format!("worktree-{NAME}")));
    assert!(main.join("node_modules/.pnpm/react/index.js").exists());
}

#[test]
fn a_worktree_with_uncommitted_work_stays_and_says_so() {
    for (tag, rel, text) in [
        ("untracked", "new.txt", "wip\n"),
        ("modified", "a.txt", "changed\n"),
    ] {
        let w = Scratch::new(&format!("wt-remove-{tag}"));
        let main = repo(&w, "repo");
        let dir = printed(&create(&main));
        std::fs::write(dir.join(rel), text).unwrap();
        let out = remove(&dir);
        assert_ne!(out.status.code(), Some(0), "{tag}: {out:?}");
        assert!(dir.join(rel).exists(), "{tag}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("kept") && err.contains(&*dir.to_string_lossy()),
            "{tag}: {err}"
        );
        assert!(has_branch(&main, &format!("worktree-{NAME}")), "{tag}");
    }
}

/// A trunk with the submodule lib/engine checked out.
fn engine_repo(w: &Scratch) -> PathBuf {
    let engine = repo(w, "engine");
    let main = repo(w, "repo");
    git(
        &main,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            engine.to_str().unwrap(),
            "lib/engine",
        ],
    );
    git(&main, &["commit", "-qm", "Add the engine"]);
    main
}

/// git removes a worktree holding a submodule only when forced: one with no
/// work in it, its submodule's included, goes; one whose submodule holds
/// work stays.
#[test]
fn a_worktree_with_a_submodule_goes_unless_the_submodule_holds_work() {
    let w = Scratch::new("wt-remove-submodule");
    let main = engine_repo(&w);
    let dir = printed(&create(&main));
    assert!(dir.join("lib/engine/a.txt").is_file());
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(!dir.exists());
    assert!(!has_branch(&main, &format!("worktree-{NAME}")));

    let dir = printed(&create(&main));
    std::fs::write(dir.join("lib/engine/wip.txt"), "wip\n").unwrap();
    let out = remove(&dir);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert!(dir.join("lib/engine/wip.txt").exists());
    assert!(has_branch(&main, &format!("worktree-{NAME}")));
}

#[test]
fn a_branch_with_commits_no_other_branch_has_stays_and_says_so() {
    let w = Scratch::new("wt-remove-commit");
    let main = repo(&w, "repo");
    let dir = printed(&create(&main));
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(&dir, &["add", "b.txt"]);
    git(&dir, &["commit", "-qm", "Second file"]);
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(!dir.exists());
    let branch = format!("worktree-{NAME}");
    assert!(has_branch(&main, &branch));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(&branch), "{err}");
}

/// An app worktree on its own branch, 3 commits ahead of main.
fn app_ahead(w: &Scratch, main: &Path) -> PathBuf {
    let app = w.at("app");
    git(
        main,
        &["worktree", "add", "-q", "-b", "app", app.to_str().unwrap()],
    );
    for file in ["b.txt", "c.txt", "d.txt"] {
        w.put(&format!("app/{file}"), "x\n");
        git(&app, &["add", file]);
        git(&app, &["commit", "-qm", &format!("Add {file}")]);
    }
    app
}

#[test]
fn a_branch_cut_from_an_app_ahead_of_main_with_no_commit_of_its_own_goes() {
    let w = Scratch::new("wt-remove-app");
    let main = repo(&w, "repo");
    let app = app_ahead(&w, &main);
    let dir = printed(&create(&app));
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(!dir.exists());
    assert!(!has_branch(&main, &format!("worktree-{NAME}")));
}

#[test]
fn a_branch_cut_from_an_app_with_a_commit_of_its_own_stays_and_says_so() {
    let w = Scratch::new("wt-remove-app-commit");
    let main = repo(&w, "repo");
    let app = app_ahead(&w, &main);
    let dir = printed(&create(&app));
    std::fs::write(dir.join("e.txt"), "e\n").unwrap();
    git(&dir, &["add", "e.txt"]);
    git(&dir, &["commit", "-qm", "Add e.txt"]);
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let branch = format!("worktree-{NAME}");
    assert!(has_branch(&main, &branch));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("kept the branch") && err.contains(&branch),
        "{err}"
    );
}

#[test]
fn a_branch_rebased_onto_a_newer_trunk_with_no_commit_of_its_own_goes() {
    let w = Scratch::new("wt-remove-rebased");
    let main = repo(&w, "repo");
    let dir = printed(&create(&main));
    w.put("repo/b.txt", "b\n");
    git(&main, &["add", "b.txt"]);
    git(&main, &["commit", "-qm", "Second file"]);
    git(&dir, &["rebase", "-q", "main"]);
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(!has_branch(&main, &format!("worktree-{NAME}")));
}

/// An amend with no commit of its own still writes a new commit, which no
/// other branch has, so the branch stays (#0EA9WRXV).
#[test]
fn a_branch_amended_with_no_commit_of_its_own_stays() {
    let w = Scratch::new("wt-remove-amended");
    let main = repo(&w, "repo");
    let dir = printed(&create(&main));
    git(&dir, &["commit", "-q", "--amend", "-m", "Reworded"]);
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(has_branch(&main, &format!("worktree-{NAME}")));
}

/// The command of the cloud kit's one entry for a worktree hook event.
fn entry(event: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cloud/settings-hooks.json");
    let hooks: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let entries = hooks[event].as_array().expect("an entry list");
    assert_eq!(entries.len(), 1, "{hooks}");
    entries[0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The entry run by sh in `cwd`, with `bin` first on a PATH that has no
/// workflow of its own.
fn run_entry(event: &str, bin: &Path, cwd: &Path, input: &str) -> Output {
    let mut child = Command::new("/bin/sh")
        .args(["-c", &entry(event)])
        .current_dir(cwd)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn the_hook_entries_make_and_remove_a_worktree_with_any_workflow() {
    assert!(
        !Path::new("/usr/bin/workflow").exists() && !Path::new("/bin/workflow").exists(),
        "the test's PATH must hold no workflow"
    );
    let w = Scratch::new("wt-entry");
    let real = w.mkdir("real");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_workflow"), real.join("workflow")).unwrap();
    let missing = w.mkdir("missing");
    // A workflow from before the worktree command: clap refuses it, exit 2.
    let old = w.mkdir("old");
    w.script(
        "old/workflow",
        "echo \"error: unrecognized subcommand '$1'\" >&2; exit 2",
    );
    for (tag, bin) in [("real", &real), ("missing", &missing), ("old", &old)] {
        let main = pnpm_repo(&w, &format!("{tag}-repo"));
        let mut input: Value =
            serde_json::from_str(include_str!("fixtures/worktree-create.json")).unwrap();
        input["cwd"] = main.to_str().unwrap().into();
        let out = run_entry("WorktreeCreate", bin, &main, &input.to_string());
        assert_eq!(out.status.code(), Some(0), "{tag}: {out:?}");
        let dir = printed(&out);
        assert_eq!(dir, main.join(".claude/worktrees").join(NAME), "{tag}");
        assert_eq!(
            git(&dir, &["branch", "--show-current"]),
            format!("worktree-{NAME}")
        );

        let input = serde_json::json!({
            "hook_event_name": "WorktreeRemove",
            "cwd": main,
            "worktree_path": dir,
        });
        let out = run_entry("WorktreeRemove", bin, &main, &input.to_string());
        assert_eq!(out.status.code(), Some(0), "{tag}: {out:?}");
        assert!(!dir.exists(), "{tag}");
    }
}

/// The Agent tool runs the kit's entry, whose fallback is a bare `git
/// worktree add`: an entry that misses the command still makes a worktree,
/// but with no codec.wasm, and ebdfy's workers tests do not load in it. The
/// folders and ignore lines here are ebdfy's.
#[test]
fn the_hook_entry_brings_each_ignored_build_file_the_trunk_has() {
    let w = Scratch::new("wt-entry-ignored");
    let bin = w.mkdir("bin");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_workflow"), bin.join("workflow")).unwrap();
    let main = repo(&w, "repo");
    w.put(
        "repo/.gitignore",
        "apps/api/src/media/codec.wasm\napps/api/.cloudflare/\napps/admin/.cloudflare/\n",
    );
    w.put("repo/apps/api/package.json", "{}\n");
    w.put("repo/apps/admin/package.json", "{}\n");
    w.put("repo/apps/api/src/media/codec.ts", "export {}\n");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "Two apps"]);
    let built = [
        "apps/api/src/media/codec.wasm",
        "apps/api/.cloudflare/types/index.d.ts",
        "apps/admin/.cloudflare/types/index.d.ts",
    ];
    for file in built {
        w.put(&format!("repo/{file}"), file);
    }
    let mut input: Value =
        serde_json::from_str(include_str!("fixtures/worktree-create.json")).unwrap();
    input["cwd"] = main.to_str().unwrap().into();
    let out = run_entry("WorktreeCreate", &bin, &main, &input.to_string());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let dir = printed(&out);
    for file in built {
        assert_eq!(
            std::fs::read_to_string(dir.join(file)).unwrap_or_default(),
            file,
            "{out:?}"
        );
    }
}

#[test]
fn a_refusal_that_is_not_uncommitted_work_is_not_called_that() {
    let w = Scratch::new("wt-remove-main");
    let main = repo(&w, "repo");
    let out = remove(&main);
    assert_ne!(out.status.code(), Some(0), "{out:?}");
    assert!(main.join("a.txt").exists());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("kept") && !err.contains("uncommitted"),
        "{err}"
    );
}

/// `node_modules/` matches folders only, and the root link is a symlink.
#[test]
fn the_root_link_is_ignored_where_gitignore_names_node_modules_as_a_folder() {
    let w = Scratch::new("wt-slash");
    let main = repo(&w, "repo");
    w.put("repo/.gitignore", "node_modules/\n");
    w.put("repo/package.json", "{}\n");
    git(&main, &["add", "."]);
    git(&main, &["commit", "-qm", "Package"]);
    w.put("repo/node_modules/.pnpm/react/index.js", "\n");
    let dir = printed(&create(&main));
    assert!(
        std::fs::symlink_metadata(dir.join("node_modules"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(git(&dir, &["status", "--porcelain"]), "");
    assert_eq!(git(&main, &["status", "--porcelain"]), "");
    let out = remove(&dir);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(main.join("node_modules/.pnpm/react/index.js").exists());
}
