use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;

/// A store in memory: path to body.
#[derive(Default)]
struct Store(BTreeMap<String, String>);

impl Files for Store {
    fn read(&self, path: &str) -> Option<String> {
        self.0.get(path).cloned()
    }

    fn list(&self, prefix: &str) -> Vec<(String, String)> {
        self.0
            .range(prefix.to_string()..)
            .take_while(|(path, _)| path.starts_with(prefix))
            .map(|(path, body)| (path.clone(), body.clone()))
            .collect()
    }

    fn projects(&self) -> Vec<String> {
        self.0
            .keys()
            .filter_map(|path| {
                path.strip_prefix("projects/")?
                    .strip_suffix("/project.toml")
            })
            .map(str::to_string)
            .collect()
    }
}

const ALPHA: &str = "01K0000000000000000000ALPH";
const BETA: &str = "01K0000000000000000000BETA";

impl Store {
    fn project(&mut self, id: &str, name: &str) {
        self.0.insert(
            format!("projects/{id}/project.toml"),
            format!("id = \"{id}\"\nname = \"{name}\"\ncreated = \"2026-10-01T09:00:00Z\"\n"),
        );
    }

    /// An item in `project`, its frontmatter lines given whole.
    fn item(&mut self, project: &str, id: &str, name: &str, kind: &str, title: &str, extra: &str) {
        self.0.insert(
            format!("projects/{project}/items/{id}.md"),
            format!(
                "+++\ncreated = \"2026-10-02T10:00:00Z\"\n{extra}id = \"{id}\"\nkind = \"{kind}\"\n\
                 machine = \"laptop\"\nmodified = \"2026-10-02T10:00:00Z\"\nproject = \"{name}\"\n\
                 title = \"{title}\"\n+++\n\n{title}\n"
            ),
        );
    }
}

fn now() -> jiff::Timestamp {
    "2026-10-03T00:00:00Z".parse().unwrap()
}

fn json(reply: Reply) -> Value {
    match reply {
        Reply::Json(doc) => doc,
        other => panic!("wanted a document, got {other:?}"),
    }
}

#[test]
fn the_pending_listing_holds_only_a_persons_unanswered_questions() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    store.project(BETA, "beta");
    store.item(
        ALPHA,
        "01K2000000000000000000PEND",
        "alpha",
        "question",
        "Ship it today?",
        "options = [\"yes\", \"no\"]\n",
    );
    store.item(
        ALPHA,
        "01K2000000000000000000QRCH",
        "alpha",
        "question",
        "May I widen the files line?",
        "audience = \"orchestrator\"\n",
    );
    store.item(
        BETA,
        "01K2000000000000000000ASKD",
        "beta",
        "question",
        "Which colour?",
        "",
    );
    store.item(
        BETA,
        "01K2000000000000000000ANSW",
        "beta",
        "answer",
        "Blue",
        "answers = \"01K2000000000000000000ASKD\"\n",
    );

    let argv = [
        "questions",
        "--pending",
        "--all-projects",
        "--for",
        "human",
        "--json",
    ];
    let doc = json(read(&store, &argv, now()));

    let questions = doc["questions"].as_array().unwrap();
    let ids: Vec<&str> = questions
        .iter()
        .map(|q| q["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["01K2000000000000000000PEND"]);
    assert_eq!(questions[0]["options"], json!(["yes", "no"]));
    assert_eq!(questions[0]["project"], "alpha");
    assert_eq!(questions[0]["body"], "Ship it today?");
    assert_eq!(questions[0]["answered"], false);
}

#[test]
fn a_replaced_or_archived_item_drops_out_as_it_does_from_mem() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    store.item(
        ALPHA,
        "01K2000000000000000000QSTN",
        "alpha",
        "question",
        "Which colour?",
        "",
    );
    let answers = "answers = \"01K2000000000000000000QSTN\"\n";
    store.item(
        ALPHA,
        "01K2000000000000000000ANS1",
        "alpha",
        "answer",
        "Red",
        answers,
    );
    let replaced = format!("{answers}supersedes = \"01K2000000000000000000ANS1\"\n");
    store.item(
        ALPHA,
        "01K2000000000000000000ANS2",
        "alpha",
        "answer",
        "Blue",
        &replaced,
    );
    store.item(
        ALPHA,
        "01K2000000000000000000RAA1",
        "alpha",
        "ruling",
        "Kept",
        "",
    );
    store.item(
        ALPHA,
        "01K2000000000000000000RAA2",
        "alpha",
        "ruling",
        "Shelved",
        "archived = true\n",
    );

    let doc = json(read(
        &store,
        &["questions", "--project=alpha", "--json"],
        now(),
    ));
    assert_eq!(doc["questions"][0]["answer"], "Blue");
    assert_eq!(
        doc["questions"][0]["answer_id"],
        "01K2000000000000000000ANS2"
    );

    let argv = [
        "log",
        "--kind=ruling",
        "--limit",
        "5",
        "--project=alpha",
        "--json",
    ];
    let doc = json(read(&store, &argv, now()));
    let titles: Vec<&str> = doc["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Kept"]);
}

