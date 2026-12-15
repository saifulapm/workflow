//! Whether a checkout's pre-commit hook runs a test suite.

use std::fs;
use std::path::Path;

/// Whether the `scripts/pre-commit` at the toplevel of the checkout holding
/// `dir` runs a test. No such file, or one that cannot be read: false.
pub fn runs_suite(dir: &Path) -> bool {
    let Some(top) = dir.ancestors().find(|up| up.join(".git").exists()) else {
        return false;
    };
    fs::read_to_string(top.join("scripts/pre-commit")).is_ok_and(|hook| {
        hook.lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .any(runs_test)
    })
}

/// A line runs a test when `test` follows a package or build tool on it, or
/// it names a test runner as a word. A path such as `tests/x` is not a word
/// `test`, so a file check does not count.
fn runs_test(line: &str) -> bool {
    const TOOLS: [&str; 7] = ["pnpm", "npm", "yarn", "bun", "turbo", "cargo", "composer"];
    const RUNNERS: [&str; 4] = ["vitest", "jest", "pest", "phpunit"];
    let words: Vec<&str> = line
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().any(|word| RUNNERS.contains(word))
        || words
            .iter()
            .position(|word| TOOLS.contains(word))
            .is_some_and(|tool| words[tool..].contains(&"test"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    /// A checkout whose `scripts/pre-commit` holds `hook`.
    fn checkout_with(tag: &str, hook: &str) -> Scratch {
        let work = Scratch::new(tag);
        work.mkdir(".git");
        work.put("scripts/pre-commit", hook);
        work
    }

    #[test]
    fn a_hook_running_pnpm_run_test_runs_the_suite() {
        let work = checkout_with("suite-run", "#!/bin/sh\npnpm run test\n");
        assert!(runs_suite(work.path()));
    }

    #[test]
    fn the_turbo_line_of_a_real_hook_runs_the_suite() {
        let work = checkout_with(
            "suite-turbo",
            "tested=(a b)\n    pnpm turbo test \"${tested[@]}\" --output-logs=errors-only\n",
        );
        assert!(runs_suite(work.path()));
    }

    #[test]
    fn a_hook_naming_a_runner_runs_the_suite() {
        let work = checkout_with("suite-runner", "npx vitest related \"$@\"\n");
        assert!(runs_suite(work.path()));
    }

    #[test]
    fn hygiene_a_file_check_and_a_comment_do_not() {
        let work = checkout_with(
            "suite-none",
            "# pnpm run test is too slow here\nworkflow hygiene --staged\n[[ -f \"$dir/tests/golden/cannot-change.txt\" ]]\n[[ -f tests/x ]]\n",
        );
        assert!(!runs_suite(work.path()));
    }

    #[test]
    fn a_checkout_without_a_hook_does_not() {
        let work = Scratch::new("suite-nofile");
        work.mkdir(".git");
        assert!(!runs_suite(work.path()));
    }

    #[test]
    fn a_subfolder_reads_the_toplevel_hook() {
        let work = checkout_with("suite-sub", "pnpm run test\n");
        let sub = work.mkdir("apps/web");
        assert!(runs_suite(&sub));
    }
}
