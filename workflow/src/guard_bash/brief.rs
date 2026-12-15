//! `workflow guard agent`: an implementer's brief whose VERIFY names no lint
//! lands code the trunk then has to clean (palmshop m19 t3 brought four
//! lint errors, as a brief had on 2026-11-02).

use std::path::Path;

use super::by_path;
use super::pnpm::runs_pnpm;
use crate::shell;

const NO_LINT: &str = "workflow guard refused this on purpose: this implementer brief's VERIFY names no lint, so its commits can land lint errors on the trunk.";

/// The refusal of `prompt`, a brief whose VERIFY names no lint: the shape
/// the guard reads and what it read there, so the orchestrator fixes the
/// brief instead of probing the guard (londoncgrocery m6 spent ten minutes).
pub fn no_lint_refusal(prompt: &str) -> String {
    let read = if has_verify(prompt) {
        let lines: Vec<&str> = verify_lines(prompt)
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect();
        if lines.is_empty() {
            "Here VERIFY holds no line at all.".to_string()
        } else {
            format!("Here it read under VERIFY:\n{}", lines.join("\n"))
        }
    } else {
        let near = prompt
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("VERIFY"));
        match near {
            Some(line) => format!(
                "Here no line starts with the word VERIFY standing alone: \"{line}\" does not count."
            ),
            None => "Here no line starts with the word VERIFY.".to_string(),
        }
    };
    format!(
        "{NO_LINT}\n\
         It reads VERIFY as a line that starts with the word VERIFY, then one command per line up to the next heading ({}), \
         and counts a line holding one of: {}. Commands kept in another section do not count.\n\
         {read}\n\
         End VERIFY with the app's lint and format, as in `node_modules/.bin/oxlint <dir>` or `cargo clippy -q --all-targets -- -D warnings`.",
        HEADINGS.join(", "),
        LINTS.join(", ")
    )
}

/// Whether a line of `prompt` starts with the word VERIFY.
fn has_verify(prompt: &str) -> bool {
    prompt
        .lines()
        .any(|line| line.split_whitespace().next() == Some("VERIFY"))
}

/// The headings an orchestrator's brief is written under.
const HEADINGS: &[&str] = &[
    "GOAL",
    "SCOPE",
    "SETUP",
    "CONTEXT",
    "ACCEPTANCE",
    "VERIFY",
    "STOP",
];

/// The words a lint command holds: oxlint, eslint and `pnpm lint` all say
/// lint.
const LINTS: &[&str] = &["lint", "clippy", "biome", "ruff", "shellcheck"];

/// Whether `prompt`, an implementer's brief, has a VERIFY section that
/// names a lint.
pub fn verify_names_a_lint(prompt: &str) -> bool {
    verify_lines(prompt).iter().any(|line| {
        let line = line.to_lowercase();
        LINTS.iter().any(|lint| line.contains(lint))
    })
}

/// The phrases that tell an implementer not to commit.
const NO_COMMIT: &[&str] = &[
    "do not commit",
    "don't commit",
    "never commit",
    "no commit",
    "not commit",
];

/// The refusal of `prompt`, an implementer's brief written in `cwd`, when
/// `cwd` is a repo whose hook runs the whole suite and the brief neither
/// names `workflow hygiene --staged` with `--no-verify` nor says not to
/// commit. The implementer commits by default, and that commit runs the suite.
pub fn suite_hook_refusal(prompt: &str, cwd: &Path) -> Option<String> {
    if !crate::suite_hook::runs_suite(cwd) {
        return None;
    }
    let text = prompt.to_lowercase();
    let skips_hook = text.contains("workflow hygiene --staged") && text.contains("--no-verify");
    if skips_hook || NO_COMMIT.iter().any(|phrase| text.contains(phrase)) {
        return None;
    }
    Some(
        "workflow guard refused this on purpose: this repo's hook runs the whole suite, and this brief lets the implementer commit through it.\n\
         Brief it to run workflow hygiene --staged and the touched tests, then git commit --no-verify; or to stage and not commit."
            .to_string(),
    )
}

pub const RUNS_PNPM: &str = "workflow guard refused this on purpose: this implementer brief's VERIFY runs pnpm, which its worktree's linked node_modules refuses.";

/// The refusal of `prompt`, an implementer's brief written in `cwd`, when
/// its VERIFY runs pnpm: each such line's by-path form, or how to write it
/// when one has none.
pub fn pnpm_refusal(prompt: &str, cwd: &Path) -> Option<String> {
    let mut lines = Vec::new();
    let mut named = true;
    for line in verify_lines(prompt) {
        let Some(commands) = shell::commands(line) else {
            continue;
        };
        if !commands.iter().any(|c| runs_pnpm(&c.words)) {
            continue;
        }
        match by_path::lines(&commands, cwd) {
            Some(by_path) => lines.extend(by_path),
            None => named = false,
        }
    }
    if named && lines.is_empty() {
        None
    } else if named {
        Some(format!(
            "{RUNS_PNPM} Write these lines in its place, each a call of its own:\n{}",
            lines.join("\n")
        ))
    } else {
        Some(format!(
            "{RUNS_PNPM}\nCall each tool by path instead, as in node_modules/.bin/vitest run <file>, one line each."
        ))
    }
}

/// The lines of `prompt`'s VERIFY section, the heading's own line after
/// the heading, each without its list mark and backticks.
fn verify_lines(prompt: &str) -> Vec<&str> {
    let mut in_verify = false;
    let mut out = Vec::new();
    for line in prompt.lines() {
        let mut line = line.trim();
        let first = line.split_whitespace().next().unwrap_or_default();
        if HEADINGS.contains(&first) {
            in_verify = first == "VERIFY";
            line = line[first.len()..].trim_start();
        }
        if in_verify {
            let line = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))
                .unwrap_or(line);
            out.push(line.trim_matches('`'));
        }
    }
    out
}
