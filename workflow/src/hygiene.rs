//! `workflow hygiene` -- what a product repository must never carry: files an
//! agent harness writes, references a reader of the repository cannot follow,
//! and the tells of generated text in commit messages. At commit time it also
//! refuses a pnpm store that an install in an agent worktree moved.
//!
//! Two tiers. A hard finding exits 1 and nothing clears it. Soft findings are
//! read in messages only, lint-msg's vocabulary and style tables plus a few
//! process words, and a lint-exception ruling naming the term clears it.
//! Source is never read for the soft words: this repository and its siblings
//! use "agent" and "session" as product vocabulary.

use std::path::Path;

use serde::Serialize;

use crate::gitcmd::Git;
use crate::{exit, lint, memcli, warn};

/// Directories an agent harness or its tools write. Anywhere in the tree,
/// tracked, they are a tell.
const IGNORED_DIRS: &[&str] = &[
    ".claude",
    ".agents",
    ".cursor",
    ".scratch",
    ".e2e",
    ".amx",
    ".playwright-cli",
    "agent-memory",
];

/// Files the same tools write, matched by name at any depth.
const IGNORED_FILES: &[&str] = &[
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    ".mcp.json",
    "opencode.json",
    "opencode.jsonc",
    "skills-lock.json",
];

/// Files whose lines are never read for the hard tier, by their path from
/// the top. mem saves a cloud session's unsent writes, ids and log text
/// included, in `.mem-outbox.json`, and the next machine's mem removes it.
const EXEMPT_FILES: &[&str] = &[".mem-outbox.json"];

/// What the no-flag sweep reads of history.
const SWEEP_COMMITS: usize = 200;

/// Past this a subject wraps in `git log --oneline` and most review tools.
pub(crate) const SUBJECT_MAX: usize = 72;

/// Excerpts are cut here so a minified line does not flood the report.
const EXCERPT_MAX: usize = 120;

/// The hard tier on a line of source or a message. The phrases are built
/// with `concat!` so this file passes its own check.
const HARD: &[Rule] = &[
    Rule::Numbered("ruling"),
    Rule::Numbered("milestone"),
    Rule::Issue,
    Rule::Numbered("ticket"),
    Rule::Adr,
    Rule::Phrase(concat!("owner ", "decision")),
    Rule::Phrase(concat!("per the ", "plan")),
    Rule::Phrase(concat!("plan of ", "record")),
    Rule::MemId,
    Rule::CoAuthor,
    Rule::GeneratedWith,
    Rule::ClaudeCode,
    Rule::Robot,
    Rule::Invisible,
];

/// Process words warned about in a message, beside lint-msg's own table,
/// which already carries agent, subagent and orchestrator.
const SOFT: &[&str] = &["session", "advisor", "dogfood", "handoff"];