/// A store whose heads are each page's first 12 bytes, as a store that
/// reads a page's head alone may hand back.
struct Heads(Store);

impl Files for Heads {
    fn read(&self, path: &str) -> Option<String> {
        self.0.read(path)
    }
    fn list(&self, prefix: &str) -> Vec<(String, String)> {
        self.0.list(prefix)
    }
    fn projects(&self) -> Vec<String> {
        self.0.projects()
    }
    fn heads(&self, prefix: &str) -> Vec<(String, String, usize)> {
        self.0
            .list(prefix)
            .into_iter()
            .map(|(path, body)| {
                let head: String = body.chars().take(12).collect();
                (path, head, body.len())
            })
            .collect()
    }
}

#[test]
fn a_page_listing_from_heads_names_each_page_as_its_whole_text_does() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    let pages = [
        ("short", "# Short\n\nbody\n"),
        (
            "long",
            "# A title far longer than any head the store hands back\n",
        ),
        ("blank", "\n\n\n\n\n\n\n\n\n\n\n\n\n\n# Below the head\n"),
    ];
    for (slug, text) in pages {
        store
            .0
            .insert(format!("projects/{ALPHA}/wiki/{slug}.md"), text.to_string());
    }
    let argv = ["wiki", "--project=alpha", "--json"];
    let whole = json(read(&store, &argv, now()));
    let from_heads = json(read(&Heads(store), &argv, now()));
    assert_eq!(from_heads, whole);
    assert_eq!(whole["pages"][0]["title"], "Below the head");
}

#[test]
fn a_question_another_kind_supersedes_is_not_pending() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    store.item(
        ALPHA,
        "01K2000000000000000000QOLD",
        "alpha",
        "question",
        "Asked twice?",
        "",
    );
    store.item(
        ALPHA,
        "01K2000000000000000000FACT",
        "alpha",
        "fact",
        "Settled",
        "supersedes = \"01K2000000000000000000QOLD\"\n",
    );
    let argv = ["questions", "--pending", "--project=alpha", "--json"];
    let doc = json(read(&store, &argv, now()));
    assert_eq!(doc["questions"], json!([]), "{doc}");
}

/// As mem lists it: a checks-next line that is not ticked is no milestone
/// until its stored plan holds 5 behaviours.
#[test]
fn the_projects_listing_leaves_out_a_checks_next_that_is_not_full() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    store.0.insert(
        format!("projects/{ALPHA}/roadmap.md"),
        "# roadmap: r\n\n- [x] a\n- [x] b\n- [ ] checks-next holds Checks\n".to_string(),
    );
    let plan = |store: &mut Store, behaviours: usize| {
        let body: String = (1..=behaviours)
            .map(|n| format!("### {n}. 2026-12-14: a plan named values\n\ntext\n\n"))
            .collect();
        store.0.insert(
            format!("projects/{ALPHA}/plans/checks-next.md"),
            format!("# plan: checks-next\n\n{body}"),
        );
    };
    let listed =
        |store: &Store| json(read(store, &["projects", "--json"], now()))["projects"][0].clone();

    let p = listed(&store);
    assert_eq!(
        (&p["milestones_done"], &p["milestones_total"]),
        (&json!(2), &json!(2)),
        "{p}"
    );

    plan(&mut store, 1);
    let p = listed(&store);
    assert_eq!(
        (&p["milestones_done"], &p["milestones_total"]),
        (&json!(2), &json!(2)),
        "{p}"
    );
    assert_eq!(p["milestone"], Value::Null, "{p}");

    plan(&mut store, 5);
    let p = listed(&store);
    assert_eq!(
        (&p["milestones_done"], &p["milestones_total"]),
        (&json!(2), &json!(3)),
        "{p}"
    );
    assert_eq!(p["milestone"], "checks-next", "{p}");
}

