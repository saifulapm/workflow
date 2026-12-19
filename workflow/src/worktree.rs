//! `workflow worktree`, the Claude Code hook that makes an Agent's or a
//! `claude -w` session's worktree in place of Claude Code's own.
//!
//! The folder goes under the repository's main checkout, at
//! `.claude/worktrees/<name>` on the branch `worktree-<name>`, where the
//! orchestrator finds a subagent's branch. The branch starts at the HEAD of
//! the session's own checkout, the trunk, which is a linked worktree itself
//! when two apps of one monorepo each have one.
//!
//! The worktree then gets the trunk's installs: its root node_modules
//! linked, and every nested node_modules, every vendor and the generated
//! types (`.react-router`, `worker-configuration.d.ts`, `.cloudflare/types`)
//! copied with `cp -a`. A linked nested node_modules resolves a workspace sibling to the
//! trunk's source through its relative links, and a linked vendor broke Pest.
//! A copy that fails is reported and skipped: the worktree still comes up.
//! It also gets each ignored file of the trunk that sits beside a tracked
//! file and is under 20 MB, so a test that loads a `.wasm` or `.dev.vars` runs.
//!
//! Removing one keeps any work: git refuses a worktree with uncommitted or
//! untracked files, and the branch stays when it holds a commit no other
//! local branch has.
//! Claude Code calls it for a `claude -w` session's worktree, never for a
//! subagent's, which the orchestrator removes once it has landed.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::exit;
use crate::gitcmd::Git;
use crate::warn;

fn hook_input() -> Value {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    serde_json::from_str(&input).unwrap_or_default()
}

pub fn cmd_worktree_create() -> i32 {
    let hook = hook_input();
    let (Some(name), Some(cwd)) = (hook["name"].as_str(), hook["cwd"].as_str()) else {
        warn("worktree create: the hook input has no name or cwd");
        return exit::FAILED;
    };
    let session = Git::at(cwd);
    let (Some(trunk), Some(main)) = (session.toplevel(), main_checkout(&session)) else {
        warn(format!("worktree create: {cwd} is not in a git checkout"));
        return exit::FAILED;
    };
    let dir = main.join(".claude/worktrees").join(name);
    let branch = format!("worktree-{name}");
    let git = Git::at(&trunk);
    let found = git.quiet(&[
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("refs/heads/{branch}"),
    ]);
    let add = git.capture(&[
        "worktree",
        "add",
        "-b",
        &branch,
        &dir.to_string_lossy(),
        "HEAD",
    ]);
    if !add.ok {
        // git removes a folder it made for an add that failed, but not the
        // branch, which would fail the next add of this name.
        eprint!("{}", String::from_utf8_lossy(&add.stderr));
        if !found {
            git.quiet(&["branch", "-D", &branch]);
        }
        return exit::FAILED;
    }
    fill(&trunk, &dir);
    println!("{}", dir.display());
    exit::OK
}

/// Bring the new worktree `dir` what the checkout `trunk` has that no commit
/// holds: its installs, its ignored build files and its submodules.
fn fill(trunk: &Path, dir: &Path) {
    link_root_install(trunk, dir);
    bring_installs(trunk, dir);
    bring_ignored(trunk, dir);
    bring_submodules(trunk, dir);
}

/// [`fill`] for a worktree that is a trunk itself, where the whole test
/// command runs: its root node_modules is a copy, since pnpm refuses one that
/// links another checkout's, or installs over the packages there.
pub fn fill_trunk(trunk: &Path, dir: &Path) {
    copy(&trunk.join("node_modules"), &dir.join("node_modules"));
    bring_installs(trunk, dir);
    bring_ignored(trunk, dir);
    bring_submodules(trunk, dir);
    // Cloned from the main checkout, a submodule would ask it for a commit
    // another machine pushed, and a plain `git fetch` here would fail.
    let git = Git::at(dir);
    for (name, path) in submodules(&git) {
        let inside = dir.join(&path);
        if let Some(url) = git.out(&["config", "--get", &format!("submodule.{name}.url")])
            && inside.join(".git").exists()
        {
            Git::at(inside).quiet(&["remote", "set-url", "origin", &url]);
        }
    }
}

