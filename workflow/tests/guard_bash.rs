//! `workflow guard bash` through the real binary, fed the JSON a Claude Code
//! PreToolUse hook gets on stdin. Each rule's lesson command is refused with
//! its safe form named, and the safe form runs.

#[path = "../src/scratch.rs"]
mod scratch;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use scratch::Scratch;
use serde_json::json;

/// HOME is `cwd`, which holds no ~/.dotfiles unless a test puts one there.
fn guard(cwd: &Path, command: &str) -> Output {
    guard_home(cwd, cwd, command)
}

fn guard_home(cwd: &Path, home: &Path, command: &str) -> Output {
    guard_machine(
        cwd,
        home,
        Path::new("/nonexistent"),
        Path::new("/nonexistent/df"),
        command,
    )
}

/// The guard on a machine whose /proc is `proc` and whose df is `df`, with
/// its quota and du beside it. Where they are not there it is a machine the
/// guard knows nothing of, so it holds nothing back: the other tests never
/// read the machine they run on.
fn guard_machine(cwd: &Path, home: &Path, proc: &Path, df: &Path, command: &str) -> Output {
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": cwd,
    });
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", "bash"])
        .env("WORKFLOW_MEM", "/nonexistent/mem")
        .env("HOME", home)
        .env("WORKFLOW_PROC", proc)
        .env("WORKFLOW_DF", df)
        .env("WORKFLOW_QUOTA", df.with_file_name("quota"))
        .env("WORKFLOW_DU", df.with_file_name("du"))
        .env_remove("TMPDIR")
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

/// Exit 2 with `says` in the reason, which fits on two lines and says the
/// refusal is meant. The same reason goes out as a deny decision on stdout:
/// Claude Code then shows it without the hook's command in front, and the
/// exit 2 still blocks a Claude Code that cannot read the decision.
fn refused(out: &Output, says: &str) -> bool {
    let reason = String::from_utf8_lossy(&out.stderr);
    let decision: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let output = &decision["hookSpecificOutput"];
    out.status.code() == Some(2)
        && reason.starts_with("workflow guard refused this on purpose: ")
        && reason.contains(says)
        && reason.trim_end().lines().count() <= 2
        && output["hookEventName"] == "PreToolUse"
        && output["permissionDecision"] == "deny"
        && output["permissionDecisionReason"] == reason.trim_end()
}

fn passes(out: &Output) -> bool {
    out.status.code() == Some(0) && out.stderr.is_empty() && out.stdout.is_empty()
}

