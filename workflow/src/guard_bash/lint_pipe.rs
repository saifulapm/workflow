//! A lint or typecheck piped into head or tail. ebdfy m49's `oxlint ... |
//! grep -E "error|warning" | head` kept ten warnings and cut the six errors
//! after them, and m90's `oxlint <files> 2>&1 | tail -2` cut four: both
//! landed lint errors on the trunk.

use super::Call;
use crate::shell::{Op, argv, program_name};

const REFUSAL: &str = "workflow guard refused this on purpose: a lint or typecheck cut by head or tail hides the errors past the lines it keeps.\n\
Send its whole output to a file (oxlint . > lint.log 2>&1), then read the file or count its error lines.";

pub fn refusal(call: &Call) -> Option<&'static str> {
    let mut linted = false;
    for command in call.commands {
        let argv = argv(&command.words);
        if linted
            && argv
                .first()
                .is_some_and(|w| matches!(program_name(w), "head" | "tail"))
        {
            return Some(REFUSAL);
        }
        linted |= is_lint(argv);
        if command.then != Op::Pipe {
            linted = false;
        }
    }
    None
}

/// The linters and typecheckers that run as a program of their own name.
const LINTERS: &[&str] = &[
    "oxlint",
    "eslint",
    "biome",
    "ruff",
    "shellcheck",
    "tsc",
    "vue-tsc",
    "tsgo",
];

/// The package managers and runners that run a project's scripts by name.
const RUNNERS: &[&str] = &["pnpm", "npm", "yarn", "bun", "turbo"];

/// A linter or typechecker by name, `cargo clippy`, or a package manager's
/// or turbo's lint or typecheck script.
fn is_lint(argv: &[String]) -> bool {
    let Some(first) = argv.first() else {
        return false;
    };
    let name = program_name(first);
    let name = [".mjs", ".cjs", ".js"]
        .iter()
        .find_map(|ext| name.strip_suffix(ext))
        .unwrap_or(name);
    let words: Vec<&str> = argv[1..]
        .iter()
        .map(String::as_str)
        .filter(|w| !w.starts_with('-'))
        .collect();
    match name {
        _ if LINTERS.contains(&name) => true,
        "cargo" => words.first() == Some(&"clippy"),
        // Any word, so `pnpm --filter admin lint` counts as well.
        _ if RUNNERS.contains(&name) => words
            .iter()
            .any(|w| w.contains("lint") || w.contains("typecheck")),
        _ => false,
    }
}
