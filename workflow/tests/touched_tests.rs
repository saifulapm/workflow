//! `workflow touched-tests --since <rev>` through the real binary, in a
//! scratch git repo: the test files a diff can break.

#[path = "../src/scratch.rs"]
mod scratch;

use std::process::{Command, Output};

use scratch::Scratch;

fn git(w: &Scratch, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(w.path())
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A repo whose first commit holds `files`.
fn repo(tag: &str, files: &[(&str, &str)]) -> Scratch {
    let w = Scratch::new(tag);
    git(&w, &["init", "-q"]);
    for (path, text) in files {
        w.put(path, text);
    }
    commit(&w, "first");
    w
}

fn commit(w: &Scratch, msg: &str) {
    git(w, &["add", "-A"]);
    git(w, &["commit", "-q", "-m", msg]);
}

fn run(w: &Scratch, since: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_workflow"))
        .current_dir(w.path())
        .args(["touched-tests", "--since", since])
        .output()
        .unwrap()
}

fn printed(w: &Scratch) -> String {
    let out = run(w, "HEAD~1");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    String::from_utf8_lossy(&out.stdout).to_string()
}

#[test]
fn a_changed_string_prints_the_test_that_pins_it() {
    let w = repo(
        "string",
        &[
            ("src/filters.ts", "const f = [\"To ship\"];\n"),
            (
                "test/live/views.test.ts",
                "expect(f).toEqual([\"To ship\"]);\n",
            ),
            ("test/other.test.ts", "expect(1).toBe(1);\n"),
        ],
    );
    w.put("src/filters.ts", "const f = [\"Ready\"];\n");
    commit(&w, "rename filter");
    assert_eq!(printed(&w), "test/live/views.test.ts\n");
}

#[test]
fn a_changed_signature_prints_the_test_that_calls_the_function() {
    let w = repo(
        "signature",
        &[
            ("src/cart.ts", "function total(order) {}\n"),
            ("tests/cart.test.ts", "expect(total(o)).toBe(3);\n"),
            ("tests/other.test.ts", "expect(1).toBe(1);\n"),
        ],
    );
    w.put("src/cart.ts", "function total(order, tax) {}\n");
    commit(&w, "add tax");
    assert_eq!(printed(&w), "tests/cart.test.ts\n");
}

#[test]
fn a_renamed_function_prints_every_test_that_calls_it() {
    let w = repo(
        "rename",
        &[
            ("src/cart.ts", "function total(order) {}\n"),
            ("tests/cart.test.ts", "total(o);\n"),
            ("tests/order.spec.ts", "total(p);\n"),
            ("tests/other.test.ts", "expect(1).toBe(1);\n"),
        ],
    );
    w.put("src/cart.ts", "function sum(order) {}\n");
    commit(&w, "rename total");
    assert_eq!(printed(&w), "tests/cart.test.ts\ntests/order.spec.ts\n");
}

#[test]
fn a_string_in_three_files_prints_each_once_sorted() {
    let w = repo(
        "three",
        &[
            ("src/a.ts", "const a = 'To ship';\n"),
            ("e2e/z.ts", "x('To ship'); y('To ship');\n"),
            ("pkg/b_test.go", "want := \"To ship\"\n"),
            ("pkg/c.test.ts", "`To ship`\n"),
            ("src/plain.ts", "'To ship'\n"),
        ],
    );
    w.put("src/a.ts", "const a = 'Ready';\n");
    commit(&w, "rename");
    assert_eq!(printed(&w), "e2e/z.ts\npkg/b_test.go\npkg/c.test.ts\n");
}

#[test]
fn a_changed_comment_prints_nothing() {
    let w = repo(
        "comment",
        &[
            ("src/a.ts", "// old note \"To ship\"\n"),
            ("test/a.test.ts", "\"To ship\"\n"),
        ],
    );
    w.put("src/a.ts", "// new note\n");
    commit(&w, "reword");
    assert_eq!(printed(&w), "");
}

#[test]
fn a_test_file_the_diff_changes_is_not_printed() {
    let w = repo(
        "changed",
        &[
            ("src/a.ts", "const a = \"To ship\";\n"),
            ("test/a.test.ts", "\"To ship\"\n"),
            ("test/b.test.ts", "\"To ship\"\n"),
        ],
    );
    w.put("src/a.ts", "const a = \"Ready\";\n");
    w.put("test/a.test.ts", "\"Ready\"\n");
    commit(&w, "rename and follow");
    assert_eq!(printed(&w), "test/b.test.ts\n");
}

#[test]
fn an_added_label_prints_the_test_that_looks_it_up() {
    let w = repo(
        "added",
        &[
            ("src/card.ts", "const x = 1;\n"),
            ("test/card.test.ts", "click(\"Save\");\n"),
            ("test/other.test.ts", "click(\"Close\");\n"),
        ],
    );
    w.put("src/card.ts", "const x = 1;\nconst b = button(\"Save\");\n");
    commit(&w, "add save");
    assert_eq!(printed(&w), "test/card.test.ts\n");
}

#[test]
fn a_revision_that_does_not_exist_exits_2() {
    let w = repo("norev", &[("a.txt", "x\n")]);
    let out = run(&w, "nosuchrev");
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.starts_with("touched-tests: "), "{said}");
}

