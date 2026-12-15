//! What a test, typecheck or lint run looks like, in a command line's words
//! or in a running process's argv. Linux only: a machine without /proc
//! sees no process run.

use std::fs;
use std::path::{Path, PathBuf};

use crate::shell::program_name;

/// A program's name without its folder or a script's extension: node runs
/// vitest as `vitest.mjs`, eslint as `eslint.js`.
fn tool(word: &str) -> &str {
    let name = program_name(word);
    [".mjs", ".cjs", ".js"]
        .iter()
        .find_map(|ext| name.strip_suffix(ext))
        .unwrap_or(name)
}

/// The programs that run a script named as their first word: a process of
/// `node_modules/.bin/vitest` reads `node .../vitest.mjs run` in /proc.
const INTERPRETERS: &[&str] = &[
    "sh", "bash", "dash", "zsh", "node", "php", "python", "python3",
];

/// The program a command line runs and its arguments: past an interpreter
/// to the script it runs.
fn program(argv: &[String]) -> Option<(&str, &[String])> {
    let first = argv.first()?;
    if INTERPRETERS.contains(&tool(first))
        && let Some(script) = argv.get(1).filter(|w| !w.starts_with('-'))
    {
        return Some((script, &argv[2..]));
    }
    Some((first, &argv[1..]))
}

/// The test runners, typecheckers and linters that run as a program of
/// their own name.
const CHECKERS: &[&str] = &[
    "vitest", "jest", "pest", "phpunit", "tsc", "vue-tsc", "tsgo", "oxlint", "eslint", "biome",
    "ruff",
];

/// The words that keep a checker running as a watcher or a language
/// server: one never ends, so it would hold HEAD forever.
const WATCHING: &[&str] = &[
    "--watch",
    "-w",
    "watch",
    "--watchAll",
    "lsp-proxy",
    "lsp",
    "__run_server",
    "start",
];

/// The package managers that run a project's scripts by name.
const MANAGERS: &[&str] = &["pnpm", "npm", "yarn", "bun"];

/// Whether `argv` runs a test, typecheck or lint: a checker by name, `cargo
/// test`, `tests/run.sh`, or a package manager's or composer's test,
/// typecheck or lint script, turbo's included.
pub fn is_check(argv: &[String]) -> bool {
    let Some((program, args)) = program(argv) else {
        return false;
    };
    if args.iter().any(|a| WATCHING.contains(&a.as_str())) {
        return false;
    }
    let name = tool(program);
    let scripts = |words: &[&str]| {
        words
            .iter()
            .any(|w| matches!(*w, "test" | "typecheck" | "lint" | "check" | "fmt:check"))
    };
    match name {
        _ if CHECKERS.contains(&name) => true,
        _ if program.ends_with("tests/run.sh") => true,
        "cargo" => positional(args).first() == Some(&"test"),
        "composer" => positional(args).first().is_some_and(|w| scripts(&[*w])),
        "turbo" => scripts(&positional(args)),
        _ if MANAGERS.contains(&name) => {
            let words = positional(args);
            match words.as_slice() {
                ["turbo", rest @ ..] => scripts(rest),
                ["run", script, ..] | [script, ..] => scripts(&[*script]),
                [] => false,
            }
        }
        _ => false,
    }
}

/// The flags of these tools that take the next word as their value.
const VALUED: &[&str] = &[
    "--filter",
    "-F",
    "--dir",
    "-C",
    "--project",
    "--config",
    "-c",
    "--reporter",
    "--manifest-path",
    "-p",
    "--package",
    "--features",
    "-j",
    "--jobs",
    "--target",
    "--target-dir",
    "--color",
    "--output-logs",
    "--concurrency",
    "--profile",
];

/// The words of `args` that are no option and no option's value.
fn positional(args: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut words = args.iter().map(String::as_str);
    while let Some(word) = words.next() {
        if VALUED.contains(&word) {
            words.next();
        } else if !word.starts_with('-') {
            out.push(word);
        }
    }
    out
}

/// A running process: its argv and folder.
pub struct Process {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
}

/// Every process under `proc` but this one, as /proc shows it.
pub fn processes(proc: &Path) -> Vec<Process> {
    let Ok(entries) = fs::read_dir(proc) else {
        return Vec::new();
    };
    let me = std::process::id().to_string();
    entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().into_string().ok()?;
            if pid == me || !pid.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let cmdline = fs::read(entry.path().join("cmdline")).ok()?;
            let argv = cmdline
                .split(|&b| b == 0)
                .filter(|w| !w.is_empty())
                .map(|w| String::from_utf8_lossy(w).into_owned())
                .collect();
            let cwd = fs::read_link(entry.path().join("cwd")).ok()?;
            Some(Process { argv, cwd })
        })
        .collect()
}