/// As mem lists it: a full checks-next is the milestone even with other open
/// lines before it; a short one is left out.
#[test]
fn the_projects_listing_runs_a_full_checks_next_before_other_open_lines() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    store.0.insert(
        format!("projects/{ALPHA}/roadmap.md"),
        "# roadmap: r\n\n- [x] a done\n- [ ] k2 Next\n- [ ] checks-next holds Checks\n".to_string(),
    );
    let plan = |store: &mut Store, behaviours: usize| {
        let body: String = (1..=behaviours)
            .map(|n| format!("### {n}. 2026-12-14: a plan named values\n\ntext\n\n"))
            .collect();
        store.0.insert(
            format!("projects/{ALPHA}/plans/checks-next.md"),
            format!("# plan: checks-next\n\n{body}"),
        );
    };
    let listed =
        |store: &Store| json(read(store, &["projects", "--json"], now()))["projects"][0].clone();

    plan(&mut store, 5);
    let p = listed(&store);
    assert_eq!(p["milestone"], "checks-next", "{p}");
    assert_eq!(
        (&p["milestones_done"], &p["milestones_total"]),
        (&json!(1), &json!(3)),
        "{p}"
    );

    plan(&mut store, 1);
    let p = listed(&store);
    assert_eq!(p["milestone"], "k2", "{p}");
    assert_eq!(p["milestones_total"], 2, "{p}");

    // As mem lists it: a runner on another open line keeps it the
    // milestone, and one on a ticked line leaves checks-next first.
    plan(&mut store, 5);
    let runner = |store: &mut Store, milestone: &str| {
        store.0.insert(
            format!("projects/{ALPHA}/project.toml"),
            format!(
                "id = \"{ALPHA}\"\nname = \"alpha\"\ncreated = \"2026-10-01T09:00:00Z\"\n\
runner = \"mini alpha-{milestone}\"\nrunner_milestone = \"{milestone}\"\n"
            ),
        );
    };
    runner(&mut store, "k2");
    assert_eq!(listed(&store)["milestone"], "k2");
    runner(&mut store, "a");
    assert_eq!(listed(&store)["milestone"], "checks-next");
}