#[test]
fn a_folder_that_is_not_a_repo_exits_2() {
    let w = Scratch::new("norepo");
    let out = run(&w, "HEAD");
    assert_eq!(out.status.code(), Some(2));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.starts_with("touched-tests: "), "{said}");
}

/// On its own milestone it printed nearly every test file of the repo: its
/// keyword list added `"for"` and `"new"`, and prose such as `the plan's
/// words ... a thread's` read as one quoted string.
#[test]
fn a_keyword_a_letterless_string_or_an_apostrophe_names_nothing() {
    let w = repo(
        "noise",
        &[
            ("src/a.rs", "let s = 1;\n"),
            ("src/b.md", "intro\n"),
            ("tests/loops.rs", "for x in y { new(x) } // words | here\n"),
            ("tests/label.test.ts", "getByText('Save')\n"),
        ],
    );
    w.put(
        "src/a.rs",
        "const K: &[&str] = &[\"for\", \"new\"];\nlet p = \" | \";\n",
    );
    w.put("src/b.md", "the plan's words here, and a thread's\n");
    commit(&w, "noise");
    assert_eq!(printed(&w), "");
    w.put("src/b.md", "press 'Save' to keep it\n");
    commit(&w, "a label in single quotes");
    assert_eq!(printed(&w), "tests/label.test.ts\n");
}

/// The review's probe: a changed `.map(` callback and a new import printed
/// six of seven live tests, five for `.map(` alone and one for "react".
/// A method call, an import's module and a part of a longer word name no
/// test; the test that pins the changed label still prints.
#[test]
fn a_method_call_an_import_or_a_part_of_a_word_names_nothing() {
    let w = repo(
        "method",
        &[
            (
                "src/list.tsx",
                "const ids = items.map((x) => x.id);\nconst title = \"Orders\";\nconst t = total(o);\n",
            ),
            ("test/live/a.test.ts", "rows.map((r) => r.id)\n"),
            ("test/live/b.test.ts", "import React from \"react\";\n"),
            (
                "test/live/c.test.ts",
                "expect(subtotal(o)).toBe(1); s.to_string();\n",
            ),
            ("test/live/d.test.ts", "getByText(\"Orders\")\n"),
        ],
    );
    w.put(
        "src/list.tsx",
        "import { useMemo } from \"react\";\nconst ids = items.map((x) => x.key);\nconst title = \"All orders\";\nconst s = \"string\";\n",
    );
    commit(&w, "probe");
    assert_eq!(printed(&w), "test/live/d.test.ts\n");
}

#[test]
fn a_test_files_own_strings_name_nothing() {
    let w = repo(
        "own",
        &[
            ("tests/a.rs", "check(\"HEAD\", \"To ship\");\n"),
            ("tests/b.rs", "run(\"HEAD\", \"To ship\");\n"),
        ],
    );
    w.put("tests/a.rs", "check(\"HEAD\", \"Ready\");\n");
    commit(&w, "reword a test");
    assert_eq!(printed(&w), "");
}

#[test]
fn a_changed_test_helper_prints_the_tests_that_call_it() {
    let w = repo(
        "helper",
        &[
            ("tests/common/mod.rs", "pub fn wait_for(page: &str) {}\n"),
            ("tests/a.rs", "wait_for(\"home\");\n"),
            ("tests/b.rs", "other(\"home\");\n"),
        ],
    );
    w.put(
        "tests/common/mod.rs",
        "pub fn wait_for(page: &str, ms: u64) {}\n",
    );
    commit(&w, "give wait_for a timeout");
    assert_eq!(printed(&w), "tests/a.rs\n");
}