pub fn cmd_worktree_remove() -> i32 {
    let hook = hook_input();
    let Some(path) = hook["worktree_path"].as_str() else {
        warn("worktree remove: the hook input has no worktree_path");
        return exit::FAILED;
    };
    let worktree = Git::at(path);
    let (Some(branch), Some(main)) = (
        worktree.out(&["branch", "--show-current"]),
        main_checkout(&worktree),
    ) else {
        warn(format!(
            "worktree remove: {path} is not a worktree on a branch"
        ));
        return exit::FAILED;
    };
    let main = Git::at(main);
    let mut removed = main.capture(&["worktree", "remove", path]);
    // git removes a worktree holding a submodule only when forced, and a
    // forced remove drops work too: so only one with none, its submodules'
    // included.
    let clean = worktree.capture(&["status", "--porcelain", "--ignore-submodules=none"]);
    if !removed.ok && clean.ok && clean.stdout.is_empty() {
        removed = main.capture(&["worktree", "remove", "--force", path]);
    }
    if !removed.ok {
        eprint!("{}", String::from_utf8_lossy(&removed.stderr));
        warn(format!("worktree remove: kept {path}; git says why above"));
        return exit::FAILED;
    }
    // `branch -d` judges "merged" against the main clone's HEAD, which a branch
    // cut from an app checkout ahead of main never is. A branch is spare when
    // every commit on it is also on another local branch.
    let own = main.capture(&[
        "rev-list",
        &branch,
        "--not",
        // Under `--branches` the pattern is relative to refs/heads.
        &format!("--exclude={branch}"),
        "--branches",
    ]);
    if own.ok && own.stdout.iter().all(u8::is_ascii_whitespace) {
        main.quiet(&["branch", "-D", &branch]);
    } else {
        warn(format!(
            "worktree remove: kept the branch {branch}, which holds commits no other branch has"
        ));
    }
    exit::OK
}

/// Remove the worktree `tree` when no file in it, its submodules' included, is
/// uncommitted or untracked; whether it went. `git` is at another checkout.
pub fn remove_clean(git: &Git, tree: &Path) -> bool {
    let clean = Git::at(tree).capture(&["status", "--porcelain", "--ignore-submodules=none"]);
    // git removes a worktree holding a submodule only when forced.
    clean.ok
        && clean.stdout.is_empty()
        && git.quiet(&["worktree", "remove", "--force", &tree.to_string_lossy()])
}

/// Link the trunk's root node_modules into `dir`.
fn link_root_install(trunk: &Path, dir: &Path) {
    if trunk.join("node_modules").exists() {
        let link = dir.join("node_modules");
        if let Err(e) = std::os::unix::fs::symlink(trunk.join("node_modules"), &link) {
            warn(format!("worktree create: {}: {e}", link.display()));
        }
        ignore_root_link(dir);
    }
}

/// Copy the trunk's installs but the root's: each folder with a tracked
/// package.json or composer.json may hold its own.
fn bring_installs(trunk: &Path, dir: &Path) {
    for package in package_dirs(dir) {
        // The root node_modules is the link above.
        let root = package.as_os_str().is_empty();
        let nested = ["node_modules"].iter().filter(|_| !root);
        for name in nested.chain(COPIED) {
            copy(
                &trunk.join(&package).join(name),
                &dir.join(&package).join(name),
            );
        }
    }
}

/// The largest ignored file `bring_ignored` copies.
const IGNORED_LIMIT: u64 = 20 * 1024 * 1024;

/// Copy each ignored, untracked file of the trunk whose own folder holds a
/// tracked file, such as a wasm codec or a `.dev.vars` a test reads. A wholly
/// ignored folder (a build output, an install) is never walked or copied, and
/// a file of 20 MB or more is left out with a note.
fn bring_ignored(trunk: &Path, dir: &Path) {
    let git = Git::at(trunk);
    let tracked: std::collections::BTreeSet<PathBuf> = git
        .bytes(&["ls-files", "-z"])
        .split(|&b| b == 0)
        .filter(|path| !path.is_empty())
        .filter_map(|path| Path::new(std::str::from_utf8(path).ok()?).parent())
        .map(Path::to_path_buf)
        .collect();
    let listed = git.bytes(&[
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ]);
    for path in listed.split(|&b| b == 0) {
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        let path = Path::new(path);
        // `--directory` shows a wholly ignored folder as `folder/`.
        if path.as_os_str().is_empty() || path.to_string_lossy().ends_with('/') {
            continue;
        }
        if !path.parent().is_some_and(|folder| tracked.contains(folder)) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(trunk.join(path)) else {
            continue;
        };
        if meta.is_file() && meta.len() >= IGNORED_LIMIT {
            warn(format!(
                "worktree create: left out {}, {} MB, over 20 MB",
                path.display(),
                meta.len() / (1024 * 1024)
            ));
            continue;
        }
        copy(&trunk.join(path), &dir.join(path));
    }
}

