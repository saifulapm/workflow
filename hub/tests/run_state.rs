//! A caller on a machine's own socket asks whether an amx run on a named
//! machine is live, dead, on a machine that is offline, or unknown. Only a
//! positive listing says dead.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use common::{Hub, TempDir, body_of, status_of};

const TOKEN: &str = "peer-token-for-tests-0123456789abcdef";
const CLOUD: &str = "cloud-token-for-tests-0123456789abcdef";

const LISTING: &str = r#"[{"id":"work1","state":"working","ended":0,"created":1},{"id":"stop1","state":"stopped","ended":0,"created":1}]"#;

/// A fake amx that lists `LISTING`.
fn amx_listing(dir: &TempDir, machine: &str) -> PathBuf {
    let bin = dir.join(&format!("{machine}-bin"));
    common::fixture_bin(&bin, "amx", &format!("echo '{LISTING}'"));
    bin
}

/// A fake amx that cannot say.
fn amx_broken(dir: &TempDir, machine: &str) -> PathBuf {
    let bin = dir.join(&format!("{machine}-bin"));
    common::fixture_bin(&bin, "amx", "exit 1");
    bin
}

/// A local hub named `machine` whose tailnet is `peers`, each a `host:port`.
fn spawn(dir: &TempDir, machine: &str, peers: &[String], bin: &Path) -> Hub {
    let home = dir.join(machine);
    std::fs::create_dir_all(home.join("config/qshell")).unwrap();
    std::fs::create_dir_all(home.join("run")).unwrap();
    std::fs::write(home.join("config/qshell/machine"), format!("{machine}\n")).unwrap();
    let socket = home.join("local.sock");
    let runtime = home.join("run");
    Hub::spawn_env(
        &home,
        &[bin],
        &["local", "--port", "0"],
        &[
            ("HUB_PEER_TOKEN", TOKEN),
            ("HUB_CLOUD_TOKEN", CLOUD),
            ("HUB_LOCAL_SOCKET", socket.to_str().unwrap()),
            ("HUB_HOST", "127.0.0.1"),
            ("HUB_PEERS", &peers.join(",")),
            ("XDG_RUNTIME_DIR", runtime.to_str().unwrap()),
        ],
    )
}

fn addr(hub: &Hub) -> String {
    format!("127.0.0.1:{}", hub.port)
}

