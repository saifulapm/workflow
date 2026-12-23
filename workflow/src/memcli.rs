//! Everything the workflow asks mem. Process state lives there and nowhere
//! else, and the registry is never re-implemented here.
//!
//! A filtered read that matches nothing prints `{"items":[]}` and exits 1, so
//! the array is the answer and the exit code is not.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::Deserialize;

/// The project a directory belongs to, as `mem project current --json` names
/// it.
#[derive(Debug, Clone, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// The checkout the answer was read in; null when mem was told the project
    /// by name from outside one.
    pub root: Option<String>,
    /// Where a child project lives under `root`; absent on a root project.
    #[serde(default)]
    pub subdir: Option<String>,
}

/// One project of `mem projects --json`: only what `go` reads of it.
#[derive(Debug, Clone, Deserialize)]
pub struct ProjectRow {
    pub name: String,
    /// The paths of this project's checkouts on this machine.
    #[serde(default)]
    pub checkouts: Vec<String>,
    #[serde(default)]
    pub roadmap_status: Option<String>,
    /// Where a child project lives under its root's checkout.
    #[serde(default)]
    pub subdir: Option<String>,
    /// The linked worktree recorded for it on this machine.
    #[serde(default)]
    pub worktree: Option<String>,
    /// Several milestones of it may run at once (`mem project set parallel`).
    #[serde(default)]
    pub parallel: bool,
    /// Each start of it takes a group of milestones (`workflow go --wide`).
    #[serde(default)]
    pub wide: bool,
    /// "<when> by <who>" while the project is paused.
    #[serde(default)]
    pub paused: Option<String>,
    /// The machine whose local hub carries this project's milestones to the
    /// cloud (`mem project set cloud`).
    #[serde(default)]
    pub cloud: Option<String>,
    /// The machine and amx session running it, while one does.
    #[serde(default)]
    pub runner: Option<Runner>,
    /// A parallel project's runs, one for each milestone; its `runner`,
    /// `milestone` and `handoff_at` say nothing of them.
    #[serde(default)]
    pub runners: Vec<Runner>,
    /// Its origin remote, normalized; none for a project without one.
    #[serde(default)]
    pub remote: Option<String>,
    /// The roadmap's first open milestone.
    #[serde(default)]
    pub milestone: Option<String>,
    /// When the latest handoff was written, RFC 3339.
    #[serde(default)]
    pub handoff_at: Option<String>,
    /// The project's own device (`mem project set device`), and the machine
    /// that wrote it.
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub device_by: Option<String>,
    /// A theme's `NAME=<pass entry>` lines for `device with-secrets`.
    #[serde(default)]
    pub cloud_secrets: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Runner {
    pub machine: String,
    pub id: String,
    #[serde(default)]
    pub since: Option<String>,
    /// The run's first start: a woken run recorded again keeps it, while
    /// `since` moves on.
    #[serde(default)]
    pub first: Option<String>,
    /// The cloud sessions that ran this milestone before the one recorded.
    #[serde(default)]
    pub earlier: Vec<String>,
    /// A cloud run's milestone.
    #[serde(default)]
    pub milestone: Option<String>,
    /// The claude.ai account a cloud run's Project runs on, "work" or "main".
    #[serde(default)]
    pub account: Option<String>,
    /// For a row of `runners`: whether its milestone is ticked, and when its
    /// own latest handoff was written.
    #[serde(default)]
    pub landed: bool,
    #[serde(default)]
    pub handoff_at: Option<String>,
}

impl ProjectRow {
    /// A parallel project as the cloud run of `slug` alone would have it read:
    /// what asks about a project's one run then asks about that one.
    pub fn as_cloud_run(&self, slug: &str) -> ProjectRow {
        let run = self
            .runners
            .iter()
            .find(|run| run.machine == "cloud" && run.milestone.as_deref() == Some(slug));
        ProjectRow {
            milestone: Some(slug.to_string()),
            handoff_at: run.and_then(|run| run.handoff_at.clone()),
            runner: run.cloned(),
            ..self.clone()
        }
    }