#[derive(Clone, Copy)]
enum Rule {
    /// The word, then one space and a digit: a numbered reference.
    Numbered(&'static str),
    /// `(issue <digits>)`
    Issue,
    /// `ADR` and three or four digits.
    Adr,
    /// A fixed phrase, case-insensitively.
    Phrase(&'static str),
    /// `#` and eight of A-Z 0-9, at least one a digit and not all of them
    /// hexadecimal, so an eight-digit CSS colour never matches.
    MemId,
    CoAuthor,
    GeneratedWith,
    ClaudeCode,
    Robot,
    /// A bidi control or a stray control character, see `invisible`.
    Invisible,
}

impl Rule {
    fn label(&self) -> &'static str {
        match self {
            Rule::Numbered("ruling") => "numbered ruling",
            Rule::Numbered("milestone") => "numbered milestone",
            Rule::Numbered(_) => "numbered ticket",
            Rule::Issue => "issue number",
            Rule::Adr => "numbered ADR",
            Rule::Phrase(p) => p,
            Rule::MemId => "memory id",
            Rule::CoAuthor => "co-author trailer",
            Rule::GeneratedWith => "generated-with line",
            Rule::ClaudeCode => "Claude Code link",
            Rule::Robot => "robot emoji",
            Rule::Invisible => "bidi or control character",
        }
    }

    fn hits(&self, line: &str) -> bool {
        let lower = line.to_lowercase();
        match self {
            Rule::Numbered(word) => lower.match_indices(word).any(|(i, w)| {
                let rest = &lower.as_bytes()[i + w.len()..];
                starts_word(&lower, i)
                    && rest.first() == Some(&b' ')
                    && rest.get(1).is_some_and(u8::is_ascii_digit)
            }),
            Rule::Issue => lower.match_indices("(issue ").any(|(i, w)| {
                let rest = &lower.as_bytes()[i + w.len()..];
                let digits = leading_digits(rest);
                digits > 0 && rest.get(digits) == Some(&b')')
            }),
            Rule::Adr => lower.match_indices("adr ").any(|(i, w)| {
                let rest = &lower.as_bytes()[i + w.len()..];
                starts_word(&lower, i) && (3..=4).contains(&leading_digits(rest))
            }),
            Rule::Phrase(p) => lower.contains(p),
            Rule::MemId => mem_id(line),
            Rule::CoAuthor => lower.contains(concat!("co-authored", "-by")),
            Rule::GeneratedWith => lower.contains(concat!("generated", " with")),
            Rule::ClaudeCode => lower.contains(concat!("claude.ai", "/code")),
            Rule::Robot => line.contains('\u{1f916}'),
            Rule::Invisible => line.chars().any(invisible),
        }
    }
}

/// A character that reorders or hides text: the bidi controls, and any C0 or
/// C1 control but tab, LF, CR and form feed. ZWJ, ZWNJ and the BOM stay
/// allowed, since emoji sequences and some files use them.
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    ) || (c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\u{000C}'))
}

fn leading_digits(s: &[u8]) -> usize {
    s.iter().take_while(|c| c.is_ascii_digit()).count()
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Nothing word-like stands right before byte `i`.
fn starts_word(s: &str, i: usize) -> bool {
    s[..i].chars().next_back().is_none_or(|c| !word_char(c))
}

fn mem_id(line: &str) -> bool {
    let b = line.as_bytes();
    b.iter().enumerate().any(|(i, &c)| {
        let Some(id) = b.get(i + 1..i + 9) else {
            return false;
        };
        c == b'#'
            && id
                .iter()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && id.iter().any(u8::is_ascii_digit)
            && !id.iter().all(u8::is_ascii_hexdigit)
            && b.get(i + 9).is_none_or(|c| !c.is_ascii_alphanumeric())
    })
}

/// `t3` standing alone: a task id.
fn task_id(line: &str) -> bool {
    line.match_indices('t').any(|(i, _)| {
        let rest = &line[i + 1..];
        let digits = leading_digits(rest.as_bytes());
        starts_word(line, i)
            && digits > 0
            && rest[digits..].chars().next().is_none_or(|c| !word_char(c))
    })
}

/// `m4-` standing alone: the head of a milestone slug.
fn milestone_id(line: &str) -> bool {
    line.match_indices('m').any(|(i, _)| {
        let rest = &line[i + 1..];
        let digits = leading_digits(rest.as_bytes());
        starts_word(line, i) && digits > 0 && rest[digits..].starts_with('-')
    })
}

/// The word, or its plural, with no letter on either side.
fn word_hit(lower: &str, word: &str) -> bool {
    lower.match_indices(word).any(|(i, w)| {
        let rest = &lower[i + w.len()..];
        let rest = rest.strip_prefix('s').unwrap_or(rest);
        lower[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphabetic())
            && rest.chars().next().is_none_or(|c| !c.is_alphabetic())
    })
}

fn ignored_path(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let file = parts.pop().unwrap_or_default();
    IGNORED_FILES.contains(&file) || parts.iter().any(|d| IGNORED_DIRS.contains(d))
}

/// A `.gitignore` line naming something on the ignore list. The list is
/// global through `core.excludesFile`, so a repository's own line for it adds
/// nothing but the tell.
fn agent_ignore_line(line: &str) -> bool {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return false;
    }
    line.trim_start_matches('!')
        .split('/')
        .map(|part| part.trim_end_matches('*'))
        .any(|part| IGNORED_DIRS.contains(&part) || IGNORED_FILES.contains(&part))
}

