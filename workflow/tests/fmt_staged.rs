//! `workflow hygiene --staged` runs the project's own format check over the
//! staged files, through the real binary: a fake oxfmt, and the real rustfmt.

#[path = "../src/scratch.rs"]
mod scratch;

use std::process::{Command, Output};

use scratch::Scratch;

/// Exits 1 naming any file that holds two spaces in a row, as oxfmt does for
/// a file it would change, and records the folder it ran in. Text on stdin
/// comes back formatted.
const FAKE: &str = r#"
pwd >"$(dirname "$0")/cwd"
case $1 in --stdin-filepath=*) exec sed 's/  / /g' ;; esac
[ "$1" = --check ] || exit 2
status=0
for f in "$@"; do
  case $f in -*) continue ;; esac
  if grep -q '  ' "$f"; then echo "$f (0ms)"; status=1; fi
done
exit $status
"#;

const CHECKED: &str = r#"{"scripts": {"fmt:check": "oxfmt --check"}}"#;

fn git(w: &Scratch, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .current_dir(w.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn repo(tag: &str) -> Scratch {
    let w = Scratch::new(tag);
    git(&w, &["init", "-q"]);
    w
}

fn hygiene(w: &Scratch) -> Output {
    Command::new(env!("CARGO_BIN_EXE_workflow"))
        .args(["hygiene", "--staged"])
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

/// The one that got through: a new test file, staged, that `git diff
/// --name-only` never listed.
#[test]
fn a_new_file_the_projects_formatter_would_change_fails() {
    let w = repo("fmt-fail");
    w.put("package.json", CHECKED);
    w.script("node_modules/.bin/oxfmt", FAKE);
    w.put("tests/new.test.ts", "const a  = 1\n");
    git(&w, &["add", "tests/new.test.ts"]);
    let out = hygiene(&w);
    let text = all(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("tests/new.test.ts"), "{text}");
    assert!(text.contains("oxfmt"), "{text}");

    w.put("tests/new.test.ts", "const a = 1\n");
    git(&w, &["add", "tests/new.test.ts"]);
    let out = hygiene(&w);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
}

#[test]
fn a_package_with_a_check_of_its_own_is_checked_from_its_own_folder() {
    let w = repo("fmt-package");
    w.put("package.json", CHECKED);
    w.put("packages/ui/package.json", CHECKED);
    w.put("packages/api/package.json", "{}");
    w.script("node_modules/.bin/oxfmt", FAKE);
    let cwd = || w.read("node_modules/.bin/cwd").trim_end().to_string();
    for (file, folder) in [("ui", "/packages/ui"), ("api", "")] {
        let file = format!("packages/{file}/a.css");
        w.put(&file, "a  {}\n");
        git(&w, &["add", &file]);
        let out = hygiene(&w);
        assert_eq!(out.status.code(), Some(1), "{file}: {}", all(&out));
        let top = std::fs::canonicalize(w.path()).unwrap();
        assert_eq!(cwd(), format!("{}{folder}", top.display()));
        git(&w, &["rm", "-q", "--cached", &file]);
    }
}

/// A formatter in node_modules may be another tool's dependency.
#[test]
fn a_project_with_no_format_check_or_no_formatter_passes() {
    let w = repo("fmt-none");
    w.put(
        "package.json",
        r#"{"scripts": {"fmt": "oxfmt"}, "devDependencies": {"oxfmt": "1"}}"#,
    );
    w.script("node_modules/.bin/oxfmt", FAKE);
    w.put("a.ts", "const a  = 1\n");
    git(&w, &["add", "a.ts"]);
    let out = hygiene(&w);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));

    w.put("package.json", CHECKED);
    std::fs::remove_file(w.at("node_modules/.bin/oxfmt")).unwrap();
    let out = hygiene(&w);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
}

/// The commit is made of the index: a file formatted on disk and not staged
/// again still lands unformatted, and an edit left out of it does no harm.
#[test]
fn what_is_staged_counts_and_not_the_file_on_disk() {
    let w = repo("fmt-partial");
    w.put("package.json", CHECKED);
    w.script("node_modules/.bin/oxfmt", FAKE);
    w.put("a.ts", "const a  = 1\n");
    git(&w, &["add", "a.ts"]);
    w.put("a.ts", "const a = 1\n");
    let out = hygiene(&w);
    let text = all(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("a.ts"), "{text}");

    git(&w, &["add", "a.ts"]);
    w.put("a.ts", "const a  = 2\n");
    let out = hygiene(&w);
    assert_eq!(out.status.code(), Some(0), "{}", all(&out));
}

#[test]
fn a_formatter_that_cannot_run_passes_with_a_warning() {
    // oxfmt exits 1 on a config it cannot load, as on a file it would change.
    let w = repo("fmt-broken");
    w.put("package.json", CHECKED);
    w.script("node_modules/.bin/oxfmt", "echo 'no config' >&2\nexit 1\n");
    w.put("a.ts", "const a  = 1\n");
    git(&w, &["add", "a.ts"]);
    let out = hygiene(&w);
    let text = all(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("no config"), "{text}");
    assert!(text.contains("not checked"), "{text}");
}

/// The hook ran rustfmt, and a commit past the hook had only this.
#[test]
fn a_staged_rust_file_rustfmt_would_change_fails() {
    let w = repo("fmt-rust");
    w.put(
        "Cargo.toml",
        "[package]\nname = \"a\"\nedition = \"2024\"\n",
    );
    w.put("src/lib.rs", "pub fn a(){}\n");
    git(&w, &["add", "."]);
    let out = hygiene(&w);
    let text = all(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("src/lib.rs is not rustfmt-clean"), "{text}");
}