/// The body of `GET /run` for `machine` and `id` on `machine`'s socket.
fn run_on(dir: &TempDir, asked: &str, query: &str) -> (u16, String) {
    let mut stream = UnixStream::connect(dir.join(asked).join("local.sock")).unwrap();
    stream
        .write_all(format!("GET /run?{query} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    (status_of(&response), body_of(&response).to_string())
}

fn state(dir: &TempDir, asked: &str, machine: &str, id: &str) -> String {
    let (status, body) = run_on(dir, asked, &format!("machine={machine}&id={id}"));
    assert_eq!(status, 200, "{body}");
    body
}

fn peer_get(hub: &Hub, path: &str, bearer: Option<&str>) -> u16 {
    let auth = bearer
        .map(|b| format!("Authorization: Bearer {b}\r\n"))
        .unwrap_or_default();
    status_of(&hub.raw(&format!(
        "GET {path} HTTP/1.1\r\nHost: x\r\n{auth}Connection: close\r\n\r\n"
    )))
}

#[test]
fn a_run_mini_lists_as_working_is_live_and_a_stopped_or_unlisted_one_is_dead() {
    let dir = TempDir::new("run-state-peer");
    let mini = spawn(&dir, "mini", &[], &amx_listing(&dir, "mini"));
    let _nuc = spawn(&dir, "nuc", &[addr(&mini)], &amx_listing(&dir, "nuc"));

    assert_eq!(state(&dir, "nuc", "mini", "work1"), r#"{"state":"live"}"#);
    assert_eq!(state(&dir, "nuc", "mini", "stop1"), r#"{"state":"dead"}"#);
    assert_eq!(state(&dir, "nuc", "mini", "nope"), r#"{"state":"dead"}"#);
}

#[test]
fn a_machine_no_peer_names_or_whose_hub_stopped_is_offline() {
    let dir = TempDir::new("run-state-offline");
    let mini = spawn(&dir, "mini", &[], &amx_listing(&dir, "mini"));
    let _nuc = spawn(&dir, "nuc", &[addr(&mini)], &amx_listing(&dir, "nuc"));

    assert_eq!(
        state(&dir, "nuc", "studio", "work1"),
        r#"{"state":"offline"}"#
    );
    drop(mini);
    assert_eq!(
        state(&dir, "nuc", "mini", "work1"),
        r#"{"state":"offline"}"#
    );
}

#[test]
fn a_peer_whose_amx_cannot_say_is_unknown_never_dead() {
    let dir = TempDir::new("run-state-unknown");
    let mini = spawn(&dir, "mini", &[], &amx_broken(&dir, "mini"));
    let _nuc = spawn(&dir, "nuc", &[addr(&mini)], &amx_listing(&dir, "nuc"));

    assert_eq!(
        state(&dir, "nuc", "mini", "work1"),
        r#"{"state":"unknown"}"#
    );
}

#[test]
fn this_machine_answers_from_its_own_amx() {
    let dir = TempDir::new("run-state-self");
    let _nuc = spawn(&dir, "nuc", &[], &amx_listing(&dir, "nuc"));

    assert_eq!(state(&dir, "nuc", "nuc", "work1"), r#"{"state":"live"}"#);
    assert_eq!(state(&dir, "nuc", "nuc", "stop1"), r#"{"state":"dead"}"#);
    assert_eq!(state(&dir, "nuc", "nuc", "nope"), r#"{"state":"dead"}"#);
}

#[test]
fn this_machine_with_an_amx_that_cannot_say_is_unknown() {
    let dir = TempDir::new("run-state-self-broken");
    let _nuc = spawn(&dir, "nuc", &[], &amx_broken(&dir, "nuc"));

    assert_eq!(state(&dir, "nuc", "nuc", "work1"), r#"{"state":"unknown"}"#);
}

#[test]
fn a_listing_the_hub_cannot_read_is_unknown_never_dead() {
    let dir = TempDir::new("run-state-shape");
    let bin = dir.join("nuc-bin");
    common::fixture_bin(
        &bin,
        "amx",
        r#"echo '[{"id":"work1","state":"working","ended":0},{"name":"work2","state":"working"}]'"#,
    );
    let _nuc = spawn(&dir, "nuc", &[], &bin);

    assert_eq!(state(&dir, "nuc", "nuc", "work1"), r#"{"state":"unknown"}"#);
}

#[test]
fn a_peer_from_before_run_here_is_unknown() {
    let dir = TempDir::new("run-state-old");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let old = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]);
            let reply = if head.starts_with("GET /ping ") {
                "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nmini"
            } else {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            };
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    let _nuc = spawn(&dir, "nuc", &[old], &amx_listing(&dir, "nuc"));

    assert_eq!(
        state(&dir, "nuc", "mini", "work1"),
        r#"{"state":"unknown"}"#
    );
}

#[test]
fn a_missing_or_empty_machine_or_id_is_a_bad_request() {
    let dir = TempDir::new("run-state-bad");
    let _nuc = spawn(&dir, "nuc", &[], &amx_listing(&dir, "nuc"));

    for query in [
        "",
        "id=work1",
        "machine=nuc",
        "machine=&id=work1",
        "machine=nuc&id=",
    ] {
        assert_eq!(run_on(&dir, "nuc", query).0, 400, "{query}");
    }
}

#[test]
fn run_here_is_for_a_device_peer_only() {
    let dir = TempDir::new("run-state-guards");
    let mini = spawn(&dir, "mini", &[], &amx_listing(&dir, "mini"));

    assert_eq!(peer_get(&mini, "/run/here?id=work1", None), 401);
    assert_eq!(peer_get(&mini, "/run/here?id=work1", Some(CLOUD)), 403);
    assert_eq!(peer_get(&mini, "/run/here?id=work1", Some(TOKEN)), 200);
    assert_eq!(peer_get(&mini, "/run/here", Some(TOKEN)), 400);
    assert_eq!(
        peer_get(&mini, "/run?machine=mini&id=work1", Some(TOKEN)),
        404
    );
}