/// As mem lists them: a parallel project's runners, by milestone, each from a
/// file of its own; a project that is not parallel lists none.
#[test]
fn the_projects_listing_names_each_milestones_runner() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    let runner = |machine: &str, id: &str| {
        format!("machine = \"{machine}\"\nid = \"{id}\"\nsince = \"2026-10-02T10:00:00Z\"\n")
    };
    for (name, body) in [
        ("m1-auth.toml", runner("nuc", "alpha-m1-auth")),
        ("m1.toml", runner("mini", "alpha-m1")),
        (
            "m4-cloud.toml",
            runner("cloud", "session_2")
                + "first = \"2026-10-02T09:00:00Z\"\nearlier = [\"session_1\"]\naccount = \"main\"\n",
        ),
        ("m1.md", "# plan: m1\n\n- [ ] t1 Sign in\n".to_string()),
        ("m2.toml", "machine = \"mini\"\n".to_string()),
        ("M3.toml", runner("mini", "alpha-m3")),
    ] {
        store
            .0
            .insert(format!("projects/{ALPHA}/runs/{name}"), body);
    }
    let listed =
        |store: &Store| json(read(store, &["projects", "--json"], now()))["projects"][0].clone();
    let p = listed(&store);
    assert_eq!(p["parallel"], false, "{p}");
    assert_eq!(p["wide"], false, "{p}");
    assert_eq!(p["runners"], json!([]), "{p}");

    let record = format!("projects/{ALPHA}/project.toml");
    let on = store.0[&record].clone()
        + "runner = \"cloud session_4\"\nrunner_earlier = \"session_2 session_3\"\nparallel = \"on\"\nwide = \"on\"\n";
    store.0.insert(record, on);
    let p = listed(&store);
    assert_eq!(p["parallel"], true, "{p}");
    assert_eq!(p["wide"], true, "{p}");
    assert_eq!(
        p["runner"]["earlier"],
        json!(["session_2", "session_3"]),
        "{p}"
    );
    let runners = p["runners"].as_array().unwrap();
    let named: Vec<String> = runners
        .iter()
        .map(|r| format!("{} {} {}", r["milestone"], r["machine"], r["id"]))
        .collect();
    assert_eq!(
        named,
        [
            r#""m1" "mini" "alpha-m1""#,
            r#""m1-auth" "nuc" "alpha-m1-auth""#,
            r#""m4-cloud" "cloud" "session_2""#
        ]
    );

    // A cloud run's first start, the threads before it and its account; a
    // record from before mem kept them has none.
    let cloud = &runners[2];
    assert_eq!(cloud["first"], "2026-10-02T09:00:00Z", "{p}");
    assert_eq!(cloud["earlier"], json!(["session_1"]), "{p}");
    assert_eq!(cloud["account"], "main", "{p}");
    for key in ["first", "account"] {
        assert_eq!(runners[0].get(key), Some(&Value::Null), "{key}: {p}");
    }
    assert_eq!(runners[0]["earlier"], json!([]), "{p}");

    // What each run shows: its ticks, its own last handoff, its landing.
    let m1 = &runners[0];
    assert_eq!(
        (&m1["plan_ticked"], &m1["plan_total"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(m1["handoff"], Value::Null, "{p}");
    for (id, extra, title) in [
        (
            "01K0000000000000000000HND1",
            "milestone = \"m1\"\n",
            "parked: on #Q1",
        ),
        ("01K0000000000000000000HND2", "", "nobody's"),
    ] {
        store.item(ALPHA, id, "alpha", "handoff", title, extra);
    }
    store.0.insert(
        format!("projects/{ALPHA}/roadmap.md"),
        "# roadmap: alpha\n\n- [x] m1-auth In\n- [ ] m1 On\n".to_string(),
    );
    let runners = listed(&store)["runners"].clone();
    assert_eq!(runners[0]["handoff"], "parked: on #Q1", "{runners}");
    assert_eq!(
        runners[0]["handoff_at"], "2026-10-02T10:00:00Z",
        "{runners}"
    );
    assert_eq!(runners[0]["landed"], false, "{runners}");
    assert_eq!(runners[1]["landed"], true, "{runners}");
    assert_eq!(runners[1]["handoff"], Value::Null, "{runners}");
}

/// As mem lists it: when a cloud machine last made an item in the project,
/// by its `created`, which a device's later write leaves as it was.
#[test]
fn the_projects_listing_says_when_a_cloud_machine_last_wrote() {
    let mut store = Store::default();
    store.project(ALPHA, "alpha");
    let put = |store: &mut Store, id: &str, machine: &str, created: &str| {
        store.0.insert(
            format!("projects/{ALPHA}/items/{id}.md"),
            format!(
                "+++\ncreated = \"{created}\"\nid = \"{id}\"\nkind = \"log\"\n\
                 machine = \"{machine}\"\nmodified = \"{created}\"\nproject = \"alpha\"\n\
                 title = \"w\"\n+++\n\nw\n"
            ),
        );
    };
    let listed = |store: &Store| {
        json(read(store, &["projects", "--json"], now()))["projects"][0]["cloud_write_at"].clone()
    };
    put(
        &mut store,
        "01K0000000000000000000DEV1",
        "nuc",
        "2026-10-02T09:00:00Z",
    );
    assert_eq!(listed(&store), Value::Null);
    put(
        &mut store,
        "01K0000000000000000000CXD1",
        "cloud-vm1",
        "2026-10-02T10:00:00.250Z",
    );
    put(
        &mut store,
        "01K0000000000000000000DEV2",
        "nuc",
        "2026-10-02T11:00:00Z",
    );
    assert_eq!(listed(&store), json!("2026-10-02T10:00:00Z"));
}