#[test]
fn a_commit_or_deploy_chained_after_a_test_or_lint_is_refused() {
    let w = Scratch::new("guard-bash-chain");
    for command in [
        "node_modules/.bin/vitest run; git commit -am x",
        "cargo test && git commit -am x",
        "oxlint src | grep error; git commit -am x",
        "node_modules/.bin/vitest run && pnpm exec wrangler deploy",
        "vitest run\npnpm exec wrangler deploy",
        // A command split over lines is one command line.
        "cargo test \\\n  && git commit -am x",
        "cargo test &&\ngit commit -am x",
        "timeout 600 pnpm test; git -C app commit -m x",
        "(cd apps/web && node_modules/.bin/tsc -b) && git commit -am x",
        "cargo clippy -- -D warnings && npx wrangler deploy",
        "pnpm run lint && pnpm run deploy",
        "ruff check . && git commit -am x",
        "biome ci && git commit -am x",
        // The commit after a heredoc's body still runs.
        "cat <<'EOF' >notes\ngit commit -am x\nEOF\ncargo test; git commit -am x",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "tests in one call, commit in the next"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn a_command_after_a_piped_git_merge_is_refused() {
    let w = Scratch::new("guard-bash-merge");
    for command in [
        "git merge --ff-only b 2>&1 | tail -1 && git worktree remove w",
        "git merge --ff-only b | grep -v Updating; git branch -d b",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "git merge in one call"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn a_mem_log_naming_green_chained_after_a_log_read_is_refused() {
    let w = Scratch::new("guard-bash-green");
    for command in [
        "tail -3 /tmp/v.log; mem log \"verify green at abc123\"",
        "tail -3 /tmp/v.log && mem log 'full suite green'",
        "grep exit= /tmp/v.log | tail -1 && mem log \"suite Green on main\"",
        "cat /tmp/v.log\nmem log \"wave green\"",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "exit=0 line in a call of its own"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn a_log_read_or_a_green_mem_log_alone_runs() {
    let w = Scratch::new("guard-bash-green-alone");
    for command in [
        "tail -3 /tmp/v.log",
        "mem log \"verify green at abc123\"",
        "tail -3 /tmp/v.log; mem log \"t2 landed at abc123\"",
        "cat notes; echo green",
        "mem log \"evergreen tests\"",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_test_a_commit_or_a_merge_alone_runs() {
    let w = Scratch::new("guard-bash-alone");
    // The scratch folder is under /tmp, where a cargo build is refused.
    let guard = |_: &Path, command: &str| guard_home(Path::new("/repo"), w.path(), command);
    for command in [
        "git commit -am x",
        "cargo test",
        "cargo test -q --manifest-path workflow/Cargo.toml --test guard 2>&1 | tail -5",
        r#"git commit -m "fix vitest run""#,
        r#"git commit -m "make vitest run faster""#,
        "git commit -m 'cargo test && git commit'",
        "git commit -F - <<'EOF'\nKeep the cart\n\ncargo test; git commit is fine to say\nEOF",
        "git commit -am x && cargo test",
        "git merge --ff-only b && git worktree remove w",
        "git merge --ff-only b 2>&1 | tail -1",
        "git add -A && git commit -m x",
        "pnpm exec wrangler deploy",
        "echo vitest; echo commit",
        // A lookup and a formatter run no check.
        "command -v vitest >/dev/null && git commit -am x",
        "ruff format . && git commit -am fmt",
        "npx biome format --write . && git commit -am fmt",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_lookup_of_pnpm_runs_no_pnpm() {
    let w = Scratch::new("guard-bash-pnpm-lookup");
    for command in [
        "command -v pnpm",
        "command -v node pnpm npx; node --version",
        "pnpm exec",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn input_the_guard_cannot_read_passes() {
    let w = Scratch::new("guard-bash-unread");
    // An unclosed quote or subshell is no command line the guard can read.
    for command in [
        "cargo test; git commit -m \"x",
        "cargo test; git commit -am x)",
        "(cargo test; git commit -am x",
        // A `)` inside backticks closes no subshell bash would open.
        "echo `)`",
        "echo `)` (cd /repo/.claude/worktrees/a && ls",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", "bash"])
        .env("WORKFLOW_MEM", "/nonexistent/mem")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(passes(&out), "{out:?}");
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", "bash"])
        .env("WORKFLOW_MEM", "/nonexistent/mem")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"not json").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(passes(&out), "{out:?}");
}

#[test]
fn guard_help_lists_bash_among_its_checks() {
    // The hook entry runs `workflow guard bash` only when this lists it, so
    // a workflow too old to know it passes instead of failing every call.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(
        help.lines()
            .any(|l| l.contains("possible values:") && l.contains("bash")),
        "{help}"
    );
}

#[test]
fn pkill_and_pgrep_by_full_command_line_are_refused() {
    let w = Scratch::new("guard-bash-pkill");
    for command in [
        r#"pkill -f "wrangler tail eventsmith""#,
        "pgrep -f vitest",
        "pkill -9 -f vitest",
        "pgrep -af 'cf dev'",
        "pkill --full vitest",
        "sudo pkill -f vitest",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "kill -TERM -- -<pgid>"),
            "{command:?}: {out:?}"
        );
        assert!(
            refused(&out, "ss -ltnp | grep :<port>"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn pkill_by_exact_name_and_killall_are_refused() {
    // A walker's cleanup, `pkill -x chromium-browser`, ran on the host and
    // would have closed Saiful's own chromium with the walk's.
    let w = Scratch::new("guard-bash-exact");
    for command in [
        "pkill -x chromium-browser",
        "pkill -9 -x niri",
        "pkill --exact chromium-browser",
        "killall chromium-browser",
        "sudo killall -9 niri",
    ] {
        let out = guard(w.path(), command);
        assert!(refused(&out, "by the pid"), "{command:?}: {out:?}");
        assert!(
            refused(&out, "kill -TERM -- -<pgid>"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn pkill_by_name_and_kill_by_group_run() {
    let w = Scratch::new("guard-bash-kill");
    for command in [
        "pkill vitest",
        "kill -TERM -- -1234",
        "pgrep -l vitest",
        "pgrep -x chromium-browser",
        "ss -ltnp | grep :8787",
        r#"git commit -m "stop using pkill -f""#,
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_bare_playwright_cli_attach_is_refused_where_the_wrapper_exists() {
    let w = Scratch::new("guard-bash-attach");
    w.put(".dotfiles/bin/playwright-cli", "#!/bin/sh\n");
    for command in [
        "playwright-cli attach --extension=chromium",
        "pnpm exec playwright-cli attach --extension=chromium",
        "PATH=$HOME/.local/share/pnpm/bin:$PATH playwright-cli attach --extension=chromium",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "~/.dotfiles/bin/playwright-cli attach"),
            "{command:?}: {out:?}"
        );
    }
    for command in [
        "~/.dotfiles/bin/playwright-cli attach --extension=chromium",
        "$HOME/.dotfiles/bin/playwright-cli attach --extension=chromium",
        "playwright-cli snapshot --filename=page.yml",
        "playwright-cli open https://example.com",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_snapshot_read_into_the_transcript_is_refused() {
    let w = Scratch::new("guard-bash-snapshot-refused");
    for command in [
        "playwright-cli snapshot",
        "playwright-cli -s=x snapshot",
        "~/.dotfiles/bin/playwright-cli -s=x snapshot",
        "grep -i secret .playwright-cli/page-2026.yml",
        "cat saved-snapshot.yml",
        "head -n 20 .playwright-cli/page-1.yaml",
        "grep -rn secret .playwright-cli",
        "rg -i \"client secret\" .playwright-cli/",
        "cd .playwright-cli && grep secret page-1.yml",
        "playwright-cli -s=x find \"Client secret\"",
        "more .playwright-cli/page-3.yml",
        "jq . .playwright-cli/page-3.yml",
    ] {
        let out = guard(w.path(), command);
        assert!(refused(&out, "workflow mask"), "{command:?}: {out:?}");
    }
}

#[test]
fn a_snapshot_through_workflow_mask_or_to_a_file_passes() {
    let w = Scratch::new("guard-bash-snapshot-passes");
    for command in [
        "playwright-cli -s=x snapshot --filename=/some/file.yml",
        "playwright-cli -s=x snapshot --filename /some/file.yml",
        "playwright-cli -s=x snapshot | workflow mask",
        "grep -n Secret .playwright-cli/page-1.yml | workflow mask",
        "cat saved-snapshot.yml | workflow mask",
        "cat config.yml",
        "echo snapshot",
        "git log -- .playwright-cli/x.yml",
        "playwright-cli --raw snapshot > before.yml",
        "playwright-cli -s=x find \"Client secret\" | workflow mask",
        "ls .playwright-cli",
        // A mask further down the pipe still masks what reaches the transcript.
        "grep -n Secret .playwright-cli/page-1.yml | head -5 | workflow mask",
        // A count or a file name holds no textbox value.
        "grep -c -i probe .playwright-cli/page-1.yml",
        "grep -ci probe .playwright-cli/page-1.yml",
        "grep -l Secret .playwright-cli/page-1.yml",
        "rg --count Secret .playwright-cli",
        // The console log holds what the page logged, not its textboxes.
        "cat .playwright-cli/console-1.log | head -10",
        "tail -3 .playwright-cli/console-*.log",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn playwright_cli_close_all_is_refused() {
    let w = Scratch::new("guard-bash-close-all");
    for command in [
        "playwright-cli close-all",
        "~/.dotfiles/bin/playwright-cli close-all",
        "playwright-cli -s=walk close-all",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "playwright-cli -s=<name> close"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn playwright_cli_closes_one_session_and_echo_may_say_close_all() {
    let w = Scratch::new("guard-bash-close-one");
    for command in [
        "playwright-cli -s=walk close",
        "playwright-cli close",
        "echo close-all",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_run_code_fill_type_or_insert_text_outside_a_try_is_refused() {
    let w = Scratch::new("guard-bash-fill");
    w.put("fill.js", "async page => { await page.fill('#a', 'x') }");
    for command in [
        r#"playwright-cli -s=w run-code 'async page => { await page.getByRole("textbox").fill(process.env.X) }'"#,
        r#"playwright-cli run-code --raw 'async page => { await page.keyboard.insertText("x") }'"#,
        r#"playwright-cli run-code 'async page => { try { await a.fill("x") } catch (e) {} await b.type("y") }'"#,
        "playwright-cli run-code --filename fill.js",
        "playwright-cli run-code --filename=fill.js",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "try { ... } catch (e) { return e.name }"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn a_run_code_fill_inside_a_try_or_a_string_or_no_fill_runs() {
    let w = Scratch::new("guard-bash-fill-safe");
    for command in [
        r##"playwright-cli run-code 'async page => { try { await page.locator("#a").fill("x") } catch (e) { return e.name } }'"##,
        r#"playwright-cli run-code 'async page => { return await page.title() }'"#,
        r#"playwright-cli run-code 'async page => { await page.click("text=fill(") }'"#,
        "playwright-cli run-code --filename missing.js",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_bare_playwright_cli_attach_is_refused_where_v2_keeps_the_wrapper() {
    // dotfiles v2 keeps its bin at ~/Codes/dotfiles/bin.
    let w = Scratch::new("guard-bash-attach-v2");
    w.put("Codes/dotfiles/bin/playwright-cli", "#!/bin/sh\n");
    let out = guard(w.path(), "playwright-cli attach --extension=chromium");
    assert!(
        refused(&out, "~/Codes/dotfiles/bin/playwright-cli attach"),
        "{out:?}"
    );
    let out = guard(
        w.path(),
        "~/Codes/dotfiles/bin/playwright-cli attach --extension=chromium",
    );
    assert!(passes(&out), "{out:?}");
}

#[test]
fn a_bare_playwright_cli_attach_runs_where_there_is_no_wrapper() {
    // A cloud session has no ~/.dotfiles.
    let w = Scratch::new("guard-bash-attach-cloud");
    let out = guard(w.path(), "playwright-cli attach --extension=chromium");
    assert!(passes(&out), "{out:?}");
}

#[test]
fn a_top_level_cd_into_an_agent_worktree_is_refused() {
    let repo = Path::new("/repo");
    for command in [
        "cd /repo/.claude/worktrees/agent-a1 && node_modules/.bin/vitest run",
        "cd .claude/worktrees/agent-a1",
        r#"cd "/repo/.claude/worktrees/agent-a1/apps/web"; ls"#,
        "pushd /repo/.claude/worktrees/agent-a1",
        "git status && cd /repo/.claude/worktrees/agent-a1",
        "cd /repo && cd .claude/worktrees/agent-a1",
    ] {
        let out = guard(repo, command);
        assert!(
            refused(&out, "(cd <worktree> && <command>)"),
            "{command:?}: {out:?}"
        );
        assert!(refused(&out, "git -C"), "{command:?}: {out:?}");
    }
}

#[test]
fn a_subshell_cd_and_a_cd_inside_the_own_worktree_run() {
    let repo = Path::new("/repo");
    for command in [
        "(cd /repo/.claude/worktrees/agent-a1 && node_modules/.bin/vitest run)",
        "echo $(cd /repo/.claude/worktrees/agent-a1 && pwd)",
        "cd apps/web && node_modules/.bin/vitest run",
        "git -C /repo/.claude/worktrees/agent-a1 log -1",
        r#"cd "$w""#,
        "cd -",
        "cd",
        "cd /repo/.claude",
    ] {
        let out = guard(repo, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
    // An implementer moving inside its own worktree is never refused.
    let own = Path::new("/repo/.claude/worktrees/agent-a1");
    for command in [
        "cd /repo/.claude/worktrees/agent-a1/apps/web && node_modules/.bin/vitest run",
        "cd apps/web",
        "cd /repo/.claude/worktrees/agent-a1",
    ] {
        let out = guard(own, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
    let nested = Path::new("/repo/.claude/worktrees/agent-a1/apps/web");
    let out = guard(nested, "cd ../../packages/ui");
    assert!(passes(&out), "{out:?}");
}

#[test]
fn a_cd_from_one_agent_worktree_into_another_is_refused() {
    let own = Path::new("/repo/.claude/worktrees/agent-a1");
    let out = guard(own, "cd /repo/.claude/worktrees/agent-b2");
    assert!(refused(&out, "git -C"), "{out:?}");
}

/// A worktree or its build under /tmp filled the tmpfs quota and died on
/// EDQUOT, ten times, the last workflow m3-mem-fixes linking serde_derive.
#[test]
fn a_worktree_or_a_cargo_build_under_tmp_is_refused() {
    let repo = Path::new("/home/me/Sites/github/workflow");
    let in_tmp = Path::new("/tmp/claude-1000/x/repo");
    for (cwd, command) in [
        (repo, "git worktree add /tmp/claude-1000/x/wt HEAD"),
        (repo, "git worktree add -b t1 /tmp/claude-1000/x/wt HEAD"),
        (repo, "git -C /tmp/claude-1000/x worktree add wt HEAD"),
        (in_tmp, "git worktree add ../wt HEAD"),
        (in_tmp, "cargo test"),
        (in_tmp, "cargo +nightly build --release"),
        (repo, "CARGO_TARGET_DIR=/tmp/t cargo build"),
        (repo, "env CARGO_TARGET_DIR=/tmp/t cargo test -q"),
        (repo, "export CARGO_TARGET_DIR=/tmp/t; cargo build"),
        (repo, "cargo build --target-dir /tmp/t"),
        (repo, "cargo build --target-dir=/tmp/t"),
        (in_tmp, "cargo install --path . --root ~/.local"),
        (repo, "cargo test --manifest-path /tmp/x/Cargo.toml"),
        (repo, "cd /tmp/x && cargo build"),
        (repo, "(cd /tmp/x && cargo test)"),
        (repo, "git worktree add --orphan -b t /tmp/x/wt"),
        (repo, "git worktree add --orphan /tmp/x/wt"),
        // cargo takes the flag over the variable.
        (
            repo,
            "CARGO_TARGET_DIR=/home/me/.cache/w/target cargo build --target-dir /tmp/t",
        ),
    ] {
        let out = guard_home(cwd, Path::new("/home/me"), command);
        assert!(refused(&out, "~/.cache/"), "{cwd:?} {command:?}: {out:?}");
    }
}

#[test]
fn reads_copies_and_builds_outside_tmp_run() {
    let repo = Path::new("/home/me/Sites/github/workflow");
    let in_tmp = Path::new("/tmp/claude-1000/x");
    for (cwd, command) in [
        (repo, "git worktree add ~/.cache/workflow-m1/wt HEAD"),
        (repo, "git worktree add .claude/worktrees/a HEAD"),
        (repo, "git worktree remove /tmp/x/wt"),
        (repo, "cargo test"),
        (repo, "cargo build --target-dir ~/.cache/workflow-m1/target"),
        (repo, "ls /tmp"),
        (repo, "cp a /tmp/b"),
        (repo, "cargo test > /tmp/x/log 2>&1"),
        (repo, "(cd /tmp/x && ls); cargo build"),
        (in_tmp, "ls && cat notes.md"),
        (in_tmp, "cargo --version"),
        (in_tmp, "cd ~/Sites/github/workflow && cargo test"),
        // The build lands beside the manifest, or in the target dir given.
        (
            in_tmp,
            "cargo test --manifest-path /home/me/Sites/github/workflow/workflow/Cargo.toml",
        ),
        (in_tmp, "cargo build --target-dir ~/.cache/w/target"),
        (
            repo,
            "CARGO_TARGET_DIR=/tmp/t cargo build --target-dir /home/me/.cache/w/target",
        ),
    ] {
        let out = guard_home(cwd, Path::new("/home/me"), command);
        assert!(passes(&out), "{cwd:?} {command:?}: {out:?}");
    }
}

/// The hook's input as a subagent's call carries it: `agent_type` names
/// the subagent, and its scratchpad is `<cwd>/scratchpad`.
fn guard_as(cwd: &Path, agent: &str, command: &str) -> Output {
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": cwd,
        "scratchpad_dir": cwd.join("scratchpad"),
        "agent_id": "agent-a1",
        "agent_type": agent,
    });
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", "bash"])
        .env("WORKFLOW_MEM", "/nonexistent/mem")
        .env("HOME", cwd)
        .env("WORKFLOW_PROC", "/nonexistent")
        .env("WORKFLOW_DF", "true")
        .env("WORKFLOW_QUOTA", "true")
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

/// A walker's dev server on the trunk reloaded the orchestrator's review
/// fixes mid-walk (lareys-trendsi m3-bf-bag, ebdfy m26), so a dogfooder
/// starts one only where HEAD is detached: a worktree at the green sha.
#[test]
fn a_dogfooders_dev_server_on_a_branch_checkout_is_refused() {
    let w = Scratch::new("guard-bash-dev");
    w.put("trunk/.git/HEAD", "ref: refs/heads/main\n");
    w.mkdir("trunk/apps/web");
    w.put(
        "walk/.git",
        &format!("gitdir: {}\n", w.at("gitdir").display()),
    );
    w.put("gitdir/HEAD", "0123456789abcdef0123456789abcdef01234567\n");
    let trunk = w.at("trunk");
    for command in [
        "pnpm dev",
        "setsid pnpm dev > ~/.cache/dev.log 2>&1 &",
        "cd apps/web && pnpm exec astro dev --port 4321",
        "npx wrangler dev",
        "cf dev",
        "npm run dev",
        "pnpm --filter web dev",
        "nohup node_modules/.bin/astro dev &",
    ] {
        let out = guard_as(&trunk, "dogfooder", command);
        assert!(refused(&out, "git worktree add"), "{command}: {out:?}");
    }
    // A detached worktree, another agent, or no dev server pass.
    for (dir, agent, command) in [
        (w.at("walk"), "dogfooder", "setsid pnpm dev &"),
        (
            w.at("walk"),
            "dogfooder",
            "cd /x && ls; pnpm exec wrangler dev",
        ),
        (trunk.clone(), "implementer", "pnpm dev"),
        (trunk.clone(), "dogfooder", "pnpm dev:store --name Demo"),
        (trunk.clone(), "dogfooder", "pnpm test"),
        (w.at("nogit"), "dogfooder", "pnpm dev"),
    ] {
        let out = guard_as(&dir, agent, command);
        assert!(passes(&out), "{command} in {dir:?}: {out:?}");
    }
    // The orchestrator's own call carries no agent_type.
    assert!(passes(&guard(&trunk, "pnpm dev")));
}

/// The dev server's folder is the one its package manager or tmux is
/// pointed at, and a command handed to a shell or to tmux is judged as if
/// typed (#YPXPMQHY): the dogfood skill launches servers in tmux.
#[test]
fn a_dogfooders_dev_server_reached_through_a_flag_a_shell_or_tmux_is_judged_too() {
    let w = Scratch::new("guard-bash-dev-routes");
    w.put("trunk/.git/HEAD", "ref: refs/heads/main\n");
    w.put(
        "walk/.git",
        &format!("gitdir: {}\n", w.at("gitdir").display()),
    );
    w.put("gitdir/HEAD", "0123456789abcdef0123456789abcdef01234567\n");
    let (trunk, walk) = (w.at("trunk"), w.at("walk"));
    let (t, k) = (trunk.display(), walk.display());
    for (dir, command) in [
        (&walk, format!("pnpm -C {t} dev")),
        (&walk, format!("pnpm --dir {t} dev")),
        (&walk, format!("pnpm --dir={t} dev")),
        (&walk, format!("npm --prefix {t} run dev")),
        (&walk, format!("yarn --cwd {t} dev")),
        (&walk, format!("bun --cwd={t} dev")),
        (&walk, format!("pnpm -C{t} dev")),
        (&walk, format!("env -C {t} pnpm dev")),
        (&walk, format!("env --chdir={t} pnpm dev")),
        (&trunk, "bash -c 'pnpm dev'".to_string()),
        (&trunk, "sh -c \"cd sub && npx astro dev\"".to_string()),
        (&trunk, "tmux new -d 'pnpm dev'".to_string()),
        (
            &trunk,
            "tmux new-session -d -s walk -x 120 -y 40 pnpm dev".to_string(),
        ),
        (&walk, format!("tmux new -d -c {t} 'pnpm dev'")),
        // Back out of the subshell, the line is in the trunk again.
        (&trunk, format!("(cd {k} && ls); pnpm dev")),
    ] {
        let out = guard_as(dir, "dogfooder", &command);
        assert!(refused(&out, "git worktree add"), "{command}: {out:?}");
    }
    for (dir, command) in [
        (&trunk, format!("pnpm -C {k} dev")),
        (&trunk, format!("env -C {k} pnpm dev")),
        (&trunk, format!("tmux new -d -c {k} 'pnpm dev'")),
        (&trunk, format!("bash -c 'cd {k} && pnpm dev'")),
        // A subshell's cd moves only the subshell, as the cd rule advises.
        (&trunk, format!("(cd {k} && setsid pnpm dev &)")),
        // A pane's folder is not on the line, so keys sent to it pass.
        (
            &trunk,
            "tmux send-keys -t walk 'pnpm dev' Enter".to_string(),
        ),
        (&trunk, "tmux new -d -s walk".to_string()),
    ] {
        let out = guard_as(dir, "dogfooder", &command);
        assert!(passes(&out), "{command}: {out:?}");
    }
}

/// A process whose argv holds `words` and whose cwd is `cwd`, the way a
/// running test suite looks from /proc. It dies with the test, panic or not.
struct Suite(std::process::Child);

impl Suite {
    fn run(cwd: &Path, words: &str) -> Suite {
        let child = std::process::Command::new("sh")
            .args(["-c", &format!("sleep 30; : {words}")])
            .current_dir(cwd)
            .spawn()
            .unwrap();
        Suite(child)
    }
}

impl Drop for Suite {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn git(cwd: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .current_dir(cwd)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn repo(w: &Scratch) -> PathBuf {
    let repo = w.mkdir("repo");
    git(&repo, &["init", "-q"]);
    repo
}

const HELD: &str = "moves HEAD under the tests";

#[test]
fn a_commit_or_merge_while_the_checkouts_suite_runs_is_refused() {
    for words in ["cargo test -q", "bash tests/run.sh"] {
        let w = Scratch::new("guard-bash-suite");
        let repo = repo(&w);
        let elsewhere = w.mkdir("elsewhere");
        let _suite = Suite::run(&repo, words);
        for command in ["git commit -am x", "git merge --ff-only b"] {
            let out = guard(&repo, command);
            assert!(refused(&out, HELD), "{words} {command:?}: {out:?}");
        }
        let by_dir = format!("git -C {} commit -m x", repo.display());
        let out = guard(&elsewhere, &by_dir);
        assert!(refused(&out, HELD), "{words} {by_dir:?}: {out:?}");
        for command in ["git status", "git log"] {
            let out = guard(&repo, command);
            assert!(passes(&out), "{words} {command:?}: {out:?}");
        }
    }
}

#[test]
fn a_suite_in_one_worktree_does_not_hold_back_a_commit_in_the_other() {
    let w = Scratch::new("guard-bash-suite-worktree");
    let repo = repo(&w);
    git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    let linked = repo.join(".claude/worktrees/w");
    git(
        &repo,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "-b", "w"],
    );
    {
        let _suite = Suite::run(&repo, "cargo test -q");
        let out = guard(&linked, "git commit -am x");
        assert!(passes(&out), "{out:?}");
    }
    let _suite = Suite::run(&linked, "cargo test -q");
    let out = guard(&repo, "git commit -am x");
    assert!(passes(&out), "{out:?}");
}

#[test]
fn a_commit_passes_when_no_suite_runs() {
    let w = Scratch::new("guard-bash-suite-idle");
    let repo = repo(&w);
    let out = guard(&repo, "git commit -am x");
    assert!(passes(&out), "{out:?}");
}

/// A second Claude session: a copy of sleep named `claude`, its cwd in
/// `cwd`. It dies with the test, panic or not.
/// A program copied under another name. A child process writes it: a
/// sibling test's child forked while this process held the copy open for
/// writing keeps that handle until its exec, and running the copy then
/// fails with "Text file busy" (see scratch.rs `script`).
fn copy_program(from: &str, to: &Path) {
    let copied = std::process::Command::new("cp")
        .arg(from)
        .arg(to)
        .status()
        .unwrap();
    assert!(copied.success(), "could not copy {from}");
}

struct FakeClaude(std::process::Child);

impl FakeClaude {
    fn run(w: &Scratch, cwd: &Path) -> FakeClaude {
        let bin = w.mkdir("bin").join("claude");
        copy_program("/bin/sleep", &bin);
        let child = std::process::Command::new(&bin)
            .arg("30")
            .current_dir(cwd)
            .spawn()
            .unwrap();
        // Until exec, the child still carries the test binary's name.
        let comm = format!("/proc/{}/comm", child.id());
        while std::fs::read_to_string(&comm).unwrap_or_default() != "claude\n" {
            std::thread::yield_now();
        }
        FakeClaude(child)
    }
}

impl Drop for FakeClaude {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const BARE: &str = r#"git commit -m "<message>" -- <paths>"#;

#[test]
fn a_bare_commit_in_a_checkout_another_session_uses_is_refused() {
    let w = Scratch::new("guard-bash-bare-commit");
    let repo = repo(&w);
    {
        let _claude = FakeClaude::run(&w, &repo);
        for command in [r#"git commit -m "x""#, "git commit --amend --no-edit"] {
            let out = guard(&repo, command);
            assert!(refused(&out, BARE), "{command:?}: {out:?}");
        }
        let out = guard(&repo, r#"git commit -m "x" -- a.txt"#);
        assert!(passes(&out), "{out:?}");
    }
    let out = guard(&repo, r#"git commit -m "x""#);
    assert!(passes(&out), "{out:?}");
}

/// The hook runs under the session's own claude, whose folder is the
/// checkout: that one is no second session, or every commit is refused.
#[test]
fn the_sessions_own_claude_does_not_hold_back_its_bare_commit() {
    let w = Scratch::new("guard-bash-bare-commit-own");
    let repo = repo(&w);
    let own = w.mkdir("own").join("claude");
    copy_program("/bin/sh", &own);
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": r#"git commit -m "x""# },
        "cwd": repo,
    });
    w.put("input.json", &input.to_string());
    let out = std::process::Command::new(&own)
        .args(["-c", r#""$1" guard bash <"$2""#, "claude"])
        .arg(env!("CARGO_BIN_EXE_workflow"))
        .arg(w.at("input.json"))
        .current_dir(&repo)
        .env("WORKFLOW_MEM", "/nonexistent/mem")
        .env("HOME", &repo)
        .output()
        .unwrap();
    assert!(passes(&out), "{out:?}");
}

#[test]
fn a_session_in_a_linked_worktree_does_not_hold_back_a_bare_commit_in_the_main_checkout() {
    let w = Scratch::new("guard-bash-bare-commit-worktree");
    let repo = repo(&w);
    git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
    let linked = repo.join(".claude/worktrees/w");
    git(
        &repo,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "-b", "w"],
    );
    let _claude = FakeClaude::run(&w, &linked);
    let out = guard(&repo, r#"git commit -m "x""#);
    assert!(passes(&out), "{out:?}");
}

/// A walker's `rm -rf tmp.??????????` took the orchestrator's scratch
/// folders (m5-device-deploy): a subagent removes only its own folder, by
/// its exact path, and the session's own agent is not held to it.
#[test]
fn a_subagents_rm_of_a_glob_is_refused_through_the_hook() {
    let w = Scratch::new("guard-bash-rm-glob");
    let dir = w.at("walk");
    let out = guard_as(&dir, "dogfooder", "rm -rf tmp.??????????");
    assert!(refused(&out, "its exact path"), "{out:?}");
    let own = format!("rm -rf {}/scratchpad/walk1", dir.display());
    assert!(passes(&guard_as(&dir, "dogfooder", &own)));
    assert!(passes(&guard(&dir, "rm -rf tmp.??????????")));
}

const NOT_OWN: &str = "a subagent removes only folders under its own scratchpad or worktree";

/// A walker's cleanup took folders it never made (lessons 2026-12-05,
/// 12-14): a subagent's recursive rm passes only under its own scratchpad,
/// or under the Agent worktree it runs in.
#[test]
fn a_subagents_rm_of_a_folder_it_did_not_make_is_refused() {
    let w = Scratch::new("guard-bash-rm-own");
    let dir = w.at("app");
    let tree = w.at("repo/.claude/worktrees/agent-a1/src");
    let pad = dir.join("scratchpad").display().to_string();
    for (cwd, line) in [
        (&dir, "rm -rf ~/.cache/lathe-m56-walk".to_string()),
        (&dir, "rm -r /tmp/tmp.Ab12Cd34".to_string()),
        (&dir, "rm -Rf ../other".to_string()),
        (&dir, format!("rm -rf {pad}/x {pad}/../../elsewhere")),
        (&dir, "rm -rf \"$d\"".to_string()),
        (&tree, "rm -rf ../../agent-b2/target".to_string()),
        (&dir, format!("rm -rf {pad}")),
        (&dir, format!("rm -rf {pad}/")),
        (&tree, "rm -rf ..".to_string()),
    ] {
        let out = guard_as(cwd, "dogfooder", &line);
        assert!(refused(&out, NOT_OWN), "{line}: {out:?}");
    }
    for (cwd, line) in [
        (&dir, format!("rm -rf {pad}/x")),
        (&dir, format!("rm -r -f {pad}/a {pad}/b/c")),
        (&tree, "rm -rf target node_modules/.cache".to_string()),
        (&tree, "rm -rf ../../agent-a1/dist".to_string()),
        (&dir, "rm ~/.cache/lathe-m56-walk/step-1.png".to_string()),
        (&dir, "rm -f /tmp/x.log".to_string()),
    ] {
        let out = guard_as(cwd, "implementer", &line);
        assert!(passes(&out), "{line}: {out:?}");
    }
    let out = guard(&dir, "rm -rf ~/.cache/lathe-m56-walk");
    assert!(passes(&out), "{out:?}");
}

#[test]
fn a_plan_tick_on_a_commits_command_line_is_refused() {
    let w = Scratch::new("guard-bash-tick");
    for command in [
        "git commit -qm 'Add x'\ngit log -1 && mem plan --tick t2",
        "git commit -am x && mem plan --tick t2",
        "mem plan --tick=t2; git -C app commit -m x",
        "git commit -F - <<EOF\nAdd x\nEOF\nmem --project shop plan --tick t3",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "then `mem plan --tick` in the next"),
            "{command:?}: {out:?}"
        );
    }
    for command in [
        "git commit -am x",
        "mem plan --tick t2",
        "git log -1 && mem plan --tick t2",
        "git commit -am x && mem log 'landed t2: mem plan --tick next'",
    ] {
        assert!(passes(&guard(w.path(), command)), "{command:?}");
    }
}

/// lareys-trendsi m59: a handoff named a deploy in backticks inside
/// `mem handoff --set "..."`, bash ran it, and a Worker went live 6 days early.
#[test]
fn a_mem_text_that_bash_would_expand_is_refused() {
    let w = Scratch::new("guard-bash-mem-text");
    for command in [
        "mem handoff --set \"Next: m2. Deploy with `cf deploy` after.\"",
        "mem log \"ran $(date)\"",
        "mem ask --for saiful \"q `x`\" --option a",
        "mem decide \"use $(whoami)\" --by agent",
        "mem log \"$(cat $(ls -t | head -1))\"",
        "mem finding add --milestone s1 --step settings \"the `ui-dialog` draws see-through\"",
        "mem --project ui-sample finding add --milestone s1 --step x \"x $(date)\"",
        "mem answer ABC \"use `x`\"",
        "mem wiki design --stdin --note x <<EOF\nrun `cf deploy` first\nEOF",
        "mem wiki design --stdin --note x <<EOF\nran on $(date)\nEOF",
        "mem log ran $(date)",
        "mem log ran `date`",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "pass \"$(cat file)\""),
            "{command:?}: {out:?}"
        );
    }
    for command in [
        "mem handoff --set \"$(cat /tmp/x/h.md)\"",
        "mem log 'ran `x` today'",
        "mem log \"plain text\"",
        "mem ask --for saiful \"$(cat /tmp/q.txt)\" --option \"a\" --recommend \"a\"",
        "mem log",
        "mem decide \"$(cat $d/d1.txt)\" --by agent",
        "mem log \"$(cat ${d}/l.txt)\"",
        "echo \"`date`\"",
        "mem handoff --set \"$(cat $d/h.md)\"",
        "mem wiki design --stdin --note x <<'EOF'\nrun `cf deploy` first\nEOF",
        "mem wiki design --stdin --note x <<\"EOF\"\nran on $(date)\nEOF",
        "mem wiki design --stdin --note x < \"$d/page.md\"",
        "mem log --since \"$(date -d yesterday)\"",
    ] {
        assert!(passes(&guard(w.path(), command)), "{command:?}");
    }
}

#[test]
fn pnpm_where_node_modules_links_out_of_the_worktree_is_refused() {
    let trunk = Scratch::new("guard-bash-pnpm-trunk");
    std::fs::create_dir_all(trunk.path().join("node_modules")).unwrap();
    let w = Scratch::new("guard-bash-pnpm");
    std::fs::write(w.path().join(".git"), "gitdir: /elsewhere\n").unwrap();
    std::fs::create_dir_all(w.path().join("apps/web")).unwrap();
    std::os::unix::fs::symlink(
        trunk.path().join("node_modules"),
        w.path().join("node_modules"),
    )
    .unwrap();
    for command in [
        "pnpm test",
        "pnpm exec vitest run",
        "(cd apps/web && pnpm test)",
        "cd apps/web; pnpm run verify",
    ] {
        let out = guard(w.path(), command);
        assert!(
            refused(&out, "node_modules/.bin/vitest"),
            "{command:?}: {out:?}"
        );
    }
    for command in [
        "node_modules/.bin/vitest run",
        "npm_config_verify_deps_before_run=false node scripts/verify.mjs",
    ] {
        assert!(passes(&guard(w.path(), command)), "{command:?}");
    }

    // A main checkout's node_modules, even a linked one, passes.
    let own = Scratch::new("guard-bash-pnpm-own");
    std::fs::create_dir(own.path().join(".git")).unwrap();
    std::fs::create_dir_all(own.path().join("node_modules")).unwrap();
    std::fs::create_dir_all(own.path().join("apps/web")).unwrap();
    std::os::unix::fs::symlink(
        own.path().join("node_modules"),
        own.path().join("apps/web/node_modules"),
    )
    .unwrap();
    for command in ["pnpm test", "pnpm -C apps/web test", "pnpm install"] {
        assert!(passes(&guard(own.path(), command)), "{command:?}");
    }
    assert!(refused(
        &guard(own.path(), &format!("pnpm -C {} test", w.path().display())),
        "node_modules/.bin/vitest"
    ));
}

#[test]
fn turbo_where_node_modules_links_out_of_the_worktree_is_refused() {
    // palmshop m20: `node_modules/.bin/turbo run test lint` in a linked
    // worktree ran `pnpm install` over the trunk's node_modules.
    let trunk = Scratch::new("guard-bash-turbo-trunk");
    std::fs::create_dir_all(trunk.path().join("node_modules")).unwrap();
    let w = Scratch::new("guard-bash-turbo");
    std::fs::write(w.path().join(".git"), "gitdir: /elsewhere\n").unwrap();
    std::fs::create_dir_all(w.path().join("apps/web")).unwrap();
    std::os::unix::fs::symlink(
        trunk.path().join("node_modules"),
        w.path().join("node_modules"),
    )
    .unwrap();
    for command in [
        "node_modules/.bin/turbo run test lint typecheck fmt:check",
        "turbo run build --filter=web",
        "npx turbo run test",
        "cd apps/web && ../../node_modules/.bin/turbo test",
    ] {
        let out = guard(w.path(), command);
        assert!(refused(&out, "each tool by path"), "{command:?}: {out:?}");
    }
    for command in [
        "node_modules/.bin/tsc -b",
        "grep -n turbo package.json",
        "node_modules/.bin/vitest run",
    ] {
        assert!(passes(&guard(w.path(), command)), "{command:?}");
    }

    // The main checkout runs turbo as it likes.
    let own = Scratch::new("guard-bash-turbo-own");
    std::fs::create_dir(own.path().join(".git")).unwrap();
    std::fs::create_dir_all(own.path().join("node_modules")).unwrap();
    assert!(passes(&guard(
        own.path(),
        "node_modules/.bin/turbo run test"
    )));
}

fn guard_edit(tool: &str, path: &Path) -> Output {
    let key = if tool == "NotebookEdit" {
        "notebook_path"
    } else {
        "file_path"
    };
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": { key: path },
        "cwd": "/",
    });
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", "edit"])
        .env("WORKFLOW_MEM", "/nonexistent/mem")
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

const EDIT_HELD: &str = "an edit while this checkout's suite runs";

#[test]
fn an_edit_or_write_while_the_checkouts_suite_runs_is_refused() {
    for words in ["cargo test -q", "bash tests/run.sh"] {
        let w = Scratch::new("guard-edit-suite");
        let repo = repo(&w);
        let elsewhere = w.mkdir("elsewhere");
        let _suite = Suite::run(&repo, words);
        for (tool, path) in [
            ("Edit", repo.join("src/lib.rs")),
            ("Write", repo.join("new/file.rs")),
            ("NotebookEdit", repo.join("a.ipynb")),
        ] {
            let out = guard_edit(tool, &path);
            assert!(refused(&out, EDIT_HELD), "{words} {tool}: {out:?}");
        }
        assert!(passes(&guard_edit("Write", &elsewhere.join("notes.md"))));
    }
}

#[test]
fn an_edit_passes_when_no_suite_runs() {
    let w = Scratch::new("guard-edit-idle");
    let repo = repo(&w);
    assert!(passes(&guard_edit("Edit", &repo.join("src/lib.rs"))));
}

const WRITE_HELD: &str = "a write into this checkout while its suite runs";

/// A repo with tests/t.sh tracked and target/ ignored.
fn repo_with_tests(w: &Scratch) -> PathBuf {
    let repo = repo(w);
    std::fs::create_dir_all(repo.join("tests")).unwrap();
    std::fs::write(repo.join("tests/t.sh"), "a\n").unwrap();
    std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
    git(&repo, &["add", "tests/t.sh", ".gitignore"]);
    repo
}

#[test]
fn a_write_into_the_checkout_while_its_suite_runs_is_refused() {
    let w = Scratch::new("guard-bash-write");
    let repo = repo_with_tests(&w);
    let _suite = Suite::run(&repo, "cargo test -q");
    for command in [
        "cat >> tests/t.sh <<'EOF'\nx\nEOF",
        "echo x > tests/t.sh",
        "echo x >tests/new.sh",
        "printf x 2>&1 >>tests/t.sh",
        "echo x >| tests/t.sh",
        "echo x &> tests/t.sh",
        "sed -i 's/a/b/' tests/t.sh",
        "cd tests && sed -i.bak s/a/b/ t.sh",
        "sed --in-place s/a/b/ tests/t.sh",
        "python3 - <<'EOF'\nprint(1)\nEOF",
    ] {
        let out = guard(&repo, command);
        assert!(refused(&out, WRITE_HELD), "{command:?}: {out:?}");
    }
}

#[test]
fn a_write_that_leaves_the_checkout_or_is_ignored_passes_while_its_suite_runs() {
    let w = Scratch::new("guard-bash-write-passes");
    let repo = repo_with_tests(&w);
    let _suite = Suite::run(&repo, "cargo test -q");
    for command in [
        "echo x > /dev/null",
        // A duplication is no target. (Not `cargo test`: the scratch repo is
        // under /tmp, where another rule refuses cargo.)
        "ls 2>&1 | tail",
        "echo x > \"$d/notes\"",
        "echo x > /tmp/elsewhere.txt",
        "echo x > target/out.txt",
        "echo x > .git/note",
        "python3 -c 'print(1)'",
        "python3 script.py",
        "sed -n 1,5p tests/t.sh",
        "sed 's/a/b/' tests/t.sh > /tmp/o",
    ] {
        let out = guard(&repo, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_write_passes_when_no_suite_runs() {
    let w = Scratch::new("guard-bash-write-idle");
    let repo = repo_with_tests(&w);
    for command in ["echo x > tests/t.sh", "sed -i s/a/b/ tests/t.sh"] {
        let out = guard(&repo, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_suite_in_a_linked_worktree_does_not_hold_back_a_write_in_the_main_checkout() {
    let w = Scratch::new("guard-bash-write-worktree");
    let repo = repo_with_tests(&w);
    git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            "init",
        ],
    );
    let linked = repo.join(".claude/worktrees/w");
    git(
        &repo,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "-b", "w"],
    );
    let _suite = Suite::run(&linked, "cargo test -q");
    let out = guard(&repo, "echo x > tests/t.sh");
    assert!(passes(&out), "{out:?}");
    let out = guard(&linked, "echo x > tests/t.sh");
    assert!(refused(&out, WRITE_HELD), "{out:?}");
}

/// A mem that writes the folder it runs in and its words to mem.log in
/// `w`, then runs `then`.
fn fake_mem(w: &Scratch, then: &str) -> PathBuf {
    let log = w.at("mem.log");
    w.script(
        "bin/mem",
        &format!(
            "printf '%s|%s\\n' \"$(pwd -P)\" \"$*\" >>'{}'\n{then}",
            log.display()
        ),
    )
}

/// `workflow guard <check>` fed `input`, with `mem` in the place of mem.
fn guard_with_mem(check: &str, input: serde_json::Value, mem: &Path) -> Output {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["guard", check])
        .env("WORKFLOW_MEM", mem)
        .env("HOME", "/nonexistent")
        .env("WORKFLOW_PROC", "/nonexistent")
        .env("WORKFLOW_DF", "true")
        .env("WORKFLOW_QUOTA", "true")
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

fn bash_input(cwd: &Path, command: &str) -> serde_json::Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": cwd,
    })
}

fn logged(w: &Scratch) -> Vec<String> {
    if !w.has("mem.log") {
        return Vec::new();
    }
    w.read("mem.log").lines().map(str::to_string).collect()
}

#[test]
fn a_guard_bash_refusal_writes_one_line_and_a_pass_writes_none() {
    let w = Scratch::new("guard-bash-record");
    let mem = fake_mem(&w, "exit 0");
    let cwd = w.mkdir("app");
    let out = guard_with_mem("bash", bash_input(&cwd, "git status"), &mem);
    assert!(passes(&out), "{out:?}");
    assert_eq!(logged(&w), Vec::<String>::new());
    let out = guard_with_mem("bash", bash_input(&cwd, "pkill -f vitest"), &mem);
    assert!(refused(&out, "kill -TERM"), "{out:?}");
    let app = cwd.canonicalize().unwrap();
    assert_eq!(
        logged(&w),
        [format!(
            "{}|log guard bash refused: pkill -f vitest",
            app.display()
        )]
    );
}

#[test]
fn a_guard_bash_refusal_keeps_its_answer_when_mem_fails() {
    let w = Scratch::new("guard-bash-record-fails");
    let mem = fake_mem(&w, "echo 'mem: store down' >&2; exit 1");
    let cwd = w.mkdir("app");
    let out = guard_with_mem("bash", bash_input(&cwd, "pkill -f vitest"), &mem);
    assert!(refused(&out, "kill -TERM"), "{out:?}");
}

#[test]
fn a_guard_edit_refusal_logs_the_path_from_the_cwd() {
    let w = Scratch::new("guard-edit-record");
    let mem = fake_mem(&w, "exit 0");
    let repo = repo(&w);
    let _suite = Suite::run(&repo, "cargo test -q");
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Edit",
        "tool_input": { "file_path": repo.join("src/a.rs") },
        "cwd": repo,
    });
    let out = guard_with_mem("edit", input, &mem);
    assert!(refused(&out, EDIT_HELD), "{out:?}");
    let at = repo.canonicalize().unwrap();
    assert_eq!(
        logged(&w),
        [format!("{}|log guard edit refused: src/a.rs", at.display())]
    );
}

#[test]
fn a_guard_agent_refusal_logs_the_calls_description() {
    let w = Scratch::new("guard-agent-record");
    let mem = fake_mem(&w, "exit 0");
    let cwd = w.mkdir("app");
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Agent",
        "tool_input": {
            "description": "t3 build the composer",
            "subagent_type": "implementer",
            "prompt": "GOAL  x\nVERIFY  node_modules/.bin/vitest run a.test.ts\nSTOP  y",
        },
        "cwd": cwd,
    });
    let out = guard_with_mem("agent", input, &mem);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let app = cwd.canonicalize().unwrap();
    assert_eq!(
        logged(&w),
        [format!(
            "{}|log guard agent refused: t3 build the composer",
            app.display()
        )]
    );
}

#[test]
fn a_commit_subject_over_72_characters_is_refused_before_any_hook() {
    let w = Scratch::new("guard-bash-subject");
    let repo = repo(&w);
    let s73 = "a".repeat(73);
    let s82 = "b".repeat(82);
    std::fs::write(repo.join("msg.txt"), format!("{s82}\n\nWhy it changed.\n")).unwrap();
    let out = guard(&repo, &format!("git commit -m \"{s73}\""));
    assert!(refused(&out, "73 characters, 72 at most"), "{out:?}");
    for command in [
        "git commit -F msg.txt".to_string(),
        format!("git commit -q -F - <<'EOF'\n{s82}\n\nWhy it changed.\nEOF"),
        format!("git commit -am '{s82}' -- a.txt"),
        format!("git commit --message={s82}"),
        format!("git -C {} commit -F msg.txt", repo.display()),
        format!("git commit -m \"$(cat <<'EOF'\n{s82}\n\nWhy.\nEOF\n)\""),
    ] {
        let out = guard(&repo, &command);
        assert!(
            refused(&out, "82 characters, 72 at most"),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn a_commit_subject_of_72_characters_or_none_given_passes() {
    let w = Scratch::new("guard-bash-subject-ok");
    let repo = repo(&w);
    let s72 = "a".repeat(72);
    let long = "c".repeat(90);
    for command in [
        format!("git commit -m \"{s72}\""),
        format!("git commit -m \"{s72}\" -m \"{long}\""),
        format!("git commit -q -F - <<'EOF'\nKeep the cart\n\n{long}\nEOF"),
        format!("git commit -m \"$(cat <<'EOF'\nKeep the cart\n\n{long}\nEOF\n)\""),
        "git commit".to_string(),
        "git commit --amend --no-edit".to_string(),
        "git commit -F missing.txt".to_string(),
        format!("echo '{long}' | git commit -F -"),
    ] {
        let out = guard(&repo, &command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

/// A test, typecheck or lint run: a script at `program` under the scratch,
/// run with `args` from `cwd`, so /proc shows `sh <program> <args>` the way
/// node shows `node .../vitest.mjs run`. It dies with the test.
struct Checker(std::process::Child);

impl Checker {
    fn run(w: &Scratch, program: &str, args: &[&str], cwd: &Path) -> Checker {
        let script = w.script(program, "#!/bin/sh\nsleep 30\n");
        let child = std::process::Command::new(script)
            .args(args)
            .current_dir(cwd)
            .spawn()
            .unwrap();
        Checker(child)
    }
}

impl Drop for Checker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const MOVES_HEAD: [&str; 4] = [
    "git commit -m x",
    "git merge other",
    "git rebase main",
    "git checkout other",
];

/// The checks of the lessons of 2026-12-02 and 12-03, each run from the
/// checkout: a commit, a merge, a rebase or a branch checkout there moves
/// HEAD under it.
const CHECKS: [(&str, &[&str]); 5] = [
    ("repo/node_modules/.bin/vitest", &["run"]),
    ("bin/pnpm", &["run", "test"]),
    ("bin/composer", &["test"]),
    ("repo/node_modules/.bin/tsc", &["-b"]),
    ("repo/node_modules/.bin/oxlint", &[]),
];

#[test]
fn head_does_not_move_while_a_check_runs_from_the_checkout() {
    for (program, args) in CHECKS {
        let w = Scratch::new("guard-bash-check");
        let repo = repo(&w);
        let _check = Checker::run(&w, program, args, &repo);
        for command in MOVES_HEAD.into_iter().chain(["git switch other"]) {
            let out = guard(&repo, command);
            assert!(refused(&out, HELD), "{program} {command:?}: {out:?}");
        }
        for command in ["git checkout -- a.txt", "git status", "git log -1"] {
            let out = guard(&repo, command);
            assert!(passes(&out), "{program} {command:?}: {out:?}");
        }
    }
}

#[test]
fn head_moves_with_no_check_here_or_only_a_watcher() {
    let w = Scratch::new("guard-bash-check-idle");
    let repo = repo(&w);
    let elsewhere = w.mkdir("elsewhere");
    git(&elsewhere, &["init", "-q"]);
    for command in MOVES_HEAD {
        assert!(passes(&guard(&repo, command)), "{command:?}");
    }
    // A check from another checkout, and a watcher here, which never ends.
    let _other = Checker::run(
        &w,
        "elsewhere/node_modules/.bin/vitest",
        &["run"],
        &elsewhere,
    );
    let _watch = Checker::run(&w, "repo/node_modules/.bin/vitest", &["--watch"], &repo);
    for command in MOVES_HEAD {
        let out = guard(&repo, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

/// A machine as the whole-suite rule reads it, under `w`: `proc` stands in
/// for /proc with `mem_kb` of memory available, and `bin/df` says `tmp_kb`
/// are free in /tmp.
fn machine(w: &Scratch, mem_kb: u64, tmp_kb: u64) {
    w.put(
        "proc/meminfo",
        &format!("MemTotal: 16000000 kB\nMemFree: 1000 kB\nMemAvailable: {mem_kb} kB\n"),
    );
    w.script(
        "bin/df",
        &format!(
            "#!/bin/sh\nprintf 'Filesystem 1024-blocks Used Available Capacity Mounted on\\ntmpfs 99999999 1 {tmp_kb} 1%% /tmp\\n'\n"
        ),
    );
}

fn on(w: &Scratch, cwd: &Path, command: &str) -> Output {
    guard_machine(cwd, &w.at("home"), &w.at("proc"), &w.at("bin/df"), command)
}

/// A gigabyte in the kB that /proc/meminfo and df count in.
const GB: u64 = 1024 * 1024;

const WHOLE: [&str; 7] = [
    "pnpm run test",
    "bash tests/run.sh",
    "bash tests/suite.sh",
    "pnpm turbo run test lint typecheck fmt:check",
    "node_modules/.bin/vitest run",
    "composer test",
    "workflow turn verify",
];

const TARGETED: [&str; 5] = [
    "workflow turn take",
    "node_modules/.bin/vitest run a.test.ts",
    "pnpm test src/a.test.ts",
    "bash tests/run.sh t143",
    "node_modules/.bin/vitest run -t 'keeps the cart'",
];

/// A machine's state by name, how to make it, and what its refusal says.
type State<'a> = (&'a str, Box<dyn Fn() + 'a>, String);

/// Each state of the machine the lessons of 2026-11-21, 12-06, 12-08 and
/// 12-11 met a whole suite in, and what the refusal must name.
#[test]
fn a_whole_suite_waits_for_a_quiet_machine_and_a_targeted_run_does_not() {
    let w = Scratch::new("guard-bash-whole");
    let repo = repo(&w);
    let other = w.mkdir("other");
    let walk = w.at("home/.cache/palmshop-m52/walk.log");
    let states: [State; 4] = [
        (
            "another suite",
            Box::new(|| {
                machine(&w, 8 * GB, 8 * GB);
                w.put(
                    "proc/4242/cmdline",
                    "node\0/usr/lib/node_modules/pnpm/bin/pnpm.cjs\0run\0test\0",
                );
                std::os::unix::fs::symlink(&other, w.at("proc/4242/cwd")).unwrap();
            }),
            format!("pid 4242 in {}", other.display()),
        ),
        (
            "memory",
            Box::new(|| machine(&w, 2_202_010, 8 * GB)),
            "2.1 GB available, 3 GB needed".to_string(),
        ),
        (
            "/tmp",
            Box::new(|| machine(&w, 8 * GB, 1_572_864)),
            "1.5 GB free in /tmp, 2 GB needed".to_string(),
        ),
        (
            "a walk",
            Box::new(|| {
                machine(&w, 8 * GB, 8 * GB);
                w.put("home/.cache/palmshop-m52/walk.log", "step 1: passed\n");
            }),
            walk.display().to_string(),
        ),
    ];
    for (state, make, says) in states {
        let _ = std::fs::remove_dir_all(w.at("proc"));
        let _ = std::fs::remove_dir_all(w.at("home"));
        make();
        for command in WHOLE {
            let out = on(&w, &repo, command);
            assert!(refused(&out, &says), "{state} {command:?}: {out:?}");
        }
        for command in TARGETED {
            let out = on(&w, &repo, command);
            assert!(passes(&out), "{state} {command:?}: {out:?}");
        }
    }
}

#[test]
fn a_whole_suite_runs_on_a_quiet_machine_and_beside_an_old_walk() {
    let w = Scratch::new("guard-bash-whole-quiet");
    let repo = repo(&w);
    machine(&w, 8 * GB, 8 * GB);
    w.put("home/.cache/palmshop-m52/walk.log", "step 7: passed\n");
    let touched = std::process::Command::new("touch")
        .args(["-d", "11 minutes ago"])
        .arg(w.at("home/.cache/palmshop-m52/walk.log"))
        .status()
        .unwrap();
    assert!(touched.success());
    // A targeted run and a watcher are no whole suite.
    w.put(
        "proc/77/cmdline",
        "node\0/r/node_modules/vitest/vitest.mjs\0run\0a.test.ts\0",
    );
    std::os::unix::fs::symlink(&repo, w.at("proc/77/cwd")).unwrap();
    w.put(
        "proc/78/cmdline",
        "node\0/r/node_modules/vitest/vitest.mjs\0--watch\0",
    );
    std::os::unix::fs::symlink(&repo, w.at("proc/78/cwd")).unwrap();
    for command in WHOLE {
        let out = on(&w, &repo, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

/// `argv` as the process `pid` of the machine under `w`, a child of `ppid`,
/// in `cwd`.
fn process(w: &Scratch, pid: u32, ppid: u32, cwd: &Path, argv: &[&str]) {
    w.put(&format!("proc/{pid}/cmdline"), &(argv.join("\0") + "\0"));
    w.put(
        &format!("proc/{pid}/status"),
        &format!("Name:\tx\nPid:\t{pid}\nPPid:\t{ppid}\nTracerPid:\t0\n"),
    );
    std::os::unix::fs::symlink(cwd, w.at(&format!("proc/{pid}/cwd"))).unwrap();
}

/// The text Claude Code 2.1.357 hands to `bash -c` for a Bash call of
/// `command`: the call stands quoted in an `eval`, after its own set-up.
fn session_shell(command: &str) -> String {
    include_str!("fixtures/session-shell.txt")
        .trim_end()
        .replace("COMMAND", &command.replace('\'', "'\"'\"'"))
}

/// Its log named beside it, a suite was one test file to the guard: the
/// redirect's words read as a path.
#[test]
fn a_whole_suite_that_logs_to_a_file_is_still_whole() {
    let w = Scratch::new("guard-bash-whole-log");
    let repo = repo(&w);
    machine(&w, 8 * GB, 8 * GB);
    process(&w, 4242, 1, w.path(), &["bash", "tests/run.sh"]);
    for whole in WHOLE {
        for log in [
            "> v.log 2>&1",
            ">v.log 2>&1; rc=$?; exit $rc",
            "&> v.log",
            "2>&1 | tee v.log",
            "< /dev/null >> v.log",
            "2> err.log",
        ] {
            let command = format!("{whole} {log}");
            let out = on(&w, &repo, &command);
            assert!(refused(&out, "pid 4242"), "{command:?}: {out:?}");
        }
    }
    for targeted in TARGETED {
        let command = format!("{targeted} > v.log 2>&1");
        let out = on(&w, &repo, &command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

/// palmshop m58 started its baseline 8 seconds after m56's `turn verify`,
/// whose build ran and whose tests did not yet.
#[test]
fn a_suite_that_still_builds_holds_another_back() {
    let w = Scratch::new("guard-bash-building");
    let repo = repo(&w);
    let other = w.mkdir("other");
    let building = "pnpm run build && pnpm run test";
    let own = session_shell("cd app && pnpm run build && pnpm run test > ~/v.log 2>&1");
    let verify = session_shell("workflow turn verify > ~/v.log 2>&1; echo \"exit $?\"");
    let shells: [&[&str]; 8] = [
        &["workflow", "turn", "verify"],
        &["/home/me/.local/bin/workflow", "turn", "verify"],
        &["timeout", "5400", "workflow", "turn", "verify"],
        &["bash", "-c", building],
        &["/bin/sh", "-lc", building],
        &["/bin/bash", "-c", "-l", building],
        &["/bin/bash", "-c", &own],
        &["/bin/bash", "-c", &verify],
    ];
    for argv in shells {
        let _ = std::fs::remove_dir_all(w.at("proc"));
        machine(&w, 8 * GB, 8 * GB);
        process(&w, 4242, 1, &other, argv);
        let says = format!("pid 4242 in {}", other.display());
        for command in WHOLE {
            let out = on(&w, &repo, command);
            assert!(refused(&out, &says), "{argv:?} {command:?}: {out:?}");
        }
        let out = on(&w, &repo, "pnpm test src/a.test.ts");
        assert!(passes(&out), "{argv:?}: {out:?}");
    }
}

/// Claude Code's shell holds the whole text of its command, so one that
/// waits for a suite, reads its log or writes about it names one too.
#[test]
fn a_shell_that_only_names_a_suite_holds_nothing() {
    let w = Scratch::new("guard-bash-naming");
    let repo = repo(&w);
    for text in [
        "until grep -q \"turn verify exit\" v.log; do sleep 15; done",
        "while pgrep -x 'pnpm run test'; do sleep 15; done; tail -3 v.log",
        "grep -rn 'pnpm run test' docs; echo pnpm run test",
        "cat > notes.md <<'EOF'\npnpm run build && pnpm run test\nworkflow turn verify\nEOF",
        "git commit -m 'Say that pnpm run test needs it'",
        "pnpm run build && pnpm test src/a.test.ts > v.log 2>&1",
        "workflow turn take",
        "ssh mini 'pnpm run test'",
    ] {
        let real = session_shell(text);
        let shells: [&[&str]; 2] = [&["/bin/bash", "-c", &real], &["bash", "-c", text]];
        for argv in shells {
            let _ = std::fs::remove_dir_all(w.at("proc"));
            machine(&w, 8 * GB, 8 * GB);
            process(&w, 4242, 1, &repo, argv);
            for command in WHOLE {
                let out = on(&w, &repo, command);
                assert!(passes(&out), "{argv:?} {command:?}: {out:?}");
            }
        }
    }
}

/// A shell that waits for something else first runs nothing yet. The one that
/// waits for the walk turn held back the very verify whose end it waits for,
/// so neither went on, and two that try again once the other ends waited on
/// each other. Its suite shows as a process once it starts, and so does a run
/// whose files a `$( )` names, which the text cannot show.
#[test]
fn a_shell_that_waits_holds_nothing_by_its_text() {
    let w = Scratch::new("guard-bash-waiting");
    let repo = repo(&w);
    for text in [
        "while ! workflow turn take; do sleep 120; done; workflow turn verify > v.log 2>&1",
        "timeout 1500 bash -c 'while pidof qemu-system-x86_64; do sleep 5; done'; date; pnpm run test --project speed",
        "busy() { pgrep -x qemu || pgrep -x vitest; }\nwhile busy; do sleep 5; done\npnpm run test",
        "for i in $(seq 1 120); do [ -e go ] && break; sleep 20; done; node_modules/.bin/vitest run --project unit",
        "sleep 600; pnpm run build && pnpm run test",
        "while :; do bash tests/suite.sh > v.log 2>&1; [ $? = 2 ] || break; tail --pid=\"$p\" -f /dev/null; done",
        "tail --pid=4711 -f /dev/null; pnpm run test > v.log 2>&1",
        "node_modules/.bin/vitest run $(git diff --name-only main | grep test.ts) > v.log 2>&1",
    ] {
        let real = session_shell(text);
        let _ = std::fs::remove_dir_all(w.at("proc"));
        machine(&w, 8 * GB, 8 * GB);
        process(&w, 4242, 1, &repo, &["/bin/bash", "-c", &real]);
        for command in WHOLE {
            let out = on(&w, &repo, command);
            assert!(passes(&out), "{text:?} {command:?}: {out:?}");
        }
    }
}

/// tests/suite.sh asks the guard from inside its own run, below the shell and
/// the `turn verify` that started it. Those are not another suite, nor is the
/// copy bash makes of that shell for a second job; an unrelated one is.
#[test]
fn a_run_that_asks_from_inside_itself_is_not_held_by_its_own_parents() {
    let w = Scratch::new("guard-bash-own");
    let repo = repo(&w);
    machine(&w, 8 * GB, 8 * GB);
    let own = session_shell("workflow turn verify > v.log 2>&1 & while sleep 60; do date; done");
    let shell = ["/bin/bash", "-c", &own];
    let me = std::process::id();
    process(&w, me, 5003, &repo, &["bash", "tests/suite.sh"]);
    process(
        &w,
        5003,
        5002,
        &repo,
        &["bash", "-c", "bash tests/suite.sh"],
    );
    process(&w, 5002, 5001, &repo, &["workflow", "turn", "verify"]);
    process(&w, 5001, 5000, &repo, &shell);
    process(&w, 5004, 5001, &repo, &shell);
    process(&w, 5000, 1, &repo, &["claude", "-n", "p-m1"]);
    for command in WHOLE {
        let out = on(&w, &repo, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
    // Another shell of the same session runs a suite of its own.
    process(&w, 6001, 5000, &repo, &["bash", "-c", "pnpm run test"]);
    for command in WHOLE {
        let out = on(&w, &repo, command);
        assert!(refused(&out, "pid 6001"), "{command:?}: {out:?}");
    }
}

const WALK_LOGS: [&str; 3] = [
    "home/.cache/p-m1/walk.log",
    "home/.cache/p-m1/walk/walk.log",
    "home/.cache/p-m1/walk-ios/walk.log",
];

/// Walks write their log in a folder of their own under the run's, and the
/// guard looked one folder above it: palmshop ran suites beside its walks and
/// they went red on time alone.
#[test]
fn a_whole_suite_waits_for_a_walk_whichever_folder_of_the_run_holds_its_log() {
    for log in WALK_LOGS {
        let w = Scratch::new("guard-bash-walk-log");
        let repo = repo(&w);
        machine(&w, 8 * GB, 8 * GB);
        w.put(
            log,
            "1 pass 22:50\n2 pass, the walk ended up on Home 22:52\n",
        );
        age(&w.at(log), 1);
        for command in ["pnpm run test", "workflow turn verify"] {
            let out = on(&w, &repo, command);
            let says = w.at(log).display().to_string();
            assert!(refused(&out, &says), "{log} {command:?}: {out:?}");
        }
        let out = on(&w, &repo, "pnpm test src/a.test.ts");
        assert!(passes(&out), "{log}: {out:?}");
        age(&w.at(log), 11);
        for command in WHOLE {
            let out = on(&w, &repo, command);
            assert!(passes(&out), "{log} {command:?}: {out:?}");
        }
    }
}

#[test]
fn a_walk_log_that_says_the_walk_ended_holds_nothing_and_hides_no_other() {
    let w = Scratch::new("guard-bash-walk-ended");
    let repo = repo(&w);
    machine(&w, 8 * GB, 8 * GB);
    for end in ["walk ended\n", "walk ended 23:00\n\n", "walk ended"] {
        for log in WALK_LOGS {
            w.put(log, &format!("1 pass 22:50\n{end}"));
        }
        for command in WHOLE {
            let out = on(&w, &repo, command);
            assert!(passes(&out), "{end:?} {command:?}: {out:?}");
        }
    }
    let live = "home/.cache/p-m2/walk/walk.log";
    w.put(live, "walk ended\n1 pass 23:10\n");
    let out = on(&w, &repo, "pnpm run test");
    let says = w.at(live).display().to_string();
    assert!(refused(&out, &says), "{out:?}");
}

/// Sets a file's times `minutes` back, so an edit after it is newer.
fn age(path: &Path, minutes: u32) {
    let done = std::process::Command::new("touch")
        .args(["-d", &format!("{minutes} minutes ago")])
        .arg(path)
        .status()
        .unwrap();
    assert!(done.success());
}

const RELATED: &str = "scripts/related-tests.ts";

/// A solo commit changed the 404 page and ran seven chosen test files; the
/// one that pinned the old page went red in the wave run.
#[test]
fn a_commit_waits_for_the_projects_related_tests_command_to_run_on_the_change() {
    let w = Scratch::new("guard-bash-related");
    let repo = repo(&w);
    w.put("repo/scripts/related-tests.ts", "// prints test files\n");
    w.put("repo/404.html", "gone\n");
    w.put("repo/old.html", "old\n");
    git(&repo, &["add", "."]);
    git(
        &repo,
        &[
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@b.c",
            "commit",
            "-qm",
            "Start",
        ],
    );
    let run = "node scripts/related-tests.ts HEAD";
    let held = |command: &str| {
        let out = guard(&repo, command);
        assert!(refused(&out, RELATED), "{command:?}: {out:?}");
    };
    let free = |command: &str| {
        let out = guard(&repo, command);
        assert!(passes(&out), "{command:?}: {out:?}");
    };

    // Nothing to commit is nothing to run it on.
    free("git commit --amend -m 'Say it better'");
    w.put("repo/404.html", "not here\n");
    held("git commit -am 'Reword the 404 page'");
    held("git add 404.html && git commit -m 'Reword the 404 page'");
    held("git commit -m 'Reword the 404 page' -- 404.html");
    git(&repo, &["add", "404.html"]);
    held("git commit -m 'Reword the 404 page'");
    // Reading the script, or running it elsewhere, is no run on this change.
    free("cat scripts/related-tests.ts");
    held("git commit -m 'Reword the 404 page'");
    // In one call nobody read what it printed.
    held(&format!("{run}; git commit -m 'Reword the 404 page'"));
    held("git commit -m 'Reword the 404 page'");

    age(&repo.join("404.html"), 5);
    free(run);
    free("git commit -m 'Reword the 404 page'");
    free("git commit -am 'Reword the 404 page'");

    // Only what the commit takes counts, not what another session edits.
    std::thread::sleep(std::time::Duration::from_millis(20));
    w.put("repo/notes.log", "theirs\n");
    w.put("repo/old.html", "theirs\n");
    free("git add 404.html && git commit -m 'Reword the 404 page' -- 404.html");
    free("git add 404.html && git commit -m 'Reword the 404 page'");
    free("git commit -m\"Reword a page\"");
    held("git add old.html && git commit -m 'Reword the old page'");
    held("git add -A && git commit -m 'Reword every page'");
    held("git commit -m 'Reword the old page' -- old.html > ~/c.log 2>&1");
    git(&repo, &["checkout", "-q", "--", "old.html"]);

    // An edit after the run, and a file removed after it, want another.
    std::thread::sleep(std::time::Duration::from_millis(20));
    w.put("repo/404.html", "nowhere\n");
    git(&repo, &["add", "404.html"]);
    held("git commit -m 'Reword the 404 page'");
    free(run);
    free("git commit -m 'Reword the 404 page'");
    std::thread::sleep(std::time::Duration::from_millis(20));
    git(&repo, &["rm", "-q", "old.html"]);
    held("git commit -m 'Drop the old page'");

    // From another folder, the script's own checkout counts, whatever runs it.
    w.put("repo/scripts/related-tests.json", "{}\n");
    for run in [
        "(cd repo && node scripts/related-tests.ts)",
        "cd repo && pnpm tsx scripts/related-tests.ts HEAD",
        "cd repo && node --import tsx scripts/related-tests.ts",
        "cd repo && bun run scripts/related-tests.ts",
    ] {
        let _ = std::fs::remove_file(repo.join(".git/related-tests-ran"));
        let commit = "git -C repo commit -m 'Drop the old page'";
        assert!(refused(&guard(w.path(), commit), RELATED), "{run}");
        assert!(passes(&guard(w.path(), run)), "{run}");
        assert!(passes(&guard(w.path(), commit)), "{run}");
    }
}

#[test]
fn a_subagents_commit_and_one_in_a_project_without_the_command_run() {
    let w = Scratch::new("guard-bash-related-none");
    let repo = repo(&w);
    w.put("repo/a.ts", "1\n");
    git(&repo, &["add", "a.ts"]);
    let out = guard(&repo, "git commit -m 'Add a'");
    assert!(passes(&out), "{out:?}");
    // The orchestrator lists them for a subagent's branch before it lands.
    w.put("repo/scripts/related-tests.ts", "// prints test files\n");
    let out = guard_as(&repo, "implementer", "git commit -m 'Add a'");
    assert!(passes(&out), "{out:?}");
}

/// `bin/quota` and `bin/du` as they print for a user with `left_kb` of a 6 GB
/// quota on /tmp left, 3.3 GB of it held by one project's sessions.
fn quota(w: &Scratch, left_kb: u64) {
    let limit = 6 * GB;
    let used = limit - left_kb;
    // Over its quota, a user's blocks carry a star and quota exits 1.
    w.script(
        "bin/quota",
        &format!(
            "echo 'Disk quotas for user me (uid 1000): '\n\
             echo '     Filesystem  blocks   quota   limit   grace   files   quota   limit   grace'\n\
             echo '          tmpfs {used}* {limit} {limit}       0    3507       0       0       0'\nexit 1\n"
        ),
    );
    w.script(
        "bin/du",
        "printf '%s\\t%s\\n' 40 /tmp/claude-1000/-shop/a 3460300 /tmp/claude-1000/-shop \\\n\
         1048576 /tmp/claude-1000/-docs 4508876 /tmp/claude-1000 900000 /tmp/checkout-x \\\n\
         12 /tmp/checkout-x/src 100 /tmp/small 5408988 /tmp",
    );
}

/// What the guard tells the agent beside the result of a call it lets run.
fn told(out: &Output) -> String {
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    if out.stdout.is_empty() {
        return String::new();
    }
    let said: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let said = &said["hookSpecificOutput"];
    assert_eq!(said["hookEventName"], "PreToolUse", "{out:?}");
    // A decision would settle the permission the call still needs.
    assert!(said.get("permissionDecision").is_none(), "{out:?}");
    said["additionalContext"].as_str().unwrap().to_string()
}

/// A suite that had passed went red in six files with SQLITE_IOERR_WRITE,
/// and df showed room: the user's quota was full of other sessions' scratch.
#[test]
fn a_test_run_with_little_of_the_tmp_quota_left_is_told_so() {
    let w = Scratch::new("guard-bash-quota");
    let repo = repo(&w);
    machine(&w, 8 * GB, 8 * GB);
    quota(&w, GB + GB / 2);
    for command in [
        "pnpm test:slow",
        "pnpm --filter @ebdfy/api test:slow",
        "node_modules/.bin/vitest run a.test.ts",
        "cargo test --target-dir /r/target --test guard_bash > ~/.cache/t.log 2>&1",
        "bash tests/suite.sh",
        "bash tests/run.sh t143",
        "TMPDIR=/tmp/mine composer test -- --filter=cart",
        "workflow turn verify",
    ] {
        let said = told(&on(&w, &repo, command));
        for part in ["1.5 GB", "6.0 GB", "TMPDIR"] {
            assert!(said.contains(part), "{command:?} lacks {part}: {said}");
        }
        let largest = "3.3 GB /tmp/claude-1000/-shop, 1.0 GB /tmp/claude-1000/-docs, \
                       0.9 GB /tmp/checkout-x";
        assert!(said.contains(largest), "{command:?}: {said}");
        assert!(!said.contains("/tmp/small"), "{command:?}: {said}");
    }
    for command in [
        "ls",
        "pnpm run typecheck",
        "node_modules/.bin/vitest --watch",
        "grep -rn 'pnpm test' .",
        "TMPDIR=~/.cache/w1 pnpm test:slow",
        "export TMPDIR=/dev/shm/mine; pnpm test:slow",
    ] {
        assert_eq!(told(&on(&w, &repo, command)), "", "{command:?}");
    }

    quota(&w, 2 * GB);
    assert_eq!(told(&on(&w, &repo, "pnpm test:slow")), "");
    // No quota on this machine, or no tool that reads one.
    w.script(
        "bin/quota",
        "echo 'Disk quotas for user me (uid 1000): none'\n",
    );
    assert_eq!(told(&on(&w, &repo, "pnpm test:slow")), "");
    std::fs::remove_file(w.at("bin/quota")).unwrap();
    assert_eq!(told(&on(&w, &repo, "pnpm test:slow")), "");
}

#[test]
fn a_listing_of_the_whole_environment_is_refused() {
    // d1's dogfooder ran `export -n` by mistake and its transcript took the
    // messaging token and the Google client secret.
    let w = Scratch::new("guard-bash-env");
    for command in [
        "env",
        "printenv",
        "export -p",
        "export -n",
        "export",
        "set",
        "env | grep -i token",
        "sudo env",
        "env -i",
        "env FOO=1",
        "declare -p",
        "cd /tmp; printenv | sort",
        // A redirection is no name, so these list as the bare forms do.
        "export 2>&1",
        "env 2>/dev/null | sort",
        "set 2> err.txt",
        "printenv >&2",
        "env > /dev/stdout",
        // A line handed to a shell runs as if typed.
        "bash -c export",
        "timeout 5 sh -lc 'cd /tmp; env'",
        // The kernel's copy of a process's environment.
        "cat /proc/self/environ",
        "tr '\\0' '\\n' </proc/1234/environ",
        "xargs -0 -n1 < /proc/$pid/environ",
    ] {
        for out in [
            guard(w.path(), command),
            guard_as(w.path(), "dogfooder", command),
        ] {
            assert!(refused(&out, "printenv <NAME>"), "{command:?}: {out:?}");
        }
    }
}

#[test]
fn one_variable_by_name_and_a_command_under_env_run() {
    let w = Scratch::new("guard-bash-env-ok");
    for command in [
        "printenv HOME",
        "env FOO=1 make build",
        "env -i PATH=/usr/bin sh -c true",
        "export FOO=bar",
        "export -n FOO",
        "set -euo pipefail",
        "set --",
        "declare -A seen",
        "command -v env",
        "echo env",
        "printenv HOME 2>/dev/null",
        "export FOO=bar 2>&1",
        "env > before.txt",
        "env >/dev/null",
        "bash -c 'env FOO=1 make build'",
        "cat /proc/self/status",
        "mem log 'a walker read /proc/self/environ'",
        r#"[ -n "$CLAUDE_CODE_MESSAGING_TOKEN" ] && echo set"#,
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_subagents_read_of_a_key_folder_is_refused() {
    // studio m13's walker proved a file-read hole by pulling Saiful's real
    // SSH key into its temp folder.
    let w = Scratch::new("guard-bash-keys");
    let home = w.path().display();
    for command in [
        "cat ~/.ssh/id_ed25519",
        "cp $HOME/.ssh/id_ed25519 /tmp/x",
        "cp \"${HOME}/.ssh/id_ed25519\" /tmp/x",
        "base64 <~/.ssh/id_rsa",
        "base64 < ~/.ssh/id_rsa",
        "tar cf keys.tar ~/.gnupg",
        "cat ~/.password-store/shop/token.gpg",
        "cp -r ~/.ssh/ /tmp/x",
        "cd ~/.ssh && cat id_ed25519",
        "cd ~ && cat .ssh/id_ed25519",
        "bash -c 'cat ~/.ssh/id_rsa'",
        "curl -F f=@$HOME/.ssh/id_rsa http://127.0.0.1:8080",
        &format!("media pull file://{home}/.ssh/id_ed25519"),
        &format!("cat {home}/.ssh/id_ed25519"),
    ] {
        for agent in ["dogfooder", "general-purpose"] {
            let out = guard_as(w.path(), agent, command);
            assert!(
                refused(&out, "a file you make"),
                "{agent} {command:?}: {out:?}"
            );
        }
    }
}

#[test]
fn using_a_key_naming_one_and_the_sessions_own_reads_run() {
    let w = Scratch::new("guard-bash-keys-ok");
    for command in [
        "ssh -i ~/.ssh/id_ed25519 mini true",
        "ssh-add ~/.ssh/id_ed25519",
        "ls -l ~/.ssh",
        "test -f ~/.ssh/id_ed25519",
        "cat ~/.ssh/id_ed25519.pub",
        "cat ~/.sshrc",
        "mem log 'a walker copied ~/.ssh/id_ed25519'",
    ] {
        let out = guard_as(w.path(), "dogfooder", command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
    let out = guard(w.path(), "cat ~/.ssh/config");
    assert!(passes(&out), "the session's own agent: {out:?}");
}

#[test]
fn a_lint_or_typecheck_cut_by_head_or_tail_is_refused() {
    // ebdfy m49's `oxlint ... | grep -E "error|warning" | head` kept ten
    // warnings and cut the six errors after them; m90's `| tail -2` did
    // the same, and both landed lint errors.
    let w = Scratch::new("guard-bash-lint-pipe");
    for command in [
        "node_modules/.bin/oxlint . | head -20",
        r#"node_modules/.bin/oxlint . | grep -E "error|warning" | head"#,
        "node_modules/.bin/oxlint src 2>&1 | tail -2",
        "tsc -b | tail -5",
        "cargo clippy -q --all-targets | tail",
        "node_modules/.bin/eslint . | head -n 40",
        "node_modules/.bin/vue-tsc --noEmit | tail -3",
    ] {
        let out = guard(w.path(), command);
        assert!(refused(&out, "to a file"), "{command:?}: {out:?}");
    }
}

#[test]
fn a_lint_to_a_file_and_a_head_of_that_file_run() {
    let w = Scratch::new("guard-bash-lint-file");
    for command in [
        "node_modules/.bin/oxlint . > lint.log",
        "head -5 lint.log",
        "tail -20 lint.log",
        "git log --oneline | head -5",
        "node_modules/.bin/oxlint . | grep -c error",
        "node_modules/.bin/oxlint .; tail -3 lint.log",
    ] {
        let out = guard(w.path(), command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
}

#[test]
fn a_package_managers_lint_script_cut_by_tail_is_refused() {
    let w = Scratch::new("guard-bash-lint-script");
    for command in [
        "pnpm lint | tail -5",
        "pnpm --filter @ebdfy/admin lint 2>&1 | tail -20",
        "npm run typecheck | head",
    ] {
        let out = guard(w.path(), command);
        assert!(refused(&out, "to a file"), "{command:?}: {out:?}");
    }
}

/// lathe m56's resume removed walk folders its verify page names, and the
/// 2026-12-12 walk's 24 cited screenshots had to be walked again.
#[test]
fn an_rm_of_a_folder_the_verify_page_names_or_one_holding_it_is_refused() {
    let w = Scratch::new("guard-bash-cited");
    w.put(
        "verify.md",
        "Each round keeps its screenshots in `~/.cache/lathe-m56/shots-nova/`.\n\
         The sandbox: `~/.cache/<project>-<task>/` (made per walk).\n",
    );
    let page = w.at("verify.md");
    let mem = fake_mem(
        &w,
        &format!(
            "if [ \"$1 $2\" = 'wiki verify' ]; then cat '{}'; fi",
            page.display()
        ),
    );
    let cwd = w.mkdir("app");
    for line in [
        "rm -rf ~/.cache/lathe-m56/shots-nova",
        "rm -rf ~/.cache/lathe-m56/shots-nova/",
        "rm -rf ~/.cache/lathe-m56",
        "rm -r $HOME/.cache/lathe-m56/shots-*",
        "ls; rm -rf /nonexistent/.cache/lathe-m56",
    ] {
        let out = guard_with_mem("bash", bash_input(&cwd, line), &mem);
        assert!(refused(&out, "verify names this folder"), "{line}: {out:?}");
    }
    for line in [
        "rm -rf ~/.cache/lathe-m56-walk2",
        "rm ~/.cache/lathe-m56/shots-nova/step-1.png",
        "rm -rf ~/.cache/lathe-m56/shots-lyra",
        "ls ~/.cache/lathe-m56/shots-nova",
    ] {
        let out = guard_with_mem("bash", bash_input(&cwd, line), &mem);
        assert!(passes(&out), "{line}: {out:?}");
    }
}

/// With no verify page, or no mem to read it from, an rm is no business of
/// this rule.
#[test]
fn an_rm_passes_when_there_is_no_verify_page() {
    let w = Scratch::new("guard-bash-cited-none");
    let mem = fake_mem(&w, "exit 1");
    let cwd = w.mkdir("app");
    let out = guard_with_mem(
        "bash",
        bash_input(&cwd, "rm -rf ~/.cache/lathe-m56/shots-nova"),
        &mem,
    );
    assert!(passes(&out), "{out:?}");
}

/// A repo with one commit, and that commit's sha. The commit's dates are
/// fixed, so its sha is too: one whose first 7 characters hold a letter,
/// which the guard must ask git about.
fn committed(w: &Scratch) -> (PathBuf, String) {
    let repo = repo(w);
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .env("GIT_AUTHOR_DATE", "2026-12-18T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-12-18T00:00:00Z")
            .current_dir(&repo)
            .output()
            .unwrap()
    };
    assert!(
        git(&["commit", "-q", "--allow-empty", "-m", "init"])
            .status
            .success()
    );
    let out = git(&["rev-parse", "HEAD"]);
    let sha = String::from_utf8(out.stdout).unwrap().trim().to_string();
    assert!(sha[..7].bytes().any(|b| b.is_ascii_alphabetic()), "{sha}");
    (repo, sha)
}

#[test]
fn a_mem_line_naming_a_commit_the_repo_lacks_is_refused() {
    let w = Scratch::new("guard-bash-sha");
    let (repo, head) = committed(&w);
    let short = &head[..7];
    std::fs::write(repo.join("line.txt"), "landed t2 at deadbeefdeadbeef\n").unwrap();
    for (command, sha) in [
        (
            "mem log \"landed t1 at deadbeefdeadbeef\"".to_string(),
            "deadbeefdeadbeef",
        ),
        (
            format!("mem log \"landed t1 at {short}, then at abcdef1.\""),
            "abcdef1",
        ),
        (format!("mem log \"fixed ({short}, 0123abc)\""), "0123abc"),
        ("mem log \"landed d8b8705/8628ca6\"".to_string(), "d8b8705"),
        (
            format!("mem decide \"keep it, see {short}..fa11ed1\" --by agent"),
            "fa11ed1",
        ),
        (
            "mem finding close 1BADCAFE --by c0ffee12".to_string(),
            "c0ffee12",
        ),
        (
            "mem finding close 1BADCAFE --by=c0ffee12".to_string(),
            "c0ffee12",
        ),
        (
            "mem --project workflow log \"at deadbeefdeadbeef\"".to_string(),
            "deadbeefdeadbeef",
        ),
        (
            "mem log \"$(cat line.txt)\"".to_string(),
            "deadbeefdeadbeef",
        ),
    ] {
        let out = guard(&repo, &command);
        assert!(
            refused(&out, &format!("{sha} is not a commit here")),
            "{command:?}: {out:?}"
        );
    }
}

#[test]
fn a_mem_line_naming_only_real_commits_or_no_sha_passes() {
    let w = Scratch::new("guard-bash-sha-ok");
    let (repo, head) = committed(&w);
    let short = &head[..7];
    for command in [
        format!("mem log \"landed t1 at {short}\""),
        format!("mem log \"landed t1 at {head}.\""),
        format!("mem decide \"built at {short}\" --by agent"),
        format!("mem finding close 1BADCAFE --by {short}"),
        "mem finding close 1BADCAFE --by \"not reproduced: ran the walk\"".to_string(),
        "mem log \"cafe12 and 12345678 and decade1x\"".to_string(),
        "mem log \"dotfiles@3c534429 pins it\"".to_string(),
        "mem log \"dispatched t2 on worktree-agent-afd4d10b00f62dd86\"".to_string(),
        "mem log \"answered #ABCDEF12 and #BADCAFE1\"".to_string(),
        "mem log \"Deadbeef1 DEADBEEF1\"".to_string(),
        "mem decide \"the badge is #ffffff80\" --by agent".to_string(),
        format!("mem log \"a sha256 of {}\"", "ab12".repeat(16)),
        "mem handoff --set \"Next: at deadbeefdeadbeef\"".to_string(),
        "mem finding close 1BADCAFE --note deadbeefdeadbeef --by agent".to_string(),
        "echo \"landed at deadbeefdeadbeef\"".to_string(),
        "mem log \"$(cat missing.txt)\"".to_string(),
    ] {
        let out = guard(&repo, &command);
        assert!(passes(&out), "{command:?}: {out:?}");
    }
    let outside = w.mkdir("plain");
    let out = guard(&outside, "mem log \"landed t1 at deadbeefdeadbeef\"");
    assert!(passes(&out), "outside a repo: {out:?}");
}
