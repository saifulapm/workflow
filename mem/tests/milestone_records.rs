//! A parallel project runs several milestones at once, each in a session of
//! its own: every milestone has its own checklist, handoff and runner, and a
//! project that is not parallel keeps its one of each.

mod common;

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Barrier;

use common::{World, code, mem, mem_env, run_git, stderr, stdout};
use serde_json::{Value, json};

const CHECKLIST_A: &str = "# plan: m1-auth\n\n- [ ] t1 Sign in\n- [ ] t2 Sign out\n";
const CHECKLIST_B: &str = "# plan: m2-billing\n\n- [ ] t1 Charge the card\n";

/// `mem <args>` as a session of `milestone`.
fn as_run(w: &World, cwd: &Path, milestone: &str, args: &[&str]) -> Output {
    mem_env(w, cwd, args, &[("MEM_MILESTONE", milestone)])
}

/// What a run printed, once it is known to have succeeded.
#[track_caller]
fn ok(out: &Output) -> String {
    assert_eq!(code(out), 0, "{}", stderr(out));
    stdout(out)
}

fn file(w: &World, name: &str, text: &str) -> String {
    let path = w.dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_string()
}

/// The checkout of a registered project `shop`, not parallel.
fn shop(w: &World) -> PathBuf {
    let repo = w.repo("shop", None);
    ok(&mem(w, &repo, &["log", "started"]));
    repo
}

fn parallel_shop(w: &World) -> PathBuf {
    let repo = shop(w);
    ok(&mem(w, &repo, &["project", "set", "parallel", "on"]));
    repo
}

fn set_checklist(w: &World, repo: &Path, milestone: &str, text: &str) {
    let path = file(w, "checklist.md", text);
    ok(&as_run(w, repo, milestone, &["plan", "--set-file", &path]));
}

fn set_runner(w: &World, repo: &Path, machine: &str, id: &str, milestone: &str) {
    ok(&mem(
        w,
        repo,
        &[
            "project",
            "set",
            "runner",
            machine,
            id,
            "--milestone",
            milestone,
        ],
    ));
}

fn row(w: &World, repo: &Path) -> Value {
    let text = ok(&mem(w, repo, &["projects", "--json"]));
    let doc: Value = serde_json::from_str(&text).unwrap();
    doc["projects"][0].clone()
}

/// Each runner as "<milestone> <machine> <id>", once it is known to carry a
/// start time.
fn runners(row: &Value) -> Vec<String> {
    row["runners"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            assert!(r["since"].as_str().unwrap().ends_with('Z'), "{r}");
            let word = |key: &str| r[key].as_str().unwrap().to_string();
            format!("{} {} {}", word("milestone"), word("machine"), word("id"))
        })
        .collect()
}