fn is_gitignore(path: &str) -> bool {
    path.rsplit('/').next() == Some(".gitignore")
}

fn is_markdown(path: &str) -> bool {
    path.ends_with(".md") || path.ends_with(".markdown")
}

#[derive(Debug, Serialize)]
struct Finding {
    path: String,
    /// 0 for a finding about the path itself.
    line: usize,
    tier: &'static str,
    label: &'static str,
    excerpt: String,
}

#[derive(Default)]
struct Report {
    findings: Vec<Finding>,
    /// The lint-exception rulings, read once and only when a soft word hits.
    exceptions: Option<String>,
}

impl Report {
    fn add(
        &mut self,
        path: &str,
        line: usize,
        tier: &'static str,
        label: &'static str,
        text: &str,
    ) {
        let text = text.trim();
        // An invisible character is printed as its escape, so the report
        // does not carry it back to the terminal.
        let text: String = text
            .chars()
            .map(|c| {
                if invisible(c) {
                    format!("\\u{{{:04X}}}", u32::from(c))
                } else {
                    c.to_string()
                }
            })
            .collect();
        let excerpt = match text.char_indices().nth(EXCERPT_MAX) {
            Some((cut, _)) => format!("{}...", &text[..cut]),
            None => text,
        };
        self.findings.push(Finding {
            path: path.to_string(),
            line,
            tier,
            label,
            excerpt,
        });
    }

    fn hard(&self) -> bool {
        self.findings.iter().any(|f| f.tier == "hard")
    }

    fn path(&mut self, path: &str) {
        if ignored_path(path) {
            self.add(path, 0, "hard", "ignored path", path);
        }
    }

    /// One line of a file: the hard tier, and the ignore list in a .gitignore.
    fn source_line(&mut self, path: &str, n: usize, line: &str) {
        for rule in HARD {
            if rule.hits(line) {
                self.add(path, n, "hard", rule.label(), line);
            }
        }
        if is_gitignore(path) && agent_ignore_line(line) {
            self.add(path, n, "hard", "agent ignore line", line);
        }
    }

    /// A commit message, named by `path`: the hard tier, the subject, task
    /// and milestone ids, the soft words, then lint-msg's own tiers, which
    /// print themselves.
    fn message(&mut self, path: &str, text: &str) {
        let before = self.findings.len();
        for (i, line) in text.lines().enumerate() {
            let n = i + 1;
            for rule in HARD {
                if rule.hits(line) {
                    self.add(path, n, "hard", rule.label(), line);
                }
            }
            if n == 1 && line.chars().count() > SUBJECT_MAX {
                self.add(path, n, "hard", "long subject", line);
            }
            if task_id(line) {
                self.add(path, n, "hard", "task id", line);
            }
            if milestone_id(line) {
                self.add(path, n, "hard", "milestone id", line);
            }
            let lower = line.to_lowercase();
            for word in SOFT {
                if word_hit(&lower, word) && !self.cleared(word) {
                    self.add(path, n, "soft", word, line);
                }
            }
        }
        let found_hard = self.findings[before..].iter().any(|f| f.tier == "hard");
        if !lint::lint_text(text) && !found_hard {
            let subject = text.lines().next().unwrap_or_default();
            self.add(path, 1, "hard", "lint-msg provenance", subject);
        }
    }

    fn cleared(&mut self, word: &str) -> bool {
        self.exceptions
            .get_or_insert_with(|| memcli::ruling_bodies("lint-exception").to_lowercase())
            .contains(word)
    }

    fn print(&self, json: bool) {
        if json {
            println!(
                "{}",
                serde_json::to_string(&self.findings).unwrap_or_else(|_| "[]".into())
            );
            return;
        }
        for f in &self.findings {
            println!(
                "{}:{}: {} {}: {}",
                f.path, f.line, f.tier, f.label, f.excerpt
            );
        }
    }
}

