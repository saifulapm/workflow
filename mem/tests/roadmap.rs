//! The roadmap and the stored milestone plans: a plan of plans beside the plan
//! of record.

mod common;

use std::io::Write;
use std::path::Path;

use common::{World, code, mem, stderr, stdout};

fn json(out: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).expect("json output")
}

/// A `--stdin` write needs a real pipe, and a refused one exits before it
/// reads, so a closed pipe here is the behaviour under test.
fn mem_stdin(w: &World, cwd: &Path, args: &[&str], input: &[u8]) -> std::process::Output {
    let dirs = w.dirs();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_mem"))
        .current_dir(cwd)
        .args(args)
        .env("XDG_DATA_HOME", &dirs.data)
        .env("XDG_CACHE_HOME", &dirs.cache)
        .env("XDG_STATE_HOME", &dirs.state)
        .env("XDG_CONFIG_HOME", &dirs.config)
        .env("MEM_SYNC_CMD", "true")
        .env_remove("MEM_PROJECT")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn mem");
    if let Err(e) = child.stdin.take().expect("stdin").write_all(input)
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        panic!("write stdin: {e}");
    }
    child.wait_with_output().expect("wait")
}

const ROADMAP: &str = "# roadmap: shop\n\n\
    - [ ] m1-auth Sign-in and sessions\n\
    \x20     Done: users sign in, sessions survive a restart\n\
    - [ ] m2-billing Billing  [after: m1-auth]\n\
    \x20     Done: an order is paid before it ships\n";

/// Writes a file under the world's own directory and hands back its path.
fn file(w: &World, name: &str, text: &str) -> String {
    let path = w.dir.join(name);
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_string()
}