/// Check out in `dir` each submodule the trunk has checked out, cloned from
/// the trunk's copy, so no network or login is asked for (palmshop m19's
/// worktrees came up with the engine empty). One the trunk left empty stays
/// empty; one that fails is reported and skipped.
fn bring_submodules(trunk: &Path, dir: &Path) {
    let git = Git::at(dir);
    for (name, path) in &submodules(&git) {
        let copy = trunk.join(path);
        if !copy.join(".git").exists() {
            continue;
        }
        let url = format!("submodule.{name}.url={}", copy.display());
        let update = git.capture(&[
            "-c",
            "protocol.file.allow=always",
            "-c",
            &url,
            "submodule",
            "update",
            "--",
            path,
        ]);
        if !update.ok {
            eprint!("{}", String::from_utf8_lossy(&update.stderr));
            warn(format!(
                "worktree create: could not check out the submodule {path}"
            ));
        }
    }
}

/// The name and the path of each submodule the checkout declares.
fn submodules(git: &Git) -> Vec<(String, String)> {
    let listed = git.out(&[
        "config",
        "-f",
        ".gitmodules",
        "--get-regexp",
        r"^submodule\..*\.path$",
    ]);
    listed
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (key, path) = line.split_once(' ')?;
            let name = key.strip_prefix("submodule.")?.strip_suffix(".path")?;
            Some((name.to_string(), path.to_string()))
        })
        .collect()
}

/// After a rebase that moved submodules' commits, move their files too; `Err`
/// names one that could not follow. One that is not checked out stays so.
pub fn follow_submodules(dir: &Path) -> Result<(), String> {
    let git = Git::at(dir);
    for (_, path) in submodules(&git) {
        let moved = git
            .capture(&["submodule", "status", "--", &path])
            .text()
            .starts_with('+');
        if moved && !git.quiet(&["submodule", "update", "--", &path]) {
            return Err(path);
        }
    }
    Ok(())
}

/// A `.gitignore` line `node_modules/` matches folders only, and git sees
/// the link as a file: untracked, it would block `git worktree remove` and
/// ride along on a `git add -A`. The clone's own exclude file, which is never
/// committed, then ignores it in every checkout.
fn ignore_root_link(dir: &Path) {
    let git = Git::at(dir);
    if git.quiet(&["check-ignore", "-q", "node_modules"]) {
        return;
    }
    let Some(info) = git.common_dir().map(|common| common.join("info")) else {
        return;
    };
    let added = std::fs::create_dir_all(&info).and_then(|()| {
        use std::io::Write;
        let mut exclude = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(info.join("exclude"))?;
        // The blank line first, in case the file ends without one.
        writeln!(exclude, "\n/node_modules")
    });
    if let Err(e) = added {
        warn(format!(
            "worktree create: {}: {e}",
            info.join("exclude").display()
        ));
    }
}

/// What each package folder's copy gets from the trunk's besides its
/// node_modules: vendor, and the generated types a typecheck reads before
/// anything regenerates them.
const COPIED: &[&str] = &[
    "vendor",
    ".react-router",
    "worker-configuration.d.ts",
    ".cloudflare/types",
];

/// The folders, relative to the worktree, of its tracked package.json and
/// composer.json files; the root is the empty path.
fn package_dirs(dir: &Path) -> std::collections::BTreeSet<PathBuf> {
    let listed = Git::at(dir).bytes(&["ls-files", "-z"]);
    listed
        .split(|&b| b == 0)
        .map(|path| Path::new(std::str::from_utf8(path).unwrap_or_default()))
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name == "package.json" || name == "composer.json")
        })
        .filter_map(|path| path.parent().map(Path::to_path_buf))
        .collect()
}

/// `cp -a from to`, when the trunk has `from` and the worktree has no `to`,
/// so a tracked file of the same name is never overwritten.
fn copy(from: &Path, to: &Path) {
    if !from.exists() || std::fs::symlink_metadata(to).is_ok() {
        return;
    }
    if let Some(parent) = to.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let copied = std::process::Command::new("cp")
        .arg("-a")
        .arg(from)
        .arg(to)
        .status()
        .is_ok_and(|status| status.success());
    if !copied {
        warn(format!(
            "worktree create: could not copy {}",
            from.display()
        ));
    }
}

/// The main checkout, the folder that holds the common git dir, with no
/// symlink in its path: Claude Code refuses a worktree path through one.
pub fn main_checkout(git: &Git) -> Option<PathBuf> {
    git.common_dir()?.parent()?.canonicalize().ok()
}