/// Every added line of a `git diff -U0`, as (path, line number, text).
/// Header lines are told apart from added lines that happen to start with
/// `++` by where they sit: between `diff --git` and the first hunk.
fn added_lines(diff: &str) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    let mut path = String::new();
    let mut in_header = false;
    let mut next = 0;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            in_header = true;
            path.clear();
        } else if in_header {
            if let Some(p) = line.strip_prefix("+++ ") {
                let p = p.trim_matches('"');
                path = p.strip_prefix("b/").unwrap_or(p).to_string();
            } else if line.starts_with("@@") {
                in_header = false;
                next = hunk_start(line);
            }
        } else if line.starts_with("@@") {
            next = hunk_start(line);
        } else if let Some(text) = line.strip_prefix('+') {
            out.push((path.clone(), next, text.to_string()));
            next += 1;
        }
    }
    out
}

/// The new side's first line number in `@@ -a,b +c,d @@`.
fn hunk_start(header: &str) -> usize {
    header
        .split_whitespace()
        .find_map(|w| w.strip_prefix('+'))
        .and_then(|w| w.split(',').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

fn exempt(globs: &[String], path: &str) -> bool {
    EXEMPT_FILES.contains(&path) || globs.iter().any(|g| covers(g, path))
}

/// Does the pattern claim the path? A pattern with no glob in it is the path
/// itself or a directory holding it; otherwise `*` stops at a slash and `**`
/// crosses one, as in a pathspec.
fn covers(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_end_matches('/');
    if pattern == path {
        return true;
    }
    if !pattern.contains(['*', '?']) {
        return path.starts_with(&format!("{pattern}/"));
    }
    glob(pattern.as_bytes(), path.as_bytes())
}

pub(crate) fn glob(pat: &[u8], s: &[u8]) -> bool {
    match pat.first() {
        None => s.is_empty(),
        Some(b'*') if pat.get(1) == Some(&b'*') => {
            // `a/**/b` covers `a/b` too, so the crossing wildcard may eat the
            // separator that follows it or nothing at all.
            let rest = &pat[2..];
            let rest = if rest.first() == Some(&b'/') {
                &rest[1..]
            } else {
                rest
            };
            (0..=s.len()).any(|i| glob(rest, &s[i..]))
        }
        Some(b'*') => {
            let rest = &pat[1..];
            let stop = s.iter().position(|c| *c == b'/').unwrap_or(s.len());
            (0..=stop).any(|i| glob(rest, &s[i..]))
        }
        Some(b'?') => !s.is_empty() && s[0] != b'/' && glob(&pat[1..], &s[1..]),
        Some(c) => s.first() == Some(c) && glob(&pat[1..], &s[1..]),
    }
}

fn with_spec<'a>(args: &[&'a str], spec: &'a [String]) -> Vec<&'a str> {
    let mut v = args.to_vec();
    v.push("--");
    v.extend(spec.iter().map(String::as_str));
    v
}

fn split_z(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).to_string())
        .collect()
}

fn scan_staged(git: &Git, spec: &[String], globs: &[String], report: &mut Report) {
    let names = git.bytes(&with_spec(
        &[
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--diff-filter=ACMR",
        ],
        spec,
    ));
    for path in split_z(&names) {
        report.path(&path);
    }
    let diff = git.capture(&with_spec(
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--cached",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--diff-filter=ACMR",
        ],
        spec,
    ));
    for (path, n, text) in added_lines(&String::from_utf8_lossy(&diff.stdout)) {
        if EXEMPT_FILES.contains(&path.as_str()) {
            continue;
        }
        // Whatever the file: rustfmt cannot parse a conflict marker, so the
        // fmt check never sees one, and GitHub refuses a push holding a
        // token's shape even in a test fixture.
        if conflict_marker(&text) {
            report.add(&path, n, "hard", "conflict marker", &text);
        }
        if token_shape(&text) {
            report.add(
                &path,
                n,
                "hard",
                "token",
                "a literal token: build it at run time",
            );
        }
        if !is_markdown(&path) && !exempt(globs, &path) {
            report.source_line(&path, n, &text);
        }
    }
}

