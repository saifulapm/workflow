//! `workflow touched-tests --since <rev>`: the test files a diff can break.
//! A test pins a string or calls a function by name, so a diff that removes
//! or changes one, or adds a label that makes an unscoped lookup ambiguous,
//! can break a test the diff never touched; so can a change to a file the
//! test imports. The orchestrator runs those before the full gate, the
//! nearest few dozen of them.

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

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

/// The most files printed: a wide diff's common words are in nearly every
/// test, and a list that long is the full gate again.
const NEAREST: usize = 40;

/// What a test is written in; a golden or a fixture beside it is none.
const CODE: &[&str] = &[
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "rs", "sh", "py", "go", "php", "rb",
    "swift", "kt", "java", "dart", "bats", "exs",
];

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

fn is_code(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| CODE.contains(&e))
}

/// `path` as an import names it: without its code extension, and a folder's
/// `index` by the folder.
fn module(path: &str) -> &str {
    let stem = match path.rsplit_once('.') {
        Some((stem, _)) if is_code(path) => stem,
        _ => path,
    };
    stem.strip_suffix("/index").unwrap_or(stem)
}

/// The changed file, of `changed` modules, that the test at `file` imports
/// as `quoted`: by a relative path, or under an alias, `~/` or `@/`, whose
/// root only the project's own config knows.
fn imports<'a>(changed: &'a BTreeSet<String>, file: &str, quoted: &str) -> Option<&'a str> {
    if let Some(rest) = quoted.strip_prefix("~/").or(quoted.strip_prefix("@/")) {
        let end = format!("/{}", module(rest));
        return changed
            .iter()
            .find(|c| c.ends_with(&end))
            .map(String::as_str);
    }
    if !quoted.starts_with("./") && !quoted.starts_with("../") {
        return None;
    }
    let mut path = PathBuf::new();
    for part in Path::new(file).parent()?.join(quoted).components() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            Component::Normal(name) => path.push(name),
            _ => {}
        }
    }
    changed.get(module(path.to_str()?)).map(String::as_str)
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
    let modules: BTreeSet<String> = changed
        .iter()
        .filter(|file| is_code(file) && !is_test_file(file))
        .map(|file| module(file).to_string())
        .collect();

    let mut hits = Vec::new();
    let mut shared: HashMap<(char, &str), usize> = HashMap::new();
    for file in lines(&["ls-files"]) {
        if !is_test_file(&file) || !is_code(&file) || changed.contains(&file) {
            continue;
        }
        let Ok(bytes) = std::fs::read(top.join(&file)) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut links = BTreeSet::new();
        for name in wanted.iter().filter(|n| names(&text, n)) {
            links.insert(('n', name.as_str()));
        }
        // What stands between two quotes of one kind: a label counts only
        // whole, the way a test looks it up, `"Save"`, not the type in
        // `String::new()`.
        for quoted in ['"', '\'', '`'].iter().flat_map(|q| text.split(*q)) {
            if let Some(label) = labels.get(quoted) {
                links.insert(('n', label.as_str()));
            }
            if let Some(changed) = imports(&modules, &file, quoted) {
                links.insert(('i', changed));
            }
        }
        if !links.is_empty() {
            for link in &links {
                *shared.entry(*link).or_default() += 1;
            }
            hits.push((file, links));
        }
    }
    // A link few tests share says more than a word they all hold.
    let mut ranked: Vec<(f64, String)> = hits
        .into_iter()
        .map(|(file, links)| {
            let near = links.iter().map(|link| 1.0 / shared[link] as f64).sum();
            (near, file)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, file) in ranked.iter().take(NEAREST) {
        println!("{file}");
    }
    if ranked.len() > NEAREST {
        eprintln!(
            "touched-tests: the nearest {NEAREST} of {} test files the diff can break",
            ranked.len()
        );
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
