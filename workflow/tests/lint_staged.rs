//! `workflow hygiene --staged` runs the app's own linter over the staged JS/TS
//! files, through the real binary and a fake oxlint.

#[path = "../src/scratch.rs"]
mod scratch;

use std::process::{Command, Output};

use scratch::Scratch;

/// Prints an error for any file that holds the word `unused`, and records the
/// folder it ran in and that it ran.
const FAKE: &str = r#"
pwd >"$(dirname "$0")/cwd"
: >"$(dirname "$0")/ran"
status=0
for f in "$@"; do
  if grep -q unused "$f"; then
    i=1
    while [ "$i" -le "${PRELUDE:-0}" ]; do echo "prelude line $i"; i=$((i + 1)); done
    echo "  x error: no-unused-vars"
    status=1
  fi
done
[ "$status" = 0 ] && echo "Found 0 errors"
exit $status
"#;

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn repo(tag: &str) -> Scratch {
    let w = Scratch::new(tag);
    git(w.path(), &["init", "-q"]);
    w
}

fn hygiene(w: &Scratch, prelude: u32) -> Output {
    Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["hygiene", "--staged"])
        .env("PRELUDE", prelude.to_string())
        .current_dir(w.path())
        .output()
        .unwrap()
}

fn all(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_lint_error_in_a_staged_file_fails() {
    let w = repo("lint-fail");
    w.script("node_modules/.bin/oxlint", FAKE);
    w.put("src/a.ts", "const unused = 1\n");
    git(w.path(), &["add", "src/a.ts"]);
    let out = hygiene(&w, 0);
    let text = all(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("no-unused-vars"), "{text}");
    assert!(text.contains("oxlint"), "{text}");
}

#[test]
fn a_clean_staged_file_passes() {
    let w = repo("lint-clean");
    w.script("node_modules/.bin/oxlint", FAKE);
    w.put("src/a.ts", "const used = 1\n");
    git(w.path(), &["add", "src/a.ts"]);
    let out = hygiene(&w, 0);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(w.has("node_modules/.bin/ran"));
}

#[test]
fn the_linter_of_the_files_own_app_runs_from_that_folder() {
    let w = repo("lint-app");
    w.script("apps/web/node_modules/.bin/oxlint", FAKE);
    w.put("apps/web/src/a.ts", "const unused = 1\n");
    git(w.path(), &["add", "apps/web/src/a.ts"]);
    let out = hygiene(&w, 0);
    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    let cwd = w.read("apps/web/node_modules/.bin/cwd");
    assert!(cwd.trim_end().ends_with("/apps/web"), "{cwd}");
}

#[test]
fn no_staged_js_file_never_runs_the_linter() {
    let w = repo("lint-none");
    w.script("node_modules/.bin/oxlint", FAKE);
    w.put("README.md", "unused\n");
    git(w.path(), &["add", "README.md"]);
    let out = hygiene(&w, 0);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
    assert!(!w.has("node_modules/.bin/ran"));
}

#[test]
fn no_linter_installed_passes() {
    let w = repo("lint-absent");
    w.put("src/a.ts", "const unused = 1\n");
    git(w.path(), &["add", "src/a.ts"]);
    let out = hygiene(&w, 0);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
}

#[test]
fn the_linters_whole_output_is_printed() {
    let w = repo("lint-long");
    w.script("node_modules/.bin/oxlint", FAKE);
    w.put("src/a.ts", "const unused = 1\n");
    git(w.path(), &["add", "src/a.ts"]);
    let out = hygiene(&w, 40);
    let text = all(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("prelude line 1\n"), "{text}");
    assert!(text.contains("prelude line 40\n"), "{text}");
    assert!(text.contains("no-unused-vars"), "{text}");
}

#[test]
fn a_linter_that_cannot_read_its_config_passes_with_a_warning() {
    // eslint exits 2 when it finds no config: that is a broken install, and
    // a broken install must not stand between a person and their commit.
    let w = repo("lint-broken");
    w.script(
        "node_modules/.bin/eslint",
        "echo 'ESLint couldn'\\''t find a configuration file.' >&2\nexit 2\n",
    );
    w.put("src/a.ts", "const a = 1\n");
    git(w.path(), &["add", "src/a.ts"]);
    let out = hygiene(&w, 0);
    let text = all(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("configuration file"), "{text}");
}