/// The ours, theirs and diff3 base lines git writes; `=======` alone is a
/// heading rule.
fn conflict_marker(line: &str) -> bool {
    ["<<<<<<<", ">>>>>>>", "|||||||"].iter().any(|marker| {
        line.strip_prefix(marker)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}

/// A Shopify token (`shpat_`, `shpss_`, `shpca_`, `shppa_` and 32 hex) or a
/// GitHub one (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_` and 36 letters or
/// digits): shapes GitHub's push protection refuses.
fn token_shape(line: &str) -> bool {
    let b = line.as_bytes();
    let run = |from: usize, ok: fn(&u8) -> bool| b[from..].iter().take_while(|c| ok(c)).count();
    let shaped = |prefixes: &[&str], ok: fn(&u8) -> bool, len: usize| {
        prefixes.iter().any(|p| {
            line.match_indices(p)
                .any(|(i, _)| starts_word(line, i) && run(i + p.len(), ok) >= len)
        })
    };
    shaped(
        &["shpat_", "shpss_", "shpca_", "shppa_"],
        u8::is_ascii_hexdigit,
        32,
    ) || shaped(
        &["ghp_", "gho_", "ghu_", "ghs_", "ghr_"],
        u8::is_ascii_alphanumeric,
        36,
    )
}

/// The checkout's pnpm store, read through an agent worktree's `node_modules`
/// link too: an install inside the worktree writes through that link and
/// leaves main's `.modules.yaml` pointing at the worktree's store.
fn scan_pnpm_store(top: &Path, report: &mut Report) {
    let path = "node_modules/.modules.yaml";
    let Ok(text) = std::fs::read_to_string(top.join(path)) else {
        return;
    };
    let Ok(modules) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    if let Some(dir) = modules["virtualStoreDir"]
        .as_str()
        .filter(|d| *d != ".pnpm")
    {
        report.add(
            path,
            0,
            "hard",
            "pnpm store moved",
            &format!("virtualStoreDir is {dir}; CI=true pnpm install --offline --frozen-lockfile"),
        );
    }
}

/// Paths are the index's, read off the working tree; a file that will not
/// read as text is binary or gone and has no lines to check.
fn scan_tree(git: &Git, top: &Path, spec: &[String], globs: &[String], report: &mut Report) {
    let names = git.bytes(&with_spec(&["ls-files", "-z", "--full-name"], spec));
    for path in split_z(&names) {
        report.path(&path);
        if is_markdown(&path) || exempt(globs, &path) {
            continue;
        }
        let file = top.join(&path);
        if !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
            continue;
        }
        let Ok(text) = std::fs::read(&file).map(String::from_utf8) else {
            continue;
        };
        let Ok(text) = text else { continue };
        if text.contains('\0') {
            continue;
        }
        for (i, line) in text.lines().enumerate() {
            report.source_line(&path, i + 1, line);
        }
    }
}

fn scan_history(git: &Git, count: usize, spec: &[String], report: &mut Report) {
    let n = count.to_string();
    let log = git.bytes(&with_spec(
        &["log", "-z", "-n", &n, "--format=%h%n%B"],
        spec,
    ));
    for commit in split_z(&log) {
        let (sha, body) = commit.split_once('\n').unwrap_or((&commit, ""));
        report.message(sha, body);
    }
}

/// Untrack every file on the ignore list and take the ignore-list lines out
/// of every tracked .gitignore, staging both. Source is never edited.
fn fix(git: &Git, top: &Path, spec: &[String]) {
    let top_git = Git::at(top);
    let names = split_z(&git.bytes(&with_spec(&["ls-files", "-z", "--full-name"], spec)));
    let ignored: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|p| ignored_path(p))
        .collect();
    if !ignored.is_empty() {
        let mut args = vec!["rm", "--cached", "-q", "--"];
        args.extend(&ignored);
        if top_git.quiet(&args) {
            for p in &ignored {
                warn(format!("hygiene: untracked {p}"));
            }
        } else {
            warn("hygiene: git rm --cached failed; nothing was untracked");
        }
    }
    for path in names.iter().filter(|p| is_gitignore(p) && !ignored_path(p)) {
        let file = top.join(path);
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let kept: Vec<&str> = text.lines().filter(|l| !agent_ignore_line(l)).collect();
        if kept.len() == text.lines().count() {
            continue;
        }
        let mut out = kept.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        if std::fs::write(&file, out).is_ok() && top_git.quiet(&["add", "--", path]) {
            warn(format!("hygiene: took the agent lines out of {path}"));
        }
    }
}

