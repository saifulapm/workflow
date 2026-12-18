//! `workflow touched-tests --since <rev>`: the test files a diff can break.
//! A test pins a string or calls a function by name, so a diff that removes
//! or changes one, or adds a label that makes an unscoped lookup ambiguous,
//! can break a test the diff never touched. The orchestrator runs those
//! before the full gate.

use std::collections::BTreeSet;

use crate::exit;
use crate::gitcmd::Git;

const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "return", "catch", "function", "fn", "match", "typeof",
    "await", "new", "else", "loop", "sizeof", "async",
];

/// A language's own constructors, which every test calls: no diff of the
/// project's code changes them.
const BUILTINS: &[&str] = &[
    "Some", "Err", "Box", "Vec", "String", "Number", "Boolean", "Array", "Object", "Error",
    "Promise", "Date",
];

const COMMENTS: &[&str] = &["//", "#", "/*", "*", "--", "<!--"];

/// An import names a module, which a test imports for its own reasons.
const IMPORTS: &[&str] = &["import ", "use ", "from "];

/// What a diff line gives to look for: quoted strings, and for a removed
/// line also the names of the functions it mentions, as `name(`.
fn needles(line: &str, removed: bool) -> Vec<String> {
    let trimmed = line.trim();
    if COMMENTS.iter().any(|c| trimmed.starts_with(c))
        || IMPORTS.iter().any(|i| trimmed.starts_with(i))
        || trimmed.contains("require(")
    {
        return Vec::new();
    }
    let mut found = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut outside = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // An apostrophe inside a word, as in `plan's`, opens no string.
        let in_word = |at: usize| chars.get(at).is_some_and(|x| x.is_alphanumeric());
        let opens = c != '\'' || i == 0 || !in_word(i - 1);
        let closes = |at: usize| chars[at] == c && (c != '\'' || !in_word(at + 1));
        if matches!(c, '"' | '\'' | '`')
            && opens
            && let Some(len) = (i + 1..chars.len()).position(closes)
        {
            let text: String = chars[i + 1..i + 1 + len].iter().collect();
            if text.chars().count() >= 3
                && text.chars().any(char::is_alphabetic)
                && !KEYWORDS.contains(&text.as_str())
            {
                found.push(text);
            }
            outside.push(' ');
            i += len + 2;
            continue;
        }
        outside.push(c);
        i += 1;
    }
    if removed {
        let chars: Vec<char> = outside.chars().collect();
        let mut start = None;
        for (i, c) in chars.iter().enumerate() {
            let word = c.is_alphanumeric() || *c == '_';
            match (word, start) {
                (true, None) => start = Some(i),
                (false, Some(s)) => {
                    let name: String = chars[s..i].iter().collect();
                    // A method call, `.map(`, is any list's; a test does
                    // not pin it.
                    let method = s > 0 && chars[s - 1] == '.';
                    if *c == '('
                        && !method
                        && name.chars().count() >= 3
                        && !KEYWORDS.contains(&name.as_str())
                        && !BUILTINS.contains(&name.as_str())
                    {
                        found.push(format!("{name}("));
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
    found
}

fn is_test_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let named = name.contains(".test.") || name.contains("_test.") || name.contains(".spec.");
    let mut parts = path.split('/');
    parts.next_back();
    named || parts.any(|d| matches!(d, "tests" | "test" | "e2e"))
}

pub fn cmd_touched_tests(since: &str) -> i32 {
    let here = Git::here();
    let Some(top) = here.toplevel() else {
        eprintln!("touched-tests: not a git repository");
        return exit::USAGE;
    };
    let diff = here.capture(&["diff", "--unified=0", since, "--"]);
    if !diff.ok {
        let said = String::from_utf8_lossy(&diff.stderr);
        eprintln!("touched-tests: {}", said.trim());
        return exit::USAGE;
    }
    let git = Git::at(&top);
    let lines = |args: &[&str]| -> Vec<String> {
        git.out(args)
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    };
    let changed: BTreeSet<String> = lines(&["diff", "--name-only", since, "--"])
        .into_iter()
        .collect();

    // A test file's strings break no other test, but a helper it defines
    // may: its removed lines give only the names they call or define.
    let mut in_test = false;
    let mut wanted = BTreeSet::new();
    let mut labels = BTreeSet::new();
    for line in String::from_utf8_lossy(&diff.stdout).lines() {
        if let Some(path) = line.strip_prefix("--- a/") {
            in_test = is_test_file(path);
        } else if let Some(path) = line.strip_prefix("+++ b/") {
            in_test = is_test_file(path);
        } else if line.starts_with("---") || line.starts_with("+++") {
            continue;
        } else if let Some(rest) = line.strip_prefix('-') {
            let found = needles(rest, true);
            wanted.extend(found.into_iter().filter(|n| !in_test || n.ends_with('(')));
        } else if in_test {
            continue;
        } else if let Some(rest) = line.strip_prefix('+') {
            // An added string matters as a label a test looks up, `Save`
            // or `To ship`; a lowercase word such as `git` or `--verify`
            // is an argument every test file holds.
            labels.extend(
                needles(rest, false)
                    .into_iter()
                    .filter(|s| s.contains(|c: char| c.is_uppercase() || c == ' ')),
            );
        }
    }
    if wanted.is_empty() && labels.is_empty() {
        return exit::OK;
    }

    let mut hits = BTreeSet::new();
    for file in lines(&["ls-files"]) {
        if !is_test_file(&file) || changed.contains(&file) {
            continue;
        }
        let Ok(bytes) = std::fs::read(top.join(&file)) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        if wanted.iter().any(|n| names(&text, n)) || labels.iter().any(|l| quotes(&text, l)) {
            hits.insert(file);
        }
    }
    for file in hits {
        println!("{file}");
    }
    exit::OK
}

/// Whether `text` holds `needle` as a word of its own: `total(` is not in
/// `subtotal(`, nor "string" in `to_string`.
fn names(text: &str, needle: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let starts_word = needle.starts_with(word);
    let ends_word = needle.ends_with(word);
    text.match_indices(needle).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + needle.len()..].chars().next();
        !(starts_word && before.is_some_and(word)) && !(ends_word && after.is_some_and(word))
    })
}

/// Whether `text` holds `label` as a whole quoted string, the way a test
/// looks a label up: `"Save"`, not the type in `String::new()`.
fn quotes(text: &str, label: &str) -> bool {
    ['"', '\'', '`']
        .iter()
        .any(|q| text.contains(&format!("{q}{label}{q}")))
}
