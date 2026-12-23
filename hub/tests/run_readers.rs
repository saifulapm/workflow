//! A project that runs several milestones at once has no single `runner`,
//! `milestone` or `handoff_at`: its own say nothing about a run, and each run
//! has its own in `runners`. A reader of the project's own was missed when
//! that came in, twice, and one of them would have deployed another run's
//! unfinished branch. So the source is read for every place that names one of
//! the three, and a place that is not known to be right fails here.

use std::path::Path;

/// The places that may name one, by file and function. A function that asks
/// `row_of` for the run it is about needs no line here.
const KNOWN: &[(&str, &str)] = &[
    // `runs` and `row_of` make a row for one run, and these read that row.
    ("hub/src/nudge.rs", "as_row"),
    ("hub/src/nudge.rs", "park"),
    ("hub/src/nudge.rs", "asked"),
    ("hub/src/nudge.rs", "live"),
    ("hub/src/nudge.rs", "round"),
    ("hub/src/nudge.rs", "deliver"),
    // `summary_of` clears the project's own and gives each run a summary.
    ("hubpages/src/page_home.rs", "one_run"),
    ("hubpages/src/page_home.rs", "plain_summary"),
    ("hubpages/src/page_home.rs", "lifecycle_stage"),
    // A request's own field, a finding's, or an argument of mem's.
    ("hub/src/local.rs", "route"),
    ("hub/src/local.rs", "on_resume"),
    ("hub/src/mcp.rs", "tick_milestone_schema"),
    ("hub/src/mcp.rs", "tick_milestone"),
    ("hub/src/mcp.rs", "finding_schema"),
    ("hub/src/mcp.rs", "add_finding"),
    ("hub/src/memserve.rs", "refusal"),
    ("hub/src/parked.rs", "record_again"),
    ("hubpages/src/page_evidence.rs", "finding_rows"),
    ("hubpages/src/page_new.rs", "finding_post"),
];

/// Every `(file, function)` of `source` that names one of the three in
/// quotes and asks `row_of` for no run. The unit tests at a file's end and
/// its comments are no reader.
fn readers(file: &str, source: &str) -> Vec<(String, String)> {
    let source = source.split("\nmod tests {").next().unwrap_or_default();
    let mut functions: Vec<(String, String)> = vec![(String::new(), String::new())];
    for line in source.lines().filter(|l| !l.trim().starts_with("//")) {
        if let Some((_, rest)) = line.split_once("fn ")
            && let Some((name, _)) = rest.split_once(['(', '<'])
            && !name.is_empty()
            && name.chars().all(|c| c == '_' || c.is_alphanumeric())
        {
            functions.push((name.to_string(), String::new()));
        }
        let body = &mut functions.last_mut().unwrap().1;
        body.push_str(line);
        body.push('\n');
    }
    functions
        .into_iter()
        .filter(|(_, body)| {
            ["\"runner\"", "\"milestone\"", "\"handoff_at\""]
                .iter()
                .any(|key| body.contains(key))
                && !body.contains("row_of(")
        })
        .map(|(name, _)| (file.to_string(), name))
        .collect()
}

#[test]
fn each_reader_of_a_projects_single_run_is_a_known_one() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    for folder in ["hub/src", "hubpages/src"] {
        for entry in std::fs::read_dir(top.join(folder)).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            if name.ends_with(".rs") {
                let source = std::fs::read_to_string(entry.path()).unwrap();
                found.extend(readers(&format!("{folder}/{name}"), &source));
            }
        }
    }
    let known = |(file, name): &(String, String)| KNOWN.contains(&(file.as_str(), name.as_str()));
    let new: Vec<_> = found.iter().filter(|place| !known(place)).collect();
    assert!(
        new.is_empty(),
        "{new:?} read a project's runner, milestone or handoff_at, which in a parallel project \
         are no run's. Read the run's own row (nudge::row_of, page_home::summary_of), test it on \
         a project set parallel, and only then list it in KNOWN"
    );
    let gone: Vec<_> = KNOWN
        .iter()
        .filter(|(file, name)| !found.iter().any(|(f, n)| f == file && n == name))
        .collect();
    assert!(gone.is_empty(), "no reader any more: {gone:?}");
}

/// The reader that was missed, as it was and as it is.
#[test]
fn a_job_named_for_the_projects_own_milestone_is_a_reader() {
    let was = r#"
/// `cloud-<project>-<milestone>`, from the project's open milestone in mem.
pub(crate) fn job_name(project: &str) -> Result<String, Outcome> {
    let rows = MemCli::new().read(&["projects", "--json"]).rows("projects");
    let milestone = rows
        .iter()
        .find(|row| row["name"].as_str() == Some(project))
        .and_then(|row| row["milestone"].as_str());
"#;
    let place = ("f.rs".to_string(), "job_name".to_string());
    assert_eq!(readers("f.rs", was), [place]);
    let is = was.replace("row[\"milestone\"]", "row_of(row, session)?[\"milestone\"]");
    assert_eq!(readers("f.rs", &is), []);
}