/// What to read. No mode at all is the sweep: the tree and recent history.
pub struct Scope<'a> {
    pub staged: bool,
    pub tree: bool,
    pub history: Option<usize>,
    pub message: Option<&'a Path>,
    pub string: Option<&'a str>,
}

pub fn cmd_hygiene(scope: Scope, path: Option<&Path>, json: bool, fix_it: bool) -> i32 {
    let mut report = Report::default();
    let mut staged_failed = false;
    if let Some(file) = scope.message {
        let Ok(raw) = std::fs::read_to_string(file) else {
            warn(format!("hygiene: cannot read {}", file.display()));
            return exit::USAGE;
        };
        report.message(
            &file.display().to_string(),
            &lint::strip_git_commentary(&raw),
        );
    } else if let Some(text) = scope.string {
        report.message("string", text);
    } else {
        let git = Git::here();
        let Some(top) = git.toplevel() else {
            warn("hygiene: not inside a git repository");
            return exit::USAGE;
        };
        let spec: Vec<String> = path.map(|p| p.display().to_string()).into_iter().collect();
        let globs = memcli::project_hygiene_exempt();
        if fix_it {
            fix(&git, &top, &spec);
        }
        let sweep = !scope.staged && !scope.tree && scope.history.is_none();
        if scope.staged {
            scan_staged(&git, &spec, &globs, &mut report);
            scan_pnpm_store(&top, &mut report);
            let lint = crate::lint_staged::check_staged(&git, &top, &spec);
            let fmt = crate::fmt_staged::check_staged(&git, &top, &spec);
            staged_failed = lint == exit::FAILED || fmt == exit::FAILED;
        }
        if scope.tree || sweep {
            scan_tree(&git, &top, &spec, &globs, &mut report);
        }
        if let Some(n) = scope.history.or(sweep.then_some(SWEEP_COMMITS)) {
            scan_history(&git, n, &spec, &mut report);
        }
    }
    report.print(json);
    if staged_failed || report.hard() {
        exit::FAILED
    } else {
        exit::OK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hard_labels(line: &str) -> Vec<&'static str> {
        HARD.iter()
            .filter(|r| r.hits(line))
            .map(Rule::label)
            .collect()
    }

    #[test]
    fn a_bidi_or_control_character_is_refused() {
        for c in ['\u{202E}', '\u{2066}', '\u{0007}'] {
            let line = format!("let name = \"a{c}b\";");
            assert_eq!(hard_labels(&line), ["bidi or control character"], "{c:?}");
        }
    }

    #[test]
    fn tab_form_feed_zwj_and_bom_are_allowed() {
        for line in [
            "\tindented",
            "page\u{000C}break",
            "\u{1F468}\u{200D}\u{1F469}",
            "\u{FEFF}first line",
        ] {
            assert!(hard_labels(line).is_empty(), "{line:?}");
        }
    }

    #[test]
    fn a_staged_bidi_character_is_refused_and_not_printed_raw() {
        let dir = std::env::temp_dir().join(format!("hygiene-bidi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = Git::at(&dir);
        assert!(git.quiet(&["init", "-q"]));
        std::fs::write(dir.join("a.txt"), "fine\nlet x = \"a\u{202E}b\";\n").unwrap();
        assert!(git.quiet(&["add", "a.txt"]));
        let mut report = Report::default();
        scan_staged(&git, &[], &[], &mut report);
        let _ = std::fs::remove_dir_all(&dir);
        let found: Vec<(&str, usize, &str, &str)> = report
            .findings
            .iter()
            .map(|f| (f.path.as_str(), f.line, f.tier, f.excerpt.as_str()))
            .collect();
        assert_eq!(found, [("a.txt", 2, "hard", "let x = \"a\\u{202E}b\";")]);
    }

    #[test]
    fn a_staged_mem_outbox_file_passes_with_ids_in_it() {
        let dir = std::env::temp_dir().join(format!("hygiene-outbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = Git::at(&dir);
        assert!(git.quiet(&["init", "-q"]));
        let line = format!("{{\"body\": \"see #{}\"}}\n", "QZ7RKWVM");
        for name in [".mem-outbox.json", "notes.json"] {
            std::fs::write(dir.join(name), &line).unwrap();
        }
        assert!(git.quiet(&["add", "-f", ".mem-outbox.json", "notes.json"]));
        let mut report = Report::default();
        scan_staged(&git, &[], &[], &mut report);
        let flagged: Vec<&str> = report.findings.iter().map(|f| f.path.as_str()).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(flagged, ["notes.json"]);
    }

    /// Push protection and rustfmt read every file alike, so neither a
    /// conflict marker nor a token shape is let through in a test or a page.
    #[test]
    fn a_staged_conflict_marker_or_token_is_refused_in_any_file() {
        let dir = std::env::temp_dir().join(format!("hygiene-shapes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        let git = Git::at(&dir);
        assert!(git.quiet(&["init", "-q"]));
        let token = format!("shpat_{}", "0123456789abcdef".repeat(2));
        let github = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
        let marker = format!("{} HEAD", "<".repeat(7));
        let theirs = format!("{} t2", ">".repeat(7));
        for (name, text) in [
            ("tests/fixture.rs", format!("let t = \"{token}\";\n")),
            ("notes.md", format!("{marker}\nours\n=======\n{theirs}\n")),
            ("src/a.rs", format!("// {github}\n")),
            (
                "src/ok.rs",
                format!("// shpat_ then 32 hex\n// {}\n=======\n", "<".repeat(6)),
            ),
        ] {
            std::fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
            std::fs::write(dir.join(name), text).unwrap();
        }
        assert!(git.quiet(&["add", "-A"]));
        let mut report = Report::default();
        scan_staged(&git, &[], &["tests/**".to_string()], &mut report);
        let _ = std::fs::remove_dir_all(&dir);
        let mut flagged: Vec<(&str, usize, &str)> = report
            .findings
            .iter()
            .map(|f| (f.path.as_str(), f.line, f.label))
            .collect();
        flagged.sort();
        assert_eq!(
            flagged,
            [
                ("notes.md", 1, "conflict marker"),
                ("notes.md", 4, "conflict marker"),
                ("src/a.rs", 1, "token"),
                ("tests/fixture.rs", 1, "token"),
            ]
        );
        assert!(
            report.findings.iter().all(|f| !f.excerpt.contains(&token)),
            "a token is never printed back"
        );
    }

    /// A script that resolved a zdiff3 conflict kept the base marker, and
    /// the hook let `||||||| parent of f4caf22f` through (ebdfy-admin m59).
    #[test]
    fn a_staged_diff3_base_marker_is_refused_and_a_table_row_is_not() {
        let dir = std::env::temp_dir().join(format!("hygiene-diff3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = Git::at(&dir);
        assert!(git.quiet(&["init", "-q"]));
        let base = "|".repeat(7);
        let text = format!("ours\n{base} parent of f4caf22f\nbase\n{base}\n| a | b |\n");
        std::fs::write(dir.join("side.tsx"), text).unwrap();
        assert!(git.quiet(&["add", "-A"]));
        let mut report = Report::default();
        scan_staged(&git, &[], &[], &mut report);
        let _ = std::fs::remove_dir_all(&dir);
        let flagged: Vec<(&str, usize, &str)> = report
            .findings
            .iter()
            .filter(|f| f.label == "conflict marker")
            .map(|f| (f.path.as_str(), f.line, f.label))
            .collect();
        assert_eq!(
            flagged,
            [
                ("side.tsx", 2, "conflict marker"),
                ("side.tsx", 4, "conflict marker"),
            ]
        );
    }

    // The numbered shapes are built at run time so this file stays clean
    // under its own check.
    #[test]
    fn each_hard_rule_names_its_shape() {
        for (line, label) in [
            (
                format!("cached because Ruling {} says so", 4),
                "numbered ruling",
            ),
            (format!("shipped in milestone {}", 2), "numbered milestone"),
            (format!("see (issue {})", 381), "issue number"),
            (format!("ticket {} asked for it", 7), "numbered ticket"),
            (format!("ADR {} covers this", "0012"), "numbered ADR"),
            (format!("see #{}", "QZ7RKWVM"), "memory id"),
            (format!("{}-By: x", "Co-Authored"), "co-author trailer"),
            (
                format!("{} with a tool", "Generated"),
                "generated-with line",
            ),
            (
                format!("https://{}/code/x", "claude.ai"),
                "Claude Code link",
            ),
            ("done \u{1f916}".to_string(), "robot emoji"),
        ] {
            assert_eq!(hard_labels(&line), vec![label], "for {line:?}");
        }
    }

    #[test]
    fn ordinary_lines_pass_the_hard_tier() {
        for line in [
            "the overruling of the default",
            "milestones are listed in order",
            "an ADR template",
            "issue the refund",
            "color: #AABBCCDD;",
            "color: #ABCDEF12;",
            "a fixture id #ABCDEFGH",
            "a longer run #ABCDEFGH1",
        ] {
            assert!(hard_labels(line).is_empty(), "should pass: {line:?}");
        }
    }

    #[test]
    fn task_and_milestone_ids_only_standing_alone() {
        assert!(task_id("Finish t3 first"));
        assert!(task_id("t12."));
        assert!(!task_id("Rename the t3a column"));
        assert!(!task_id("at3 is a word"));
        assert!(milestone_id("Close m4-ui"));
        assert!(!milestone_id("the m4 board"));
        assert!(!milestone_id("rm4-x"));
    }

    #[test]
    fn the_ignore_list_matches_at_any_depth() {
        for p in [
            "CLAUDE.md",
            "app/AGENTS.md",
            ".claude/settings.json",
            "a/b/agent-memory/x.md",
            "opencode.jsonc",
        ] {
            assert!(ignored_path(p), "{p}");
        }
        for p in ["README.md", "src/claude.rs", "docs/CLAUDE.md.txt"] {
            assert!(!ignored_path(p), "{p}");
        }
        for l in [
            ".claude",
            "/.claude/",
            "**/agent-memory/",
            "opencode.json*",
            ".claude/worktrees/",
        ] {
            assert!(agent_ignore_line(l), "{l}");
        }
        for l in ["node_modules", "# .claude", "", "target/"] {
            assert!(!agent_ignore_line(l), "{l}");
        }
    }

    #[test]
    fn added_lines_carry_their_new_line_numbers() {
        let diff = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -2,0 +3,2 @@ fn x()
+one
+++two
@@ -9 +10 @@
-old
+three
diff --git a/b.txt b/b.txt
new file mode 100644
--- /dev/null
+++ b/b.txt
@@ -0,0 +1 @@
+four
";
        let got: Vec<(String, usize, String)> = added_lines(diff);
        let want = [
            ("src/a.rs", 3, "one"),
            ("src/a.rs", 4, "++two"),
            ("src/a.rs", 10, "three"),
            ("b.txt", 1, "four"),
        ];
        assert_eq!(got.len(), want.len());
        for ((p, n, t), (wp, wn, wt)) in got.iter().zip(want) {
            assert_eq!((p.as_str(), *n, t.as_str()), (wp, wn, wt));
        }
    }

    #[test]
    fn a_pattern_covers_the_paths_its_pathspec_would() {
        assert!(covers("engine/src/data.rs", "engine/src/data.rs"));
        assert!(covers("engine", "engine/src/data.rs"));
        assert!(covers("engine/", "engine/src/data.rs"));
        assert!(covers("engine/tests/*.rs", "engine/tests/repeat.rs"));
        assert!(covers("engine/**/*.rs", "engine/src/a/b.rs"));
        assert!(covers("docs/**", "docs/plan/11.md"));
        // `*` stops at a separator; `**` is how a pattern crosses one.
        assert!(!covers("engine/*.rs", "engine/src/data.rs"));
        assert!(!covers("engine/src/data.rs", "engine/src/data.rs.bak"));
        assert!(!covers("engine", "engineer/x.rs"));
        assert!(!covers("host-web/src/*.ts", "engine/src/data.rs"));
    }
}