#[test]
fn an_added_lowercase_argument_names_nothing() {
    let w = repo(
        "lower",
        &[
            ("src/run.rs", "fn main() {}\n"),
            ("tests/cli.rs", "cmd(\"git\", \"log\");\n"),
        ],
    );
    w.put(
        "src/run.rs",
        "fn main() {\n    spawn(\"git\", &[\"log\", \"--verify\"]);\n}\n",
    );
    commit(&w, "spawn git");
    assert_eq!(printed(&w), "");
}

#[test]
fn a_builtin_constructor_names_nothing() {
    let w = repo(
        "builtin",
        &[
            ("src/cart.rs", "let t = Some(total(order));\n"),
            ("src/cart.ts", "const s = String(count(x));\n"),
            ("tests/cart.rs", "total(order)\n"),
            ("tests/other.rs", "assert_eq!(x, Some(2));\n"),
            ("test/a.test.ts", "expect(String(x))\n"),
        ],
    );
    w.put("src/cart.rs", "let t = Some(sum(order));\n");
    w.put("src/cart.ts", "const s = String(tally(x));\n");
    commit(&w, "rename total and count");
    assert_eq!(printed(&w), "tests/cart.rs\n");
}

#[test]
fn an_added_label_is_looked_up_only_where_a_test_quotes_it() {
    let w = repo(
        "quoted",
        &[
            ("src/types.rs", "fn main() {}\n"),
            ("tests/save.rs", "click(\"Save\");\n"),
            ("tests/types.rs", "let s = String::new();\n"),
        ],
    );
    w.put(
        "src/types.rs",
        "const NAMES: &[&str] = &[\"String\", \"Save\"];\n",
    );
    commit(&w, "list type names");
    assert_eq!(printed(&w), "tests/save.rs\n");
}

/// palmshop's m53-section-styleb: four commits printed 401 test files, most
/// for one common string, and the one that went red stood 355th. No string
/// of the diff named it; it imports a catalog the diff changed.
#[test]
fn a_wide_diff_prints_the_nearest_few_dozen_and_says_how_many_it_left() {
    let mut files: Vec<(String, String)> = (0..60)
        .map(|n| {
            (
                format!("app/ui/Pane{n:02}.test.tsx"),
                "render(\"style\");\n".to_string(),
            )
        })
        .collect();
    files.push(("app/ui/pane.ts".into(), "const key = \"style\";\n".into()));
    files.push((
        "app/ui/i18n/sections/en.ts".into(),
        "export const en = {};\n".into(),
    ));
    files.push((
        "tests/static/i18n-coverage.test.ts".into(),
        "import { en } from '../../app/ui/i18n/sections/en'\n".into(),
    ));
    files.push((
        "tests/static/words.test.ts".into(),
        "import { en } from '~/ui/i18n/sections/en'\n".into(),
    ));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (&**p, &**t)).collect();
    let w = repo("wide", &files);
    w.put("app/ui/pane.ts", "const key = \"look\";\n");
    w.put(
        "app/ui/i18n/sections/en.ts",
        "export const en = { a: 1 };\n",
    );
    commit(&w, "rename style and add a word");

    let out = run(&w, "HEAD~1");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 40, "{text}");
    assert_eq!(
        lines[..3],
        [
            "tests/static/i18n-coverage.test.ts",
            "tests/static/words.test.ts",
            "app/ui/Pane00.test.tsx",
        ]
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "touched-tests: the nearest 40 of 62 test files the diff can break\n"
    );
}

/// A golden or a fixture is no test to run, though it lies under tests/.
#[test]
fn a_golden_under_a_tests_folder_is_not_printed() {
    let w = repo(
        "golden",
        &[
            ("src/a.ts", "const a = \"To ship\";\n"),
            ("tests/goldens/a.html", "<p title=\"To ship\">\n"),
            ("tests/fixtures/a.json", "[\"To ship\"]\n"),
            ("tests/a.test.ts.snap", "\"To ship\"\n"),
            ("tests/t1.sh", "grep \"To ship\" out\n"),
        ],
    );
    w.put("src/a.ts", "const a = \"Ready\";\n");
    commit(&w, "rename");
    assert_eq!(printed(&w), "tests/t1.sh\n");
}