#[test]
fn parallel_is_on_or_unset() {
    let w = World::new("milestone-key");
    let repo = shop(&w);
    assert_eq!(row(&w, &repo)["parallel"], json!(false));
    assert_eq!(row(&w, &repo)["runners"], json!([]));

    let out = mem(&w, &repo, &["project", "set", "parallel", "yes"]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert_eq!(row(&w, &repo)["parallel"], json!(false));

    ok(&mem(&w, &repo, &["project", "set", "parallel", "on"]));
    assert_eq!(row(&w, &repo)["parallel"], json!(true));
    ok(&mem(&w, &repo, &["project", "unset", "parallel"]));
    assert_eq!(row(&w, &repo)["parallel"], json!(false));
}

#[test]
fn wide_stays_on_until_it_is_unset() {
    let w = World::new("milestone-wide");
    let repo = shop(&w);
    assert_eq!(row(&w, &repo)["wide"], json!(false));

    let out = mem(&w, &repo, &["project", "set", "wide", "yes"]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert_eq!(row(&w, &repo)["wide"], json!(false));

    ok(&mem(&w, &repo, &["project", "set", "wide", "on"]));
    assert_eq!(row(&w, &repo)["wide"], json!(true));
    ok(&mem(&w, &repo, &["project", "unset", "wide"]));
    assert_eq!(row(&w, &repo)["wide"], json!(false));
}

#[test]
fn a_tick_lands_in_its_own_milestones_checklist() {
    let w = World::new("milestone-plan");
    let repo = parallel_shop(&w);
    let shared = file(&w, "plan.md", "# plan: shared\n\n- [ ] t1 Neither's\n");
    ok(&mem(&w, &repo, &["plan", "--set-file", &shared]));
    set_checklist(&w, &repo, "m1-auth", CHECKLIST_A);
    set_checklist(&w, &repo, "m2-billing", CHECKLIST_B);

    ok(&as_run(&w, &repo, "m1-auth", &["plan", "--tick", "t1"]));
    assert_eq!(
        ok(&as_run(&w, &repo, "m1-auth", &["plan"])),
        CHECKLIST_A.replace("[ ] t1", "[x] t1")
    );
    assert_eq!(ok(&as_run(&w, &repo, "m2-billing", &["plan"])), CHECKLIST_B);
    // A session of no milestone keeps the project's own checklist.
    assert_eq!(
        ok(&mem(&w, &repo, &["plan"])),
        "# plan: shared\n\n- [ ] t1 Neither's\n"
    );

    let out = as_run(&w, &repo, "m1-auth", &["plan", "--tick", "t9"]);
    assert_eq!(code(&out), 1);
    assert!(
        stderr(&out).contains("no task 't9' in the plan"),
        "{}",
        stderr(&out)
    );

    ok(&as_run(&w, &repo, "m1-auth", &["plan", "--clear"]));
    let out = as_run(&w, &repo, "m1-auth", &["plan"]);
    assert_eq!(code(&out), 1, "{}", stdout(&out));
    assert!(stderr(&out).contains("m1-auth"), "{}", stderr(&out));
    assert_eq!(ok(&as_run(&w, &repo, "m2-billing", &["plan"])), CHECKLIST_B);
}

#[test]
fn a_handoff_is_read_back_by_its_own_milestone() {
    let w = World::new("milestone-handoff");
    let repo = parallel_shop(&w);
    let set = |milestone: &str, text: &str| {
        ok(&as_run(&w, &repo, milestone, &["handoff", "--set", text]));
    };
    set("m2-billing", "billing: webhook next");
    set("m1-auth", "parked: waiting on an answer");
    let billing = || ok(&as_run(&w, &repo, "m2-billing", &["handoff"]));
    assert_eq!(billing().trim(), "billing: webhook next");

    for n in 0..60 {
        set("m1-auth", &format!("auth step {n}"));
    }
    assert_eq!(billing().trim(), "billing: webhook next");

    // Outside every checkout, the variable and --project are enough.
    let away = w.plain_dir("away");
    let read = |milestone: &str| {
        as_run(
            &w,
            &away,
            milestone,
            &["--project", "shop", "handoff", "--json"],
        )
    };
    let v: Value = serde_json::from_str(&ok(&read("m2-billing"))).unwrap();
    assert_eq!(v["body"].as_str().unwrap().trim(), "billing: webhook next");

    let out = read("m3-search");
    assert_eq!(code(&out), 1, "{}", stdout(&out));
    assert!(stderr(&out).contains("m3-search"), "{}", stderr(&out));

    // With no milestone, the newest of all.
    ok(&mem(&w, &repo, &["handoff", "--set", "nobody's: done"]));
    assert_eq!(ok(&mem(&w, &repo, &["handoff"])).trim(), "nobody's: done");
}

#[test]
fn each_milestone_has_a_runner_of_its_own() {
    let w = World::new("milestone-runners");
    let repo = parallel_shop(&w);
    set_runner(&w, &repo, "nuc", "shop-m2", "m2-billing");
    set_runner(&w, &repo, "mini", "shop-m1", "m1-auth");
    let r = row(&w, &repo);
    assert_eq!(
        runners(&r),
        ["m1-auth mini shop-m1", "m2-billing nuc shop-m2"]
    );
    assert_eq!(r["runner"], Value::Null, "{r}");

    for bad in [
        &["project", "set", "runner", "mini", "x"][..],
        &[
            "project",
            "set",
            "runner",
            "mini",
            "x",
            "--milestone",
            "../up",
        ],
    ] {
        let out = mem(&w, &repo, bad);
        assert_eq!(code(&out), 2, "{bad:?}: {}", stdout(&out));
    }

    ok(&mem(
        &w,
        &repo,
        &["project", "unset", "runner", "--milestone", "m1-auth"],
    ));
    assert_eq!(runners(&row(&w, &repo)), ["m2-billing nuc shop-m2"]);

    set_runner(&w, &repo, "mini", "shop-m1", "m1-auth");
    ok(&mem(&w, &repo, &["project", "unset", "runner"]));
    assert_eq!(row(&w, &repo)["runners"], json!([]));
}

/// What the hub shows of each run and rings by: the hosted pages read the
/// list alone, and cannot ask for one milestone's checklist or handoff.
#[test]
fn a_runner_carries_its_milestones_ticks_handoff_and_landing() {
    let w = World::new("milestone-runner-row");
    let repo = parallel_shop(&w);
    let roadmap = file(
        &w,
        "roadmap.md",
        "# roadmap: shop\n\n- [ ] m1-auth Sign in\n- [ ] m2-billing Pay\n",
    );
    ok(&mem(&w, &repo, &["roadmap", "--set-file", &roadmap]));
    set_checklist(&w, &repo, "m1-auth", CHECKLIST_A);
    ok(&as_run(&w, &repo, "m1-auth", &["plan", "--tick", "t1"]));
    set_runner(&w, &repo, "mini", "shop-m1", "m1-auth");
    set_runner(&w, &repo, "nuc", "shop-m2", "m2-billing");
    let say = |milestone: &str, text: &str| {
        ok(&as_run(&w, &repo, milestone, &["handoff", "--set", text]));
    };
    say("m1-auth", "\nparked: waiting on #Q1\n\nThe rest.");
    // The project's newest handoff is nobody else's.
    ok(&mem(&w, &repo, &["handoff", "--set", "nobody's: done"]));

    let r = row(&w, &repo)["runners"].clone();
    let (auth, billing) = (&r[0], &r[1]);
    assert_eq!(auth["plan_ticked"], json!(1), "{r}");
    assert_eq!(auth["plan_total"], json!(2), "{r}");
    assert_eq!(auth["handoff"], json!("parked: waiting on #Q1"), "{r}");
    assert!(auth["handoff_at"].as_str().unwrap().ends_with('Z'), "{r}");
    assert_eq!(auth["landed"], json!(false), "{r}");
    assert_eq!(billing["plan_total"], json!(0), "{r}");
    assert_eq!(billing["handoff"], Value::Null, "{r}");
    assert_eq!(billing["handoff_at"], Value::Null, "{r}");

    ok(&mem(&w, &repo, &["roadmap", "--tick", "m1-auth"]));
    let r = row(&w, &repo)["runners"].clone();
    assert_eq!(r[0]["landed"], json!(true), "{r}");
    assert_eq!(r[1]["landed"], json!(false), "{r}");
}

/// A thread woken after its park reads its questions from the run's first
/// start, and one whose run another thread took up finds itself among the
/// earlier ones; the hub types an answer in with the run's own account.
#[test]
fn a_milestones_cloud_runner_keeps_its_first_start_its_earlier_threads_and_its_account() {
    let w = World::new("milestone-cloud-runner");
    let repo = parallel_shop(&w);
    let record = |session: &str, milestone: &str, account: &str| {
        let args = [
            "project",
            "set",
            "runner",
            "cloud",
            session,
            "--milestone",
            milestone,
        ];
        ok(&mem(
            &w,
            &repo,
            &[&args[..], &["--account", account]].concat(),
        ));
    };
    let auth = || row(&w, &repo)["runners"][0].clone();
    record("session_1", "m1-auth", "main");
    let first = auth()["first"].clone();
    assert_eq!(first, auth()["since"]);
    assert_eq!(auth()["earlier"], json!([]));
    assert_eq!(auth()["account"], json!("main"));

    // The same thread woken: a new start of the same run.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    record("session_1", "m1-auth", "main");
    assert_eq!(auth()["first"], first);
    assert_ne!(auth()["since"], first);
    assert_eq!(auth()["earlier"], json!([]));

    // Another milestone's thread changes nothing here.
    record("session_9", "m2-billing", "main");
    assert_eq!(auth()["earlier"], json!([]));

    record("session_2", "m1-auth", "work");
    assert_eq!(auth()["first"], auth()["since"]);
    record("session_3", "m1-auth", "work");
    assert_eq!(auth()["earlier"], json!(["session_1", "session_2"]));
    assert_eq!(auth()["account"], json!("work"));

    // A device that takes the milestone over starts a run of its own.
    set_runner(&w, &repo, "nuc", "shop-m1", "m1-auth");
    assert_eq!(auth()["earlier"], json!([]));
    assert_eq!(auth()["account"], Value::Null);
}

#[test]
fn runners_set_at_the_same_moment_are_all_recorded() {
    let w = World::new("milestone-race");
    let repo = parallel_shop(&w);
    let milestones: Vec<String> = (1..=8).map(|n| format!("m{n}")).collect();
    let together = Barrier::new(milestones.len());
    std::thread::scope(|s| {
        for milestone in &milestones {
            let (w, repo, together) = (&w, &repo, &together);
            s.spawn(move || {
                together.wait();
                set_runner(w, repo, "mini", &format!("shop-{milestone}"), milestone);
            });
        }
    });
    let wanted: Vec<String> = milestones
        .iter()
        .map(|m| format!("{m} mini shop-{m}"))
        .collect();
    assert_eq!(runners(&row(&w, &repo)), wanted);
}

#[test]
fn the_cloud_branch_names_the_milestone_and_the_variable_wins() {
    let w = World::new("milestone-branch");
    let repo = parallel_shop(&w);
    set_checklist(&w, &repo, "m1-auth", CHECKLIST_A);
    set_checklist(&w, &repo, "m2-billing", CHECKLIST_B);

    run_git(&repo, &["checkout", "-q", "-b", "cloud/shop-m1-auth"]);
    assert_eq!(ok(&mem(&w, &repo, &["plan"])), CHECKLIST_A);
    assert_eq!(ok(&as_run(&w, &repo, " ", &["plan"])), CHECKLIST_A);
    assert_eq!(
        ok(&as_run(&w, &repo, " m2-billing ", &["plan"])),
        CHECKLIST_B
    );

    // A branch of `shop-eu` is no milestone `eu-m1-auth` of shop, when both
    // projects are in one repository.
    let remote = "git@github.com:me/shops.git";
    ok(&mem(&w, &repo, &["project", "set", "remote", remote]));
    w.project("01K2EUAAAAAAAAAAAAAAAAAAAA", "shop-eu");
    let eu = ["--project", "shop-eu", "project", "set", "remote", remote];
    ok(&mem(&w, &repo, &eu));
    set_checklist(&w, &repo, "eu-m1-auth", CHECKLIST_A);
    run_git(&repo, &["checkout", "-q", "-b", "cloud/shop-eu-m1-auth"]);
    let out = mem(&w, &repo, &["--project", "shop", "plan"]);
    assert_eq!(code(&out), 1, "{}", stdout(&out));
}

#[test]
fn a_project_that_is_not_parallel_reads_neither_the_variable_nor_the_branch() {
    let w = World::new("milestone-off");
    let repo = shop(&w);
    let path = file(&w, "plan.md", CHECKLIST_A);
    ok(&mem(&w, &repo, &["plan", "--set-file", &path]));
    ok(&mem(&w, &repo, &["handoff", "--set", "auth: t2 next"]));
    let reads: [&[&str]; 5] = [
        &["plan"],
        &["handoff"],
        &["context"],
        &["context", "--full"],
        &["context", "--brief"],
    ];
    let all = |milestone: Option<&str>| -> Vec<(i32, String, String)> {
        let env: Vec<(&str, &str)> = milestone
            .map(|m| ("MEM_MILESTONE", m))
            .into_iter()
            .collect();
        reads
            .iter()
            .map(|args| mem_env(&w, &repo, args, &env))
            .map(|out| (code(&out), stdout(&out), stderr(&out)))
            .collect()
    };
    let before = all(None);
    assert_eq!(before[0].1, CHECKLIST_A);
    assert_eq!(before[1].1.trim(), "auth: t2 next");
    assert!(before[2].1.contains("tasks 0/2 merged"), "{}", before[2].1);

    assert_eq!(all(Some("m2-billing")), before);
    run_git(&repo, &["checkout", "-q", "-b", "cloud/shop-x"]);
    assert_eq!(all(None), before);
    assert_eq!(all(Some("m2-billing")), before);

    // A write lands in the project's one checklist too.
    ok(&as_run(&w, &repo, "m2-billing", &["plan", "--tick", "t1"]));
    assert_eq!(
        ok(&mem(&w, &repo, &["plan"])),
        CHECKLIST_A.replace("[ ] t1", "[x] t1")
    );
}

#[test]
fn doctor_knows_a_milestones_files_from_a_stray() {
    let w = World::new("milestone-doctor");
    let repo = parallel_shop(&w);
    set_checklist(&w, &repo, "m1-auth", CHECKLIST_A);
    set_runner(&w, &repo, "mini", "shop-m1", "m1-auth");
    let id = row(&w, &repo)["id"].as_str().unwrap().to_string();
    let runs = w.store().project_dir(&id).join("runs");
    let mut names: Vec<String> = std::fs::read_dir(&runs)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["m1-auth.md", "m1-auth.toml"]);
    assert_eq!(w.store().stray_paths(), Vec::<PathBuf>::new());
    let doctor = stdout(&mem(&w, &repo, &["doctor"]));
    assert!(!doctor.contains("m1-auth"), "{doctor}");

    let loser = runs.join("m1-auth.toml.conflict-01abc");
    std::fs::write(&loser, "").unwrap();
    assert_eq!(w.store().stray_paths(), [loser]);
    let doctor = stdout(&mem(&w, &repo, &["doctor"]));
    assert!(doctor.contains("m1-auth.toml.conflict-01abc"), "{doctor}");
}

/// A machine named `name` that shares the project `shop`.
fn sharing(name: &str) -> World {
    let w = World::new(&format!("milestone-{name}"));
    let named = w.dirs().qshell_machine();
    std::fs::create_dir_all(named.parent().unwrap()).unwrap();
    std::fs::write(named, format!("{name}\n")).unwrap();
    w.project("01K0SHARE0000000000000000P", "shop");
    let share = ["--project", "shop", "project", "set", "share"];
    ok(&mem(&w, w.dir.path(), &share));
    w
}

#[test]
fn the_outbox_file_carries_a_milestones_files_to_another_machine() {
    let cloud = sharing("cloud-vm");
    let repo = cloud.repo("checkout", None);
    let shop = |args: &[&str]| {
        let mut all = vec!["--project", "shop"];
        all.extend_from_slice(args);
        ok(&as_run(&cloud, &repo, "m1-auth", &all))
    };
    shop(&["project", "set", "parallel", "on"]);
    let checklist = file(&cloud, "checklist.md", CHECKLIST_A);
    shop(&["plan", "--set-file", &checklist]);
    let runner = ["project", "set", "runner", "cloud", "session_1"];
    shop(&[&runner[..], &["--milestone", "m1-auth"]].concat());
    let no_wait = [("MEM_SYNC_WAIT_MS", "0")];
    ok(&mem_env(&cloud, &repo, &["share", "export"], &no_wait));

    let mini = sharing("mini");
    let here = mini.repo("checkout", None);
    let outbox = ".mem-outbox.json";
    std::fs::copy(repo.join(outbox), here.join(outbox)).unwrap();
    let out = mem(&mini, &here, &["--project", "shop", "log"]);
    assert_eq!(stderr(&out), "");
    let waiting = ok(&mem(&mini, &here, &["share", "pending"]));
    let body = |path: &str| {
        waiting
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|write| write["path"] == path)
            .unwrap_or_else(|| panic!("{path} is not in {waiting}"))["body"]
            .clone()
    };
    let runs = "projects/01K0SHARE0000000000000000P/runs";
    assert_eq!(body(&format!("{runs}/m1-auth.md")), CHECKLIST_A);
    let record = body(&format!("{runs}/m1-auth.toml"));
    assert!(record.as_str().unwrap().contains("session_1"), "{record}");
}