#[test]
fn the_roadmap_sets_prints_clears_and_ticks() {
    let w = World::new("roadmap-singleton");
    let repo = w.repo("shop", None);
    assert_eq!(code(&mem(&w, &repo, &["roadmap"])), 1, "nothing yet");

    let path = file(&w, "roadmap.md", ROADMAP);
    let out = mem(&w, &repo, &["roadmap", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(stdout(&mem(&w, &repo, &["roadmap"])), ROADMAP);

    // A milestone ticks by its slug, and nothing else on the page moves.
    let out = mem(&w, &repo, &["roadmap", "--tick", "m1-auth", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let v = json(&out);
    assert_eq!(v["id"], serde_json::json!("m1-auth"));
    assert_eq!(v["ticked"], serde_json::json!(true));
    assert!(v["path"].as_str().unwrap().ends_with("/roadmap.md"), "{v}");

    let after = stdout(&mem(&w, &repo, &["roadmap"]));
    assert!(
        after.contains("- [x] m1-auth Sign-in and sessions"),
        "{after}"
    );
    assert!(
        after.contains("- [ ] m2-billing Billing  [after: m1-auth]"),
        "the rest is byte-preserved: {after}"
    );
    assert_eq!(after.lines().count(), ROADMAP.lines().count());

    // Ticking it again is a no-op that still succeeds, and an unknown
    // milestone is exit 1 with nothing written.
    let out = mem(&w, &repo, &["roadmap", "--tick", "m1-auth", "--json"]);
    assert_eq!(code(&out), 0);
    assert_eq!(json(&out)["ticked"], serde_json::json!(false));
    let out = mem(&w, &repo, &["roadmap", "--tick", "m9"]);
    assert_eq!(code(&out), 1);
    assert!(
        stderr(&out).contains("no milestone 'm9' in the roadmap"),
        "{}",
        stderr(&out)
    );
    assert_eq!(stdout(&mem(&w, &repo, &["roadmap"])), after);

    // The plan of record is a different file and is untouched by all of it.
    assert_eq!(code(&mem(&w, &repo, &["plan"])), 1);

    assert_eq!(code(&mem(&w, &repo, &["roadmap", "--clear"])), 0);
    let out = mem(&w, &repo, &["roadmap"]);
    assert_eq!(code(&out), 1);
    assert!(
        stderr(&out).contains("no roadmap recorded for this project"),
        "{}",
        stderr(&out)
    );
    // As with the plan of record, the empty message names the verb that
    // writes one rather than leaving the caller at a dead end.
    assert!(
        stderr(&out).contains("mem roadmap --stdin"),
        "{}",
        stderr(&out)
    );
    assert_eq!(code(&mem(&w, &repo, &["roadmap", "--tick", "m1-auth"])), 1);
    assert_eq!(
        code(&mem(
            &w,
            &repo,
            &["roadmap", "--set-file", "/nonexistent.md"]
        )),
        1
    );

    // And stdin puts one back.
    let out = mem_stdin(&w, &repo, &["roadmap", "--stdin"], ROADMAP.as_bytes());
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(stdout(&mem(&w, &repo, &["roadmap"])), ROADMAP);
}

#[test]
fn a_stored_plan_is_written_read_and_cleared_by_its_slug() {
    let w = World::new("roadmap-slot");
    let repo = w.repo("shop", None);
    assert_eq!(
        code(&mem(&w, &repo, &["plan", "m1-auth"])),
        1,
        "nothing yet"
    );

    let text = "# plan: m1-auth\n\n## Tasks\n\n- [ ] t1 Sign-in\n";
    let path = file(&w, "m1-auth.md", text);
    let out = mem(&w, &repo, &["plan", "m1-auth", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    let out = mem(&w, &repo, &["plan", "m1-auth"]);
    assert_eq!(code(&out), 0);
    assert_eq!(stdout(&out), text, "a stored plan prints verbatim");
    let v = json(&mem(&w, &repo, &["plan", "m1-auth", "--json"]));
    assert_eq!(v["slug"], serde_json::json!("m1-auth"));
    assert_eq!(v["text"], serde_json::json!(text));

    // The header is the slug's own: a plan filed under the wrong name is the
    // mistake that would send a run at the wrong milestone.
    let wrong = file(&w, "wrong.md", "# plan: m2-billing\n\n- [ ] t1 Bill\n");
    let out = mem(&w, &repo, &["plan", "m1-auth", "--set-file", &wrong]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert!(stderr(&out).contains("# plan: m1-auth"), "{}", stderr(&out));
    let headless = file(&w, "headless.md", "- [ ] t1 Sign-in\n");
    assert_eq!(
        code(&mem(
            &w,
            &repo,
            &["plan", "m1-auth", "--set-file", &headless]
        )),
        2
    );
    assert_eq!(
        stdout(&mem(&w, &repo, &["plan", "m1-auth"])),
        text,
        "a refused write leaves the stored plan alone"
    );

    // stdin writes the same way, and is held to the same header.
    let second = "# plan: m2-billing\n\n- [ ] t1 Charge the card\n";
    let out = mem_stdin(
        &w,
        &repo,
        &["plan", "m2-billing", "--stdin"],
        second.as_bytes(),
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(stdout(&mem(&w, &repo, &["plan", "m2-billing"])), second);
    let out = mem_stdin(
        &w,
        &repo,
        &["plan", "m2-billing", "--stdin"],
        b"no header\n",
    );
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert_eq!(stdout(&mem(&w, &repo, &["plan", "m2-billing"])), second);

    // A slug that is not a slug never reaches the filesystem.
    assert_eq!(code(&mem(&w, &repo, &["plan", "../escape"])), 2);
    assert_eq!(code(&mem(&w, &repo, &["plan", "Caps"])), 2);

    // Ticking belongs to the plan of record, not to a stored one.
    assert_ne!(
        code(&mem(&w, &repo, &["plan", "m1-auth", "--tick", "t1"])),
        0
    );

    assert_eq!(code(&mem(&w, &repo, &["plan", "m1-auth", "--clear"])), 0);
    assert_eq!(code(&mem(&w, &repo, &["plan", "m1-auth"])), 1);
    assert_eq!(
        code(&mem(&w, &repo, &["plan", "m2-billing"])),
        0,
        "clearing one leaves the others"
    );
}

#[test]
fn listing_the_stored_plans_names_slug_bytes_date_and_title() {
    let w = World::new("roadmap-list");
    let repo = w.repo("shop", None);
    assert_eq!(code(&mem(&w, &repo, &["plan", "--list"])), 1, "none yet");

    for slug in ["m1-auth", "m2-billing"] {
        let text = format!("# plan: {slug}\n\n- [ ] t1 Do it\n");
        let path = file(&w, &format!("{slug}.md"), &text);
        assert_eq!(
            code(&mem(&w, &repo, &["plan", slug, "--set-file", &path])),
            0
        );
    }

    let out = mem(&w, &repo, &["plan", "--list"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains("m1-auth"), "{text}");
    assert!(text.contains("plan: m1-auth"), "the title: {text}");
    assert!(text.contains("m2-billing"), "{text}");

    let v = json(&mem(&w, &repo, &["plan", "--list", "--json"]));
    let plans = v["plans"].as_array().unwrap();
    assert_eq!(plans.len(), 2);
    assert_eq!(plans[0]["slug"], serde_json::json!("m1-auth"));
    assert_eq!(plans[0]["title"], serde_json::json!("plan: m1-auth"));
    assert!(plans[0]["bytes"].as_u64().unwrap() > 0);
    assert_eq!(plans[0]["modified"].as_str().unwrap().len(), 10);
    assert!(plans[0]["path"].as_str().unwrap().ends_with("m1-auth.md"));
}

#[test]
fn context_names_the_roadmap_and_its_next_milestone() {
    let w = World::new("roadmap-context");
    let repo = w.repo("shop", None);
    let path = file(&w, "roadmap.md", ROADMAP);
    assert_eq!(code(&mem(&w, &repo, &["roadmap", "--set-file", &path])), 0);

    let out = mem(&w, &repo, &["context"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("roadmap: m1-auth (1 of 2)\n"), "{text}");
    assert!(
        !text.contains("nothing recorded"),
        "a roadmap is something recorded: {text}"
    );
    let text = stdout(&mem(&w, &repo, &["context", "--full"]));
    assert!(text.contains("roadmap: # roadmap: shop"), "{text}");
    assert!(
        text.contains("roadmap: - [ ] m1-auth Sign-in and sessions"),
        "{text}"
    );
    assert!(
        !text.contains("nothing recorded"),
        "a roadmap is something recorded: {text}"
    );

    // Ticking the first milestone moves the digest on to the second.
    assert_eq!(code(&mem(&w, &repo, &["roadmap", "--tick", "m1-auth"])), 0);
    let text = stdout(&mem(&w, &repo, &["context"]));
    assert!(text.contains("roadmap: m2-billing (2 of 2)\n"), "{text}");
    let text = stdout(&mem(&w, &repo, &["context", "--full"]));
    assert!(text.contains("roadmap: - [ ] m2-billing Billing"), "{text}");
}

#[test]
fn replacing_the_plan_of_record_keeps_the_ticks_a_run_has_made() {
    // The orchestrator answers a worker mid-run by editing the file the run
    // started from -- unticked -- and storing it over mem's copy, which by
    // then carries the merges the run has recorded. The ticks stay.
    let w = World::new("plan-keeps-ticks");
    let repo = w.repo("shop", None);
    let plan = "# plan: m18\n\n\
        - [ ] t1 The store\n\
        \x20     Files: src/store.rs\n\
        - [ ] t2 The reader\n\
        \x20     Files: src/read.rs\n\
        - [ ] t3 The writer [after: t2]\n\
        \x20     Files: src/write.rs\n";
    let out = mem_stdin(&w, &repo, &["plan", "--stdin"], plan.as_bytes());
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(code(&mem(&w, &repo, &["plan", "--tick", "t1"])), 0);
    assert_eq!(code(&mem(&w, &repo, &["plan", "--tick", "t2"])), 0);

    // The edit widens t3's Files; t1 and t2 come back unticked.
    let edited = plan.replace("Files: src/write.rs", "Files: src/write.rs src/read.rs");
    let out = mem_stdin(&w, &repo, &["plan", "--stdin"], edited.as_bytes());
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(
        stderr(&out).contains("kept the tick on t1, t2"),
        "the write says which boxes it kept: {}",
        stderr(&out)
    );
    let now = stdout(&mem(&w, &repo, &["plan"]));
    assert!(now.contains("- [x] t1 The store"), "{now}");
    assert!(now.contains("- [x] t2 The reader"), "{now}");
    assert!(now.contains("- [ ] t3 The writer [after: t2]"), "{now}");
    assert!(
        now.contains("Files: src/write.rs src/read.rs"),
        "the edit landed: {now}"
    );

    // A new plan under the same task ids is a new document: nothing carries.
    let next = "# plan: m19\n\n\
        - [ ] t1 The index\n\
        \x20     Files: src/index.rs\n\
        - [ ] t2 The search\n\
        \x20     Files: src/search.rs\n";
    let out = mem_stdin(&w, &repo, &["plan", "--stdin"], next.as_bytes());
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(!stderr(&out).contains("kept the tick"), "{}", stderr(&out));
    assert_eq!(stdout(&mem(&w, &repo, &["plan"])), next);
}

#[test]
fn a_roadmap_status_is_draft_or_approved() {
    let w = World::new("roadmap-status");
    let repo = w.repo("shop", None);
    let path = file(&w, "roadmap.md", ROADMAP);
    assert_eq!(code(&mem(&w, &repo, &["roadmap", "--set-file", &path])), 0);
    assert!(
        json(&mem(&w, &repo, &["roadmap", "--json"]))
            .get("status")
            .is_none()
    );

    for status in ["draft", "approved"] {
        let out = mem(&w, &repo, &["roadmap", "--status", status]);
        assert_eq!(code(&out), 0, "{status}: {}", stderr(&out));
        assert_eq!(
            stdout(&mem(&w, &repo, &["roadmap", "--status"])),
            format!("{status}\n")
        );
        assert_eq!(
            json(&mem(&w, &repo, &["roadmap", "--json"]))["status"],
            status
        );
    }
    assert_eq!(
        stdout(&mem(&w, &repo, &["roadmap"])),
        ROADMAP,
        "the text is untouched"
    );

    for status in ["running", "done", "maintenance", "parked"] {
        let out = mem(&w, &repo, &["roadmap", "--status", status]);
        assert_eq!(code(&out), 2, "{status}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("a roadmap status is one of draft, approved, not"),
            "{status}: {}",
            stderr(&out)
        );
    }
    assert_eq!(
        stdout(&mem(&w, &repo, &["roadmap", "--status"])),
        "approved\n"
    );
    let help = stdout(&mem(&w, &repo, &["roadmap", "--help"]));
    assert!(help.contains("draft or approved"), "{help}");
}

#[test]
fn an_html_page_is_not_a_stored_plan() {
    let w = World::new("roadmap-html-plan");
    let repo = w.repo("shop", None);

    // A plan is markdown for the agents that build it. A designed page, a
    // page of the html-plan kind and any other HTML are all refused.
    for page in [
        "<!doctype html>\n<html lang=\"en\">\n<title>Sign In</title>\n\
         <main data-plan=\"m1-auth\"><section data-claim=\"1\"><h2>The user can sign in.</h2></section></main>\n",
        "<!doctype html>\n<main><doc-plan><p>Sign in.</p></doc-plan></main>\n",
        "<!doctype html>\n<p>notes</p>\n",
    ] {
        let path = file(&w, "m1-auth.html", page);
        let out = mem(&w, &repo, &["plan", "m1-auth", "--set-file", &path]);
        assert_eq!(code(&out), 2, "{}", stdout(&out));
        assert!(
            stderr(&out).contains("first line must be `# plan: m1-auth`"),
            "{}",
            stderr(&out)
        );
        assert_eq!(
            code(&mem(&w, &repo, &["plan", "m1-auth"])),
            1,
            "a refused page is not stored"
        );
    }
}

#[test]
fn a_ui_plan_links_an_artifact_for_each_screen() {
    let w = World::new("roadmap-plan-screens");
    let repo = w.repo("shop", None);
    let screens = "Screens: Orders list (loaded, empty, row menu open), Order detail\n";
    let one = "Artifacts: [Orders list](https://claude.ai/artifact/AAA)\n";
    let two = "Artifacts: [Orders list](https://claude.ai/artifact/AAA), \
               [Order detail](https://claude.ai/artifact/BBB)\n";
    let plan =
        |artifacts: &str| format!("# plan: s2-orders\n\nGoal: list orders.\n{screens}{artifacts}");

    let path = file(&w, "s2-orders.md", &plan(one));
    let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert!(stderr(&out).contains("Screens:"), "{}", stderr(&out));
    assert!(stderr(&out).contains("Artifacts:"), "{}", stderr(&out));
    assert_eq!(code(&mem(&w, &repo, &["plan", "s2-orders"])), 1);

    let path = file(&w, "s2-orders.md", &plan(two));
    let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    let path = file(&w, "s2-orders.md", &plan(""));
    let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));

    // A link is paired with a screen by its text, so the board's link or a
    // second link for one screen never stands in for another screen's.
    let board = "Artifacts: [board](https://claude.ai/artifact/B0), \
                 [Orders list](https://claude.ai/artifact/AAA)\n";
    let path = file(&w, "s2-orders.md", &plan(board));
    let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert!(stderr(&out).contains("Order detail"), "{}", stderr(&out));

    let his = "Artifacts: [Orders list, Saiful's](https://claude.ai/artifact/S1), \
               [Orders list](https://claude.ai/artifact/AAA)\n";
    let path = file(&w, "s2-orders.md", &plan(his));
    let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));

    let all = "Artifacts: [Orders list, Saiful's](https://claude.ai/artifact/S1), \
               [Orders list](https://claude.ai/artifact/AAA), [board](https://claude.ai/artifact/B0), \
               [Order detail](https://claude.ai/artifact/BBB)\n";
    let path = file(&w, "s2-orders.md", &plan(all));
    let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    // A link with no address, or the shape's own placeholder, is no artifact.
    for blank in ["[Order detail]()", "[Order detail](<url>)"] {
        let line = format!("Artifacts: [Orders list](https://claude.ai/artifact/AAA), {blank}\n");
        let path = file(&w, "s2-orders.md", &plan(&line));
        let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
        assert_eq!(code(&out), 2, "{blank}: {}", stdout(&out));
    }

    // A project whose owner ruled that screens are judged running draws no
    // artifact; the plan says so and cites the ruling. A bare "none" does not.
    let waived = "Artifacts: none, judged against the design pages (#56B2F3H2)\n";
    let path = file(&w, "s2-orders.md", &plan(waived));
    let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    for bare in ["Artifacts: none\n", "Artifacts: none, judged running\n"] {
        let path = file(&w, "s2-orders.md", &plan(bare));
        let out = mem(&w, &repo, &["plan", "s2-orders", "--set-file", &path]);
        assert_eq!(code(&out), 2, "{bare}: {}", stdout(&out));
        assert!(stderr(&out).contains("none (#"), "{}", stderr(&out));
    }

    let quoted = "# plan: s3-quote\n\nShow: in a scratch repo with a plan that has a \
                  `Screens:` line, store it.\n";
    let path = file(&w, "s3-quote.md", quoted);
    let out = mem(&w, &repo, &["plan", "s3-quote", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
}

#[test]
fn a_plan_cost_or_saving_needs_a_measurement() {
    let w = World::new("roadmap-plan-cost");
    let repo = w.repo("shop", None);

    let unmeasured = "# plan: m22-cost\n\nGoal: cut the bill.\n\n## Decisions\n\
                      - Fix 6 saves $7-11 a month on Vectorize. (agent, research)\n";
    let path = file(&w, "m22-cost.md", unmeasured);
    let out = mem(&w, &repo, &["plan", "m22-cost", "--set-file", &path]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert!(stderr(&out).contains("line 6"), "{}", stderr(&out));
    assert!(stderr(&out).contains("measured:"), "{}", stderr(&out));
    assert_eq!(code(&mem(&w, &repo, &["plan", "m22-cost"])), 1);

    let measured = unmeasured.replace(
        "(agent, research)",
        "(agent, research) measured: Cloudflare's billing page, 2026-11-14",
    );
    let path = file(&w, "m22-cost.md", &measured);
    let out = mem(&w, &repo, &["plan", "m22-cost", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    let prices = "# plan: m23-prices\n\n\
        - [ ] a cart of $1,444.85 with $154.94 of savings shows You save −$154.94\n\
        - Cloudflare at most $10 a month in total. (saiful, #KE0QJ6JD)\n\
        - Read `awk '{print $1}'` and `$5 a month`\n\
        - A variant priced $28.00 shows its plan row.\n";
    let path = file(&w, "m23-prices.md", prices);
    let out = mem(&w, &repo, &["plan", "m23-prices", "--set-file", &path]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));

    let goal = "# plan: m24-photo\n\nGoal: search by photo for about $1 to $2 a month.\n";
    let path = file(&w, "m24-photo.md", goal);
    let out = mem(&w, &repo, &["plan", "m24-photo", "--set-file", &path]);
    assert_eq!(code(&out), 2, "{}", stdout(&out));
    assert!(stderr(&out).contains("line 3"), "{}", stderr(&out));

    // A saving with no period word, on either side of the figure, and the
    // same words split by a full stop, which is two statements.
    for (line, refused) in [
        ("- Fix 6 saves $7-11 on Vectorize.", true),
        ("- About $40 of it is saved by the cache.", true),
        ("- Fix 6 saves time. The plan costs $7.", false),
        ("- A shirt at $30; save it for later.", false),
    ] {
        let plan = format!("# plan: m25-save\n\n{line}\n");
        let path = file(&w, "m25-save.md", &plan);
        let out = mem(&w, &repo, &["plan", "m25-save", "--set-file", &path]);
        assert_eq!(
            code(&out),
            if refused { 2 } else { 0 },
            "{line}: {}",
            stderr(&out)
        );
    }
}