    /// The latest handoff of what this row reads as running.
    pub fn handoff(&self) -> Option<String> {
        match &self.milestone {
            Some(slug) if self.parallel => milestone_handoff(&self.name, slug),
            _ => handoff(&self.name),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Projects {
    projects: Vec<ProjectRow>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    pub path: String,
}

#[derive(Debug, Deserialize)]
struct Items {
    items: Vec<Item>,
}

/// A question as `mem show <id> --json` and `mem questions --json` print it:
/// only what a thread's wait and its start read of it.
#[derive(Debug, Clone, Deserialize)]
pub struct Question {
    pub id: String,
    pub short_id: String,
    #[serde(default)]
    pub answered: bool,
    #[serde(default)]
    pub answer: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// The project it was asked in; none for a global question.
    #[serde(default)]
    pub project: Option<String>,
    /// The question that replaced it, which is the one to answer.
    #[serde(default)]
    pub superseded_by: Option<String>,
    /// Who it is for: saiful, human or orchestrator.
    #[serde(default)]
    pub audience: Option<String>,
    /// The amx session that asked it; none for a cloud thread's.
    #[serde(default)]
    pub session: Option<String>,
}

impl Question {
    /// When it was asked, read from its ULID: mem's `created` is a date.
    pub fn asked(&self) -> Option<jiff::Timestamp> {
        ulid_time(&self.id)
    }
}

/// The time a mem id, a ULID, was made at.
pub fn ulid_time(id: &str) -> Option<jiff::Timestamp> {
    const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut ms: i64 = 0;
    for c in id.get(..10)?.bytes() {
        let digit = CROCKFORD
            .iter()
            .position(|&d| d == c.to_ascii_uppercase())?;
        ms = ms * 32 + digit as i64;
    }
    jiff::Timestamp::from_millisecond(ms).ok()
}

/// A log line as `mem log --json` lists it. Its title is the line, cut at
/// about 98 characters.
#[derive(Debug, Deserialize)]
pub struct LogLine {
    pub id: String,
    #[serde(default)]
    pub project: Option<String>,
    /// Its text, which mem's listing cuts at 100 bytes.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    path: PathBuf,
}

#[derive(Debug, Deserialize)]
struct LogLines {
    items: Vec<LogLine>,
}

/// `project`'s own log lines, newest first; `None` when mem cannot say. A
/// `merged` line names two shas, so a cut one is read whole from its file.
pub fn log_lines(project: &str) -> Option<Vec<LogLine>> {
    let (ok, out) = capture(&["log", "--project", project, "--limit", "5000", "--json"])?;
    if !ok {
        return None;
    }
    let mut lines: Vec<LogLine> = serde_json::from_str::<LogLines>(&out)
        .ok()?
        .items
        .into_iter()
        .filter(|line| line.project.as_deref() == Some(project))
        .collect();
    for line in &mut lines {
        if line.title.starts_with("merged ")
            && line.title.ends_with('…')
            && let Ok(text) = std::fs::read_to_string(&line.path)
            && let Some(whole) = text.split("+++\n").nth(2)
        {
            line.title = whole.trim().to_string();
        }
    }
    lines.sort_by(|a, b| b.id.cmp(&a.id));
    Some(lines)
}

/// `mem log <text>`.
pub fn log(project: &str, text: &str) -> bool {
    silent(&["log", text, "--project", project])
}

#[derive(Debug, Deserialize)]
struct Questions {
    items: Vec<Question>,
}

#[derive(Debug, Deserialize)]
struct ProjectQuestions {
    questions: Vec<Question>,
}

/// `project`'s own questions, answered or not, newest first; `None` when
/// mem cannot say. A project with none exits 1 with an empty list, so the
/// list is the answer and the exit code is not.
pub fn questions(project: &str) -> Option<Vec<Question>> {
    let (_, out) = capture(&["questions", "--json", "--project", project])?;
    let all = serde_json::from_str::<ProjectQuestions>(&out)
        .ok()?
        .questions;
    Some(
        all.into_iter()
            .filter(|q| q.project.as_deref() == Some(project) && q.superseded_by.is_none())
            .collect(),
    )
}

/// The question `id` names, `None` when mem knows none.
pub fn question(id: &str) -> Option<Question> {
    let (ok, out) = capture(&["show", id, "--json"])?;
    if !ok {
        return None;
    }
    let mut items = serde_json::from_str::<Questions>(&out).ok()?.items;
    (items.len() == 1).then(|| items.remove(0))
}

/// The file at the top of a checkout that carries the writes mem's store has
/// not taken yet, `mem share export`'s.
pub const OUTBOX_FILE: &str = ".mem-outbox.json";

pub fn bin() -> String {
    match std::env::var("WORKFLOW_MEM") {
        Ok(v) if !v.is_empty() => v,
        _ => "mem".to_string(),
    }
}

fn capture(args: &[&str]) -> Option<(bool, String)> {
    let out = Command::new(bin())
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
    ))
}

fn silent(args: &[&str]) -> bool {
    Command::new(bin())
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The project mem files the working directory under. Exit 1 there means
/// unknown, which is a fine answer: the caller decides what to do without an
/// identity.
pub fn project_current() -> Option<Project> {
    let (ok, out) = capture(&["project", "current", "--json"])?;
    if !ok {
        return None;
    }
    let p: Project = serde_json::from_str(&out).ok()?;
    if p.id.is_empty() { None } else { Some(p) }
}

/// Every project of the store, `None` when mem cannot say.
pub fn projects() -> Option<Vec<ProjectRow>> {
    let (ok, out) = capture(&["projects", "--json"])?;
    if !ok {
        return None;
    }
    parse_projects(&out)
}

pub fn parse_projects(text: &str) -> Option<Vec<ProjectRow>> {
    serde_json::from_str::<Projects>(text)
        .ok()
        .map(|p| p.projects)
}

/// A project's roadmap text, verbatim. `None` when mem cannot be run or
/// refuses; a project with no roadmap prints nothing, which is an empty text.
pub fn roadmap(project: &str) -> Option<String> {
    let (ok, out) = capture(&["roadmap", "--project", project])?;
    ok.then_some(out)
}

/// Open a ticked milestone of `project`'s roadmap again; false when mem
/// cannot or will not.
pub fn untick_milestone(project: &str, slug: &str) -> bool {
    silent(&["roadmap", "--project", project, "--untick", slug])
}

/// A project's wiki page, verbatim. `None` when there is none or mem cannot
/// say.
pub fn wiki(project: &str, slug: &str) -> Option<String> {
    let (ok, out) = capture(&["wiki", slug, "--project", project])?;
    ok.then_some(out)
}

/// A milestone's stored plan: `Ok(None)` when mem has none, `Err` with mem's
/// words when it cannot say, so a caller never takes a failed read for an
/// empty plan and writes over the real one.
pub fn stored_plan(project: &str, slug: &str) -> Result<Option<String>, String> {
    let out = Command::new(bin())
        .args(["plan", slug, "--project", project])
        .output()
        .map_err(|e| format!("cannot run {}: {e}", bin()))?;
    let err = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
    } else if err.contains("no stored plan") {
        Ok(None)
    } else {
        Err(err.trim().to_string())
    }
}

/// Store `text` as a milestone's plan; `Err` with mem's words on a refusal.
pub fn set_stored_plan(project: &str, slug: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new(bin())
        .args(["plan", slug, "--project", project, "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", bin()))?;
    let wrote = child
        .stdin
        .take()
        .map(|mut stdin| stdin.write_all(text.as_bytes()));
    let out = child
        .wait_with_output()
        .map_err(|e| format!("mem plan: {e}"))?;
    match wrote {
        Some(Ok(())) if out.status.success() => Ok(()),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

/// A project's latest handoff, verbatim. `None` when there is none or mem
/// cannot say.
pub fn handoff(project: &str) -> Option<String> {
    let (ok, out) = capture(&["handoff", "--project", project])?;
    ok.then_some(out)
}

/// The latest handoff of one milestone of a parallel project, as
/// [`handoff`] reads a project's.
pub fn milestone_handoff(project: &str, slug: &str) -> Option<String> {
    let out = Command::new(bin())
        .args(["handoff", "--project", project])
        .env("MEM_MILESTONE", slug)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// The latest handoff of one milestone, and when it was written.
pub fn milestone_handoff_at(project: &str, slug: &str) -> Option<(jiff::Timestamp, String)> {
    let out = Command::new(bin())
        .args(["handoff", "--project", project, "--json"])
        .env("MEM_MILESTONE", slug)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    Some((
        ulid_time(doc["id"].as_str()?)?,
        doc["body"].as_str()?.to_string(),
    ))
}

#[derive(Debug, Deserialize)]
struct FindingRows {
    items: Vec<FindingRow>,
}

#[derive(Debug, Deserialize)]
struct FindingRow {
    short_id: String,
    #[serde(default)]
    title: String,
}

/// The ids, each with its `#`, of the findings of `project` filed against
/// milestone `slug` that nothing has fixed. A `polish:` finding is left out:
/// it waits on Saiful's verdict, which the next milestone reads at its start.
/// `Err` when mem cannot say, which is never an answer of none.
pub fn open_findings(project: &str, slug: &str) -> Result<Vec<String>, String> {
    let args = [
        "finding",
        "list",
        "--open",
        "--milestone",
        slug,
        "--project",
        project,
        "--json",
    ];
    let failed = || format!("cannot read the open findings of {slug} in {project}");
    let (ok, out) = capture(&args).ok_or_else(failed)?;
    if !ok {
        return Err(failed());
    }
    let rows = serde_json::from_str::<FindingRows>(&out).map_err(|_| failed())?;
    Ok(rows
        .items
        .into_iter()
        .filter(|row| !row.title.starts_with("polish:"))
        .map(|row| format!("#{}", row.short_id))
        .collect())
}

/// `mem project set paused <who>`: mem stamps the time.
pub fn set_paused(project: &str, who: &str) -> bool {
    silent(&["project", "set", "paused", who, "--project", project])
}

/// `mem project set wide on`: each start takes a group until it is unset.
pub fn set_wide(project: &str) -> bool {
    silent(&["project", "set", "wide", "on", "--project", project])
}

/// `mem project set runner <machine> <id>`: mem stamps the time.
pub fn set_runner(project: &str, machine: &str, id: &str) -> bool {
    silent(&[
        "project",
        "set",
        "runner",
        machine,
        id,
        "--project",
        project,
    ])
}

/// `mem project set runner <machine> <id> --milestone <slug>`: the run of one
/// milestone of a parallel project.
pub fn set_milestone_runner(project: &str, machine: &str, id: &str, slug: &str) -> bool {
    silent(&[
        "project",
        "set",
        "runner",
        machine,
        id,
        "--milestone",
        slug,
        "--project",
        project,
    ])
}

/// `mem project set runner cloud <session> --milestone <slug>`, with the
/// claude.ai account the environment's `WORKFLOW_ACCOUNT` names, when it
/// names one.
pub fn set_cloud_runner(project: &str, session: &str, slug: &str) -> bool {
    let account = std::env::var("WORKFLOW_ACCOUNT").unwrap_or_default();
    let account = account.trim();
    let mut args = vec![
        "project",
        "set",
        "runner",
        "cloud",
        session,
        "--milestone",
        slug,
        "--project",
        project,
    ];
    if !account.is_empty() {
        args.extend(["--account", account]);
    }
    silent(&args)
}

/// `mem sync`: one round with the hub's store, done when it says performed.
pub fn sync() -> bool {
    capture(&["sync", "--json"]).is_some_and(|(ok, out)| {
        ok && serde_json::from_str::<serde_json::Value>(&out)
            .is_ok_and(|doc| doc["sync"] == "performed")
    })
}

/// `mem sync`, and how many writes still wait in the outbox after it: 0
/// once it says performed, which it says only with none waiting. `None`
/// when mem fails, or the store's writes stopped landing here, so that what
/// this replica reads cannot be trusted either.
pub fn sync_outbox() -> Option<u64> {
    let (ok, out) = capture(&["sync", "--json"])?;
    let doc: serde_json::Value = serde_json::from_str(&out).ok()?;
    if !ok {
        return None;
    }
    if doc["sync"] == "performed" {
        return Some(0);
    }
    doc["outbox"].as_u64().filter(|n| *n > 0)
}

/// How far this machine's replica of the store is; both `None` on a machine
/// that never shared, which has no other machine's writes to wait for.
#[derive(Debug, Deserialize)]
pub struct Reached {
    /// It holds every write up to this one.
    pub seq: Option<u64>,
    /// The highest write it has seen, its own among them. A mem from before
    /// this key leaves it out.
    #[serde(default)]
    pub top: Option<u64>,
}

/// Wait, for up to three rounds with the store, until it has every write made
/// here; `Err` with mem's words when it may not. Another machine's writes may
/// still be on their way, and what came is in the answer.
pub fn in_step() -> Result<Reached, String> {
    let mut why = "mem sync failed".to_string();
    for _ in 0..3 {
        let Some((true, out)) = capture(&["sync", "--json"]) else {
            continue;
        };
        let doc: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
        if doc["sync"] == "performed" || (doc["sync"].is_string() && doc["outbox"].is_null()) {
            return serde_json::from_value(doc).map_err(|e| format!("mem sync: {e}"));
        }
        why = doc["detail"].as_str().unwrap_or(&why).to_string();
    }
    Err(why)
}

/// `mem roadmap --tick <slug>`.
pub fn tick(project: &str, slug: &str) -> bool {
    silent(&["roadmap", "--tick", slug, "--project", project])
}

/// `mem share export`: the writes the store has not taken, staged in the
/// checkout's outbox file.
pub fn share_export() -> bool {
    silent(&["share", "export"])
}

pub fn unset_runner(project: &str) -> bool {
    silent(&["project", "unset", "runner", "--project", project])
}

/// `mem project unset runner --milestone <slug>`: the run of one milestone of
/// a parallel project is over.
pub fn unset_milestone_runner(project: &str, slug: &str) -> bool {
    silent(&[
        "project",
        "unset",
        "runner",
        "--milestone",
        slug,
        "--project",
        project,
    ])
}

pub fn unset_paused(project: &str) -> bool {
    silent(&["project", "unset", "paused", "--project", project])
}

/// A choice this project declared with `mem project set <key>`.
///
/// Read straight out of the document rather than modelled on [`Project`],
/// which is how mem holds it: mem stores the choice and hands it to whoever
/// needs it. `None` covers both an unregistered checkout and one that never
/// chose.
pub fn project_choice(key: &str) -> Option<String> {
    let (ok, out) = capture(&["project", "current", "--json"])?;
    if !ok {
        return None;
    }
    let doc: serde_json::Value = serde_json::from_str(&out).ok()?;
    let name = doc.get(key)?.as_str()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The test command `mem project set verify` holds for the named project,
/// trimmed: empty when none is set. `None` when mem cannot answer, which is
/// not the same as no command.
pub fn project_verify(project: &str) -> Option<String> {
    let (ok, out) = capture(&["project", "current", "--json", "--project", project])?;
    if !ok {
        return None;
    }
    let doc: serde_json::Value = serde_json::from_str(&out).ok()?;
    Some(
        doc["verify"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string(),
    )
}

/// The path globs this project keeps out of the hygiene check, `mem project
/// set hygiene-exempt`, split the way a Files line is.
pub fn project_hygiene_exempt() -> Vec<String> {
    project_choice("hygiene_exempt")
        .map(|globs| split_patterns(&globs))
        .unwrap_or_default()
}

/// Whitespace-separated globs, double quotes around one that contains a space.
pub fn split_patterns(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for c in line.chars() {
        match c {
            '"' => in_quotes = !in_quotes,
            c if c.is_ascii_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Does this directory belong to a project mem knows? The hook's half of the
/// fire condition, and no JSON is needed to answer it.
pub fn knows_this_checkout() -> bool {
    silent(&["project", "current"])
}

fn rulings(rtype: &str) -> Vec<Item> {
    let Some((_, out)) = capture(&[
        "log", "--kind", "ruling", "--type", rtype, "--limit", "100", "--json",
    ]) else {
        return Vec::new();
    };
    serde_json::from_str::<Items>(&out)
        .map(|i| i.items)
        .unwrap_or_default()
}

/// The bodies of every ruling of a type, run together. What a ruling *says* is
/// what clears a named term.
pub fn ruling_bodies(rtype: &str) -> String {
    let mut body = String::new();
    for item in rulings(rtype) {
        if let Ok(text) = std::fs::read_to_string(PathBuf::from(&item.path)) {
            body.push_str(&text);
            body.push('\n');
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trailing_newline_does_not_eat_the_last_pattern() {
        let line = "apps/admin/src/** pnpm-lock.yaml apps/platform/test/storefront.test.ts\n";
        assert_eq!(
            split_patterns(line),
            vec![
                "apps/admin/src/**",
                "pnpm-lock.yaml",
                "apps/platform/test/storefront.test.ts"
            ]
        );
        assert_eq!(split_patterns("a.rs\n\nb.rs\r\n"), vec!["a.rs", "b.rs"]);
    }

    #[test]
    fn quotes_keep_a_pattern_with_a_space_whole() {
        assert_eq!(
            split_patterns("a/b \"one path/with space.php\" c"),
            vec!["a/b", "one path/with space.php", "c"]
        );
        assert_eq!(
            split_patterns("\"one file.rs\" two.rs\n"),
            vec!["one file.rs", "two.rs"]
        );
        assert!(split_patterns("   ").is_empty());
    }

    #[test]
    fn the_projects_listing_reads_only_what_go_needs() {
        let text = r#"{"projects":[
            {"name":"alpha","checkouts":["/a","/b"],"roadmap_status":"approved","items":3},
            {"name":"beta","checkouts":[],"roadmap_status":null}
        ]}"#;
        let rows = parse_projects(text).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "alpha");
        assert_eq!(rows[0].checkouts, ["/a", "/b"]);
        assert_eq!(rows[0].roadmap_status.as_deref(), Some("approved"));
        assert!(rows[1].checkouts.is_empty());
        assert_eq!(rows[1].roadmap_status, None);
        assert!(parse_projects("not json").is_none());
    }
}