#[test]
fn context_shows_a_milestones_own_state_and_every_running_one() {
    let w = World::new("milestone-context");
    let repo = parallel_shop(&w);
    let roadmap = "# roadmap: shop\n\n- [ ] m1-auth Sign-in\n- [ ] m2-billing Billing\n";
    let path = file(&w, "roadmap.md", roadmap);
    ok(&mem(&w, &repo, &["roadmap", "--set-file", &path]));
    set_checklist(&w, &repo, "m1-auth", CHECKLIST_A);
    set_checklist(&w, &repo, "m2-billing", CHECKLIST_B);
    set_runner(&w, &repo, "mini", "shop-m1", "m1-auth");
    set_runner(&w, &repo, "nuc", "shop-m2", "m2-billing");
    let long = format!("billing: {}\nsecond line", "x".repeat(300));
    ok(&as_run(
        &w,
        &repo,
        "m2-billing",
        &["handoff", "--set", &long, "--title", "billing title"],
    ));
    ok(&as_run(
        &w,
        &repo,
        "m1-auth",
        &["handoff", "--set", "auth: t2 next"],
    ));

    for args in [&["context"][..], &["context", "--full"]] {
        for text in [
            ok(&mem(&w, &repo, args)),
            ok(&as_run(&w, &repo, "m2-billing", args)),
        ] {
            assert!(
                text.contains("\nrunning m1-auth on mini: auth: t2 next\n"),
                "{text}"
            );
            let billing = text
                .lines()
                .find(|l| l.starts_with("running m2-billing on nuc: billing: xxx"))
                .unwrap_or_else(|| panic!("{text}"));
            assert!(billing.len() <= mem::digest::SMALL_LINE, "{billing}");
            assert!(!text.contains("second line"), "{text}");
        }
    }

    let small = ok(&as_run(&w, &repo, "m2-billing", &["context"]));
    assert!(
        small.contains("roadmap: m2-billing (2 of 2) · tasks 0/1 merged\n"),
        "{small}"
    );
    assert!(small.contains("): billing title\n"), "{small}");
    let full = ok(&as_run(&w, &repo, "m2-billing", &["context", "--full"]));
    assert!(full.contains("plan: - [ ] t1 Charge the card\n"), "{full}");
    let brief = ok(&as_run(&w, &repo, "m2-billing", &["context", "--brief"]));
    assert_eq!(
        brief,
        "handoff: billing title\nnext: - [ ] t1 Charge the card\n"
    );
    let brief = ok(&as_run(&w, &repo, "m1-auth", &["context", "--brief"]));
    assert_eq!(brief, "handoff: auth: t2 next\nnext: - [ ] t1 Sign in\n");

    // A landed thread's record stays, and it runs no more.
    ok(&mem(&w, &repo, &["roadmap", "--tick", "m1-auth"]));
    let text = ok(&mem(&w, &repo, &["context"]));
    assert!(!text.contains("running m1-auth"), "{text}");
    assert!(text.contains("running m2-billing"), "{text}");
}
