//! `mem ask --attach`: files that travel with a question, checked before
//! anything is written.

mod common;

use std::net::TcpListener;
use std::path::Path;

use common::{World, code, mem, mem_env, stderr, stdout};

fn questions_count(w: &World, repo: &Path) -> usize {
    let out = mem(w, repo, &["questions", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    v["questions"].as_array().unwrap().len()
}

#[test]
fn two_files_ride_with_the_question_and_show_lists_them() {
    let w = World::new("af-two");
    let repo = w.repo("thing", None);
    let files = w.plain_dir("files");
    std::fs::write(files.join("a.mp3"), b"12345").unwrap();
    std::fs::write(files.join("কথা one.txt"), b"abc").unwrap();
    let a = files.join("a.mp3");
    let b = files.join("কথা one.txt");

    let out = mem(
        &w,
        &repo,
        &[
            "ask",
            "listen",
            "--option",
            "approve",
            "--attach",
            a.to_str().unwrap(),
            "--attach",
            b.to_str().unwrap(),
        ],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let id = stdout(&out).trim().trim_start_matches('#').to_string();

    let shown = stdout(&mem(&w, &repo, &["show", &id]));
    assert!(shown.contains("file: a.mp3 (5 bytes)"), "{shown}");
    assert!(shown.contains("file: কথা one.txt (3 bytes)"), "{shown}");

    let json = stdout(&mem(&w, &repo, &["show", &id, "--json"]));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let list = &v["items"][0]["attachments"];
    assert_eq!(list[0]["path"], a.to_str().unwrap());
    assert_eq!(list[0]["name"], "a.mp3");
    assert_eq!(list[0]["size"], 5);
    assert_eq!(list[1]["name"], "কথা one.txt");
}

#[test]
fn a_relative_path_is_stored_absolute() {
    let w = World::new("af-rel");
    let repo = w.repo("thing", None);
    std::fs::write(repo.join("s.txt"), b"xy").unwrap();
    let out = mem(&w, &repo, &["ask", "see", "--attach", "s.txt", "--json"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let id = serde_json::from_str::<serde_json::Value>(&stdout(&out)).unwrap()["short_id"]
        .as_str()
        .unwrap()
        .to_string();
    let json = stdout(&mem(&w, &repo, &["show", &id, "--json"]));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let stored = v["items"][0]["attachments"][0]["path"].as_str().unwrap();
    assert!(Path::new(stored).is_absolute(), "{stored}");
    assert!(stored.ends_with("/s.txt"), "{stored}");
}

#[test]
fn a_missing_file_or_a_directory_is_refused_and_nothing_is_written() {
    let w = World::new("af-bad");
    let repo = w.repo("thing", None);
    std::fs::create_dir_all(repo.join("somedir")).unwrap();
    for bad in ["missing.mp3", "somedir"] {
        let out = mem(&w, &repo, &["ask", "listen", "--attach", bad]);
        assert_eq!(code(&out), 2, "{bad}: {}", stderr(&out));
        assert!(stderr(&out).contains(bad), "{}", stderr(&out));
    }
    assert_eq!(questions_count(&w, &repo), 0);
}

#[test]
fn six_files_are_refused_naming_the_limit() {
    let w = World::new("af-six");
    let repo = w.repo("thing", None);
    let mut args = vec!["ask", "listen"];
    for n in 0..6 {
        std::fs::write(repo.join(format!("f{n}.txt")), b"x").unwrap();
    }
    let names: Vec<String> = (0..6).map(|n| format!("f{n}.txt")).collect();
    for name in &names {
        args.push("--attach");
        args.push(name);
    }
    let out = mem(&w, &repo, &args);
    assert_eq!(code(&out), 2, "{}", stderr(&out));
    assert!(stderr(&out).contains('5'), "{}", stderr(&out));
    assert_eq!(questions_count(&w, &repo), 0);
}

#[test]
fn over_the_remote_attach_is_refused_and_nothing_is_forwarded() {
    let w = World::new("af-remote");
    std::fs::write(w.dir.path().join("a.txt"), b"x").unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let url = format!("http://127.0.0.1:{}", server.local_addr().unwrap().port());
    let out = mem_env(
        &w,
        w.dir.path(),
        &["ask", "listen", "--attach", "a.txt"],
        &[("MEM_REMOTE", &url)],
    );
    assert_eq!(code(&out), 2, "{}", stderr(&out));
    assert!(stderr(&out).contains("local hub"), "{}", stderr(&out));
    assert!(server.accept().is_err(), "the server was called");
}
