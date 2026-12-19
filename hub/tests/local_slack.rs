//! Two local hubs and Slack: a question asked on one is posted to Slack, a
//! tap on its button reaches whichever local hub holds the Socket Mode
//! connection Slack picked, and that hub hands the answer to the hub that
//! asked, whose waiting mem wakes.

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use common::{Hub, TempDir, body_of, status_of};
use serde_json::{Value, json};
use tungstenite::Message;

const TOKEN: &str = "peer-token-for-tests-0123456789abcdef";
const BOT: &str = "xoxb-fake-SECRET-BOT";
const APP: &str = "xapp-fake-SECRET-APP";
const SAIFUL: &str = "U0SAIFUL";
const PHOTO: &[u8] = b"\x89PNG\r\n\x1a\nfake photo bytes";

/// A fake Slack: the Web API on one port and Socket Mode on another. Frames
/// sent down `push` go to the newest Socket Mode connection.
struct Fake {
    api: String,
    /// Where the fake serves a file: `http://127.0.0.1:<port>`.
    origin: String,
    calls: Arc<Mutex<Vec<(String, String)>>>,
    push: mpsc::Sender<String>,
    acks: Arc<Mutex<Vec<String>>>,
    dm: Arc<Mutex<Dm>>,
    /// While set, chat.postMessage answers `channel_not_found`.
    refuse_post: Arc<AtomicBool>,
    /// While set, files.getUploadURLExternal answers `missing_scope`.
    refuse_upload: Arc<AtomicBool>,
}

/// One POST to an upload URL: its path, Content-Length, Authorization and
/// bytes.
struct Upload {
    path: String,
    length: usize,
    auth: String,
    bytes: Vec<u8>,
}

/// Saiful's DM as Slack keeps it, shared by the fakes of a pair: each hub
/// holds a connection of its own, but both read one conversation.
#[derive(Default)]
struct Dm {
    /// A parent has no `thread_ts`; a reply does.
    messages: Vec<Value>,
    files: HashMap<String, Vec<u8>>,
    /// What the bot POSTed to the upload URLs it was given.
    uploads: Vec<Upload>,
}

fn fake() -> Fake {
    fake_on(Arc::default())
}

fn fake_on(dm: Arc<Mutex<Dm>>) -> Fake {
    let ws = TcpListener::bind("127.0.0.1:0").unwrap();
    let ws_port = ws.local_addr().unwrap().port();
    let (push, frames) = mpsc::channel::<String>();
    let acks = Arc::new(Mutex::new(Vec::new()));
    {
        let acks = Arc::clone(&acks);
        thread::spawn(move || {
            let (stream, _) = ws.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket
                .send(Message::text(r#"{"type":"hello","num_connections":1}"#))
                .unwrap();
            socket
                .get_mut()
                .set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            loop {
                if let Ok(frame) = frames.try_recv() {
                    socket.send(Message::text(frame)).unwrap();
                }
                match socket.read() {
                    Ok(Message::Text(text)) => acks.lock().unwrap().push(text.to_string()),
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            || e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(_) => return,
                }
            }
        });
    }
    let http = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", http.local_addr().unwrap());
    let api = format!("{origin}/api");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let refuse_post = Arc::new(AtomicBool::new(false));
    let refuse_upload = Arc::new(AtomicBool::new(false));
    {
        let calls = Arc::clone(&calls);
        let dm = Arc::clone(&dm);
        let refuse_post = Arc::clone(&refuse_post);
        let refuse_upload = Arc::clone(&refuse_upload);
        thread::spawn(move || {
            for stream in http.incoming() {
                let Ok(stream) = stream else { continue };
                serve(stream, ws_port, &calls, &dm, &refuse_post, &refuse_upload);
            }
        });
    }
    Fake {
        api,
        origin,
        calls,
        push,
        acks,
        dm,
        refuse_post,
        refuse_upload,
    }
}

/// `a=b&c=d`, as a form body carries a method's arguments, decoded.
fn form(body: &str) -> HashMap<String, String> {
    body.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

/// A form value's `%XX` escapes and `+` spaces, undone.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            // A `%` with no hex after it, as a JSON body may hold, stays.
            b'%' if let Some(Ok(b)) = value
                .get(i + 1..i + 3)
                .map(|hex| u8::from_str_radix(hex, 16)) =>
            {
                out.push(b);
                i += 3;
                continue;
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).unwrap()
}

/// A message as a read method returns it: with its metadata only when asked.
fn as_read(message: &Value, args: &HashMap<String, String>) -> Value {
    let mut message = message.clone();
    if args.get("include_all_metadata").map(String::as_str) != Some("true") {
        message.as_object_mut().unwrap().remove("metadata");
    }
    message
}

fn serve(
    stream: TcpStream,
    ws_port: u16,
    calls: &Mutex<Vec<(String, String)>>,
    dm: &Mutex<Dm>,
    refuse_post: &AtomicBool,
    refuse_upload: &AtomicBool,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split(' ').nth(1).unwrap_or("").to_string();
    let mut length = 0;
    let mut auth = String::new();
    let mut host = String::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            } else if name.eq_ignore_ascii_case("authorization") {
                auth = value.trim().to_string();
            } else if name.eq_ignore_ascii_case("host") {
                host = value.trim().to_string();
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    // An upload's bytes need not be text.
    let text = String::from_utf8_lossy(&body).into_owned();
    let args = form(&text);
    let arg = |name: &str| args.get(name).map(String::as_str);
    let mut kind = "application/json";
    let reply: Vec<u8> = match path.as_str() {
        "/api/chat.postMessage" if refuse_post.load(Ordering::SeqCst) => {
            br#"{"ok":false,"error":"channel_not_found"}"#.to_vec()
        }
        // A reply in a thread, with a ts of its own.
        "/api/chat.postMessage" if text.contains("\"thread_ts\"") => {
            let posted: Value = serde_json::from_str(&text).unwrap();
            let mut dm = dm.lock().unwrap();
            let ts = format!("1700000002.{:06}", dm.messages.len());
            dm.messages.push(json!({
                "type": "message",
                "bot_id": "B0BOT",
                "ts": ts,
                "thread_ts": posted["thread_ts"],
                "text": posted["text"],
            }));
            json!({"ok": true, "channel": "D0DM", "ts": ts})
                .to_string()
                .into_bytes()
        }
        "/api/files.getUploadURLExternal" if refuse_upload.load(Ordering::SeqCst) => {
            br#"{"ok":false,"error":"missing_scope"}"#.to_vec()
        }
        "/api/files.getUploadURLExternal" => {
            let n = calls
                .lock()
                .unwrap()
                .iter()
                .filter(|(p, _)| p == &path)
                .count()
                + 1;
            json!({"ok": true, "upload_url": format!("http://{host}/upload/F{n}"), "file_id": format!("F{n}")})
                .to_string()
                .into_bytes()
        }
        upload if upload.starts_with("/upload/") => {
            dm.lock().unwrap().uploads.push(Upload {
                path: upload.to_string(),
                length,
                auth: auth.clone(),
                bytes: body.clone(),
            });
            kind = "text/plain";
            format!("OK - {length}").into_bytes()
        }
        "/api/files.completeUploadExternal" => br#"{"ok":true}"#.to_vec(),
        "/api/chat.postMessage" => {
            let posted: Value = serde_json::from_str(&text).unwrap();
            dm.lock().unwrap().messages.push(json!({
                "type": "message",
                "bot_id": "B0BOT",
                "ts": "1700000000.000100",
                "text": posted["text"],
                "blocks": posted["blocks"],
                "metadata": posted["metadata"],
            }));
            br#"{"ok":true,"channel":"D0DM","ts":"1700000000.000100"}"#.to_vec()
        }
        // Slack refuses an update whose text is over 4,000 characters, and
        // a section over 3,000.
        "/api/chat.update" => {
            let update: Value = serde_json::from_str(&text).unwrap();
            let long_section = update["blocks"].as_array().into_iter().flatten().any(|b| {
                b["text"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .count()
                    > 3000
            });
            if update["text"].as_str().unwrap_or_default().chars().count() > 4000 {
                br#"{"ok":false,"error":"msg_too_long"}"#.to_vec()
            } else if long_section {
                br#"{"ok":false,"error":"invalid_blocks"}"#.to_vec()
            } else {
                br#"{"ok":true}"#.to_vec()
            }
        }
        "/api/apps.connections.open" => {
            format!(r#"{{"ok":true,"url":"ws://127.0.0.1:{ws_port}/link/?ticket=t1"}}"#)
                .into_bytes()
        }
        "/api/conversations.open" if arg("users") == Some(SAIFUL) => {
            br#"{"ok":true,"channel":{"id":"D0DM"}}"#.to_vec()
        }
        "/api/conversations.history" if arg("channel") == Some("D0DM") => {
            let dm = dm.lock().unwrap();
            let parents: Vec<Value> = dm
                .messages
                .iter()
                .filter(|m| m.get("thread_ts").is_none())
                .map(|m| {
                    let mut m = as_read(m, &args);
                    let replies = dm
                        .messages
                        .iter()
                        .filter(|r| r["thread_ts"] == m["ts"])
                        .count();
                    if replies > 0 {
                        m["reply_count"] = json!(replies);
                        m["thread_ts"] = m["ts"].clone();
                    }
                    m
                })
                .rev()
                .collect();
            json!({"ok": true, "messages": parents})
                .to_string()
                .into_bytes()
        }
        "/api/conversations.replies" if arg("channel") == Some("D0DM") => {
            let ts = arg("ts").unwrap_or_default();
            let limit = arg("limit").and_then(|l| l.parse().ok()).unwrap_or(1000);
            let dm = dm.lock().unwrap();
            let thread: Vec<Value> = dm
                .messages
                .iter()
                .filter(|m| m["ts"] == ts || m["thread_ts"] == ts)
                .take(limit)
                .map(|m| as_read(m, &args))
                .collect();
            json!({"ok": true, "messages": thread})
                .to_string()
                .into_bytes()
        }
        file if file.starts_with("/files/") => {
            if auth == format!("Bearer {BOT}") {
                kind = "application/octet-stream";
                dm.lock().unwrap().files[file].clone()
            } else {
                b"not without the bot token".to_vec()
            }
        }
        _ => br#"{"ok":false,"error":"unknown_method"}"#.to_vec(),
    };
    calls.lock().unwrap().push((path, text));
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reply.len()
    );
    let _ = stream.write_all(&reply);
}

impl Fake {
    fn calls_to(&self, method: &str) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path == &format!("/api/{method}"))
            .map(|(_, body)| body.clone())
            .collect()
    }

    /// A block_actions envelope: `user` tapped the button whose value is
    /// `value`.
    fn tap(&self, user: &str, value: &str) {
        let payload = json!({
            "type": "block_actions",
            "user": {"id": user},
            "container": {"channel_id": "D0DM", "message_ts": "1700000000.000100"},
            "actions": [{"action_id": "answer:0", "value": value}],
        });
        let envelope = json!({
            "envelope_id": "env-1",
            "type": "interactive",
            "payload": payload,
        });
        self.push.send(envelope.to_string()).unwrap();
    }

    /// An events_api envelope carrying one DM message event.
    fn event(&self, event: Value) {
        let envelope = json!({
            "envelope_id": "env-2",
            "type": "events_api",
            "payload": {"type": "event_callback", "event": event},
        });
        self.push.send(envelope.to_string()).unwrap();
    }

    /// A file only the bot token can fetch, and its private URL.
    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = format!("/files/{name}");
        self.dm
            .lock()
            .unwrap()
            .files
            .insert(path.clone(), bytes.to_vec());
        format!("{}{path}", self.origin)
    }
}

/// `user`'s reply in the thread of the posted question.
fn reply_by(user: &str, text: &str) -> Value {
    json!({
        "type": "message",
        "channel": "D0DM",
        "user": user,
        "text": text,
        "ts": "1700000001.000200",
        "thread_ts": "1700000000.000100",
    })
}

/// `event` with one PNG attached, as a `file_share` message carries it.
fn with_photo(mut event: Value, url: &str) -> Value {
    event["subtype"] = json!("file_share");
    event["files"] = json!([{
        "mimetype": "image/png",
        "url_private": url,
        "url_private_download": url,
    }]);
    event
}

/// A mem that copies the file it is handed, which the hub removes once mem
/// returns (a screenshot to `shot.bin`, evidence to `evidence.bin`), then
/// logs its argv as one line to `mem.log`, so a test that sees the line finds
/// the file.
fn recording_mem(dir: &TempDir) -> std::path::PathBuf {
    let bin = dir.join("bin");
    common::fixture_mem(
        &bin,
        &format!(
            "case \"$*\" in *questions*) echo '{{\"questions\":[]}}'; exit 0;; esac\n\
             prev=''\n\
             for a in \"$@\"; do\n\
             if [ \"$prev\" = --screenshot ]; then cp \"$a\" '{d}/shot.bin'; fi\n\
             prev=\"$a\"\n\
             done\n\
             all=\"$*\"; [ \"${{1#--project=}}\" != \"$1\" ] && shift\n\
             if [ \"$1 $2\" = 'evidence add' ]; then cp \"$5\" '{d}/evidence.bin'; fi\n\
             printf '%s\\n' \"$all\" >> '{d}/mem.log'\n\
             exit 0",
            d = dir.path().display()
        ),
    );
    bin
}

/// What the recording mem was asked, one argv a line.
fn mem_log(dir: &TempDir) -> Vec<String> {
    std::fs::read_to_string(dir.join("mem.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn spawn_local(dir: &TempDir, machine: &str, slack: &Fake, log: &Path) -> Hub {
    spawn_local_on(dir, machine, slack, log, 0)
}

fn spawn_local_on(dir: &TempDir, machine: &str, slack: &Fake, log: &Path, port: u16) -> Hub {
    let bin = recording_mem(dir);
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("config/qshell")).unwrap();
    std::fs::write(home.join("config/qshell/machine"), machine).unwrap();
    let socket = dir.join("local.sock");
    let file = std::fs::File::create(log).unwrap();
    let port = port.to_string();
    Hub::spawn_with_stderr(
        &home,
        &[&bin],
        &["local", "--port", &port],
        &[
            ("HUB_PEER_TOKEN", TOKEN),
            ("HUB_LOCAL_SOCKET", socket.to_str().unwrap()),
            ("HUB_HOST", "127.0.0.1"),
            ("SLACK_BOT_TOKEN", BOT),
            ("SLACK_APP_TOKEN", APP),
            ("SLACK_USER_ID", SAIFUL),
            ("SLACK_API_URL", &slack.api),
            ("HUB_WEB_URL", "https://hub.example/"),
        ],
        file,
    )
}

fn on_socket(socket: &Path, request: &str) -> String {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

fn ask(socket: &Path, audience: &str) {
    ask_with(socket, audience, &["yes", "no"]);
}

fn ask_with(socket: &Path, audience: &str, options: &[&str]) {
    ask_body(
        socket,
        json!({
            "id": "ABCD1234",
            "project": "walk",
            "text": "probe?",
            "options": options,
            "audience": audience,
        }),
    );
}

fn ask_body(socket: &Path, body: Value) {
    let body = body.to_string();
    let response = on_socket(
        socket,
        &format!(
            "POST /ask HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(status_of(&response), 200, "{response}");
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// A `GET /wait/ABCD1234` held on `socket` from now: its response and how
/// long it took.
fn waiting(socket: &Path, hold: u64) -> thread::JoinHandle<(String, Duration)> {
    let socket = socket.to_path_buf();
    thread::spawn(move || {
        let started = Instant::now();
        let response = on_socket(
            &socket,
            &format!("GET /wait/ABCD1234?s={hold} HTTP/1.1\r\nHost: x\r\n\r\n"),
        );
        (response, started.elapsed())
    })
}

/// The value of the posted message's button for `option`.
fn button_value(posted: &str, option: &str) -> String {
    let message: Value = serde_json::from_str(posted).unwrap();
    for block in message["blocks"].as_array().unwrap() {
        for element in block["elements"].as_array().into_iter().flatten() {
            let value = element["value"].as_str().unwrap_or_default();
            if let Ok(v) = serde_json::from_str::<Value>(value)
                && v["o"] == option
            {
                return value.to_string();
            }
        }
    }
    panic!("no button for {option} in {posted}");
}

struct Pair {
    asker_dir: TempDir,
    _taker_dir: TempDir,
    asker_slack: Fake,
    asker_log: std::path::PathBuf,
    _asker: Hub,
    taker_slack: Fake,
    taker_log: std::path::PathBuf,
    _taker: Hub,
}

fn pair(tag: &str) -> Pair {
    let asker_dir = TempDir::new(&format!("{tag}-asker"));
    let taker_dir = TempDir::new(&format!("{tag}-taker"));
    // Two connections to one workspace: both read the same DM.
    let asker_slack = fake();
    let taker_slack = fake_on(Arc::clone(&asker_slack.dm));
    let asker_log = asker_dir.join("stderr.log");
    let taker_log = taker_dir.join("stderr.log");
    let asker = spawn_local(&asker_dir, "cloudbox", &asker_slack, &asker_log);
    let taker = spawn_local(&taker_dir, "mini", &taker_slack, &taker_log);
    Pair {
        asker_dir,
        _taker_dir: taker_dir,
        asker_slack,
        asker_log,
        _asker: asker,
        taker_slack,
        taker_log,
        _taker: taker,
    }
}

/// Asks ABCD1234 on the asker and waits for its Slack post.
fn asked(p: &Pair, options: &[&str]) -> String {
    ask_with(&p.asker_dir.join("local.sock"), "human", options);
    wait_until("the question posted", || {
        !p.asker_slack.calls_to("chat.postMessage").is_empty()
    });
    p.asker_slack.calls_to("chat.postMessage")[0].clone()
}

#[test]
fn a_tap_on_another_machine_wakes_the_wait_on_the_asking_one() {
    let p = pair("ls-tap");
    let socket = p.asker_dir.join("local.sock");
    ask(&socket, "human");

    wait_until("the question posted", || {
        !p.asker_slack.calls_to("chat.postMessage").is_empty()
    });
    let posted = &p.asker_slack.calls_to("chat.postMessage")[0];
    let value = button_value(posted, "yes");
    let carried: Value = serde_json::from_str(&value).unwrap();
    assert!(
        carried["m"].as_str().unwrap().starts_with("127.0.0.1:"),
        "the asker names itself with its port: {value}"
    );
    assert_eq!(carried["q"], "ABCD1234");

    let waiter = waiting(&socket, 10);
    thread::sleep(Duration::from_millis(200));
    // Slack hands the tap to the other machine's connection.
    p.taker_slack.tap(SAIFUL, &value);
    let (response, took) = waiter.join().unwrap();
    assert_eq!(status_of(&response), 200, "{response}");
    assert_eq!(body_of(&response), "yes");
    assert!(took < Duration::from_secs(2), "{took:?}");

    wait_until("the envelope acked", || {
        p.taker_slack
            .acks
            .lock()
            .unwrap()
            .iter()
            .any(|a| a.contains("env-1"))
    });
    wait_until("the message marked answered", || {
        !p.taker_slack.calls_to("chat.update").is_empty()
    });
    let logs = std::fs::read_to_string(&p.asker_log).unwrap()
        + &std::fs::read_to_string(&p.taker_log).unwrap();
    assert!(
        !logs.contains(BOT) && !logs.contains(APP) && !logs.contains(TOKEN),
        "{logs}"
    );
}

#[test]
fn a_tap_by_anyone_but_saiful_answers_nothing_and_is_logged() {
    let p = pair("ls-refuse");
    let socket = p.asker_dir.join("local.sock");
    ask(&socket, "human");
    wait_until("the question posted", || {
        !p.asker_slack.calls_to("chat.postMessage").is_empty()
    });
    let value = button_value(&p.asker_slack.calls_to("chat.postMessage")[0], "yes");

    p.taker_slack.tap("U0SOMEONE", &value);
    wait_until("the refusal logged", || {
        std::fs::read_to_string(&p.taker_log)
            .is_ok_and(|l| l.contains("refused a tap by U0SOMEONE"))
    });
    let response = on_socket(
        &socket,
        "GET /wait/ABCD1234?s=1 HTTP/1.1\r\nHost: x\r\n\r\n",
    );
    assert_eq!(status_of(&response), 204, "{response}");
    assert!(p.taker_slack.calls_to("chat.update").is_empty());
}

#[test]
fn an_orchestrators_question_never_reaches_slack() {
    let p = pair("ls-orch");
    ask(&p.asker_dir.join("local.sock"), "orchestrator");
    thread::sleep(Duration::from_millis(500));
    assert!(p.asker_slack.calls_to("chat.postMessage").is_empty());
}

#[test]
fn a_roadmap_review_never_reaches_slack() {
    let p = pair("ls-review");
    let body = json!({
        "id": "REVW1234",
        "project": "walk",
        "text": "Review the walk roadmap",
        "options": ["approve", "changes"],
        "audience": "human",
    })
    .to_string();
    let response = on_socket(
        &p.asker_dir.join("local.sock"),
        &format!(
            "POST /ask HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(status_of(&response), 200, "{response}");
    wait_until("the skip logged", || {
        std::fs::read_to_string(&p.asker_log).is_ok_and(|l| {
            l.contains("#REVW1234 not posted to Slack: a roadmap review is answered on the hub")
        })
    });
    assert!(p.asker_slack.calls_to("chat.postMessage").is_empty());
}

/// A question the fake refuses to post leaves a line naming it and Slack's
/// error.
#[test]
fn a_refused_post_is_logged_with_the_question_and_slacks_error() {
    let dir = TempDir::new("ls-refused");
    let log = dir.join("stderr.log");
    let slack = fake();
    slack.refuse_post.store(true, Ordering::SeqCst);
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    ask_with(&dir.join("local.sock"), "human", &["yes", "no"]);
    wait_until("the refusal logged", || {
        std::fs::read_to_string(&log).is_ok_and(|l| {
            l.lines().any(|l| {
                l.contains("#ABCD1234 not posted to Slack") && l.contains("channel_not_found")
            })
        })
    });
}

/// A question too long for Slack posts as its head and a link to the hub,
/// so the update that closes it is under Slack's 4,000 characters.
#[test]
fn a_long_question_posts_its_head_and_closes_on_slack() {
    let dir = TempDir::new("ls-long");
    let log = dir.join("stderr.log");
    let slack = fake();
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    let lines: Vec<String> = (0..12)
        .map(|i| format!("{i:02} {}", "word ".repeat(66)))
        .collect();
    let long = lines.join("\n");
    assert!(long.chars().count() > 3990, "the question is about 4,000");
    ask_body(
        &dir.join("local.sock"),
        json!({
            "id": "ABCD1234",
            "project": "walk",
            "text": long,
            "options": ["yes", "no"],
            "audience": "human",
        }),
    );
    wait_until("the question posted", || {
        !slack.calls_to("chat.postMessage").is_empty()
    });
    let body = slack.calls_to("chat.postMessage")[0].clone();
    let posted: Value = serde_json::from_str(&body).unwrap();
    let link = "… the rest is in the hub: https://hub.example/p/walk/questions";
    let section = posted["blocks"][0]["text"]["text"].as_str().unwrap();
    let text = posted["text"].as_str().unwrap();
    assert!(section.ends_with(link), "{section:?}");
    assert!(text.ends_with(link), "{text:?}");
    assert!(section.chars().count() <= 3000);
    assert!(text.chars().count() <= 4000);
    assert_eq!(posted["blocks"][1]["elements"].as_array().unwrap().len(), 2);

    slack.tap(SAIFUL, &button_value(&body, "yes"));
    wait_until("the message updated", || {
        !slack.calls_to("chat.update").is_empty()
    });
    let update: Value = serde_json::from_str(&slack.calls_to("chat.update")[0]).unwrap();
    assert!(update["text"].as_str().unwrap().chars().count() <= 4000);
    wait_until("the answer logged", || {
        std::fs::read_to_string(&log).is_ok_and(|l| l.contains("answered from Slack"))
    });
    thread::sleep(Duration::from_millis(300));
    let logs = std::fs::read_to_string(&log).unwrap();
    assert!(!logs.contains("not marked answered"), "{logs}");
    assert_eq!(slack.calls_to("chat.postMessage").len(), 1);
}

/// A short first line and then one long paragraph: the head keeps as much
/// of the paragraph as fits, not the first line alone, so the phone can
/// still read the question.
#[test]
fn a_long_paragraph_after_a_short_line_keeps_its_start() {
    let dir = TempDir::new("ls-para");
    let log = dir.join("stderr.log");
    let slack = fake();
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    let long = format!("Review the voice\n{}", "the take runs long ".repeat(250));
    ask_body(
        &dir.join("local.sock"),
        json!({
            "id": "ABCD1234",
            "project": "walk",
            "text": long,
            "options": ["yes", "no"],
            "audience": "human",
        }),
    );
    wait_until("the question posted", || {
        !slack.calls_to("chat.postMessage").is_empty()
    });
    let body = slack.calls_to("chat.postMessage")[0].clone();
    let posted: Value = serde_json::from_str(&body).unwrap();
    for shown in [
        posted["blocks"][0]["text"]["text"].as_str().unwrap(),
        posted["text"].as_str().unwrap(),
    ] {
        assert!(shown.contains("the take runs long the take"), "{shown:?}");
        assert!(shown.chars().count() > 2000, "{shown:?}");
    }
    slack.tap(SAIFUL, &button_value(&body, "yes"));
    wait_until("the answer logged", || {
        std::fs::read_to_string(&log).is_ok_and(|l| l.contains("answered from Slack"))
    });
    wait_until("the message updated", || {
        !slack.calls_to("chat.update").is_empty()
    });
    thread::sleep(Duration::from_millis(300));
    let logs = std::fs::read_to_string(&log).unwrap();
    assert!(!logs.contains("not marked answered"), "{logs}");
}

/// A tap on a question already answered changes nothing, but the message
/// still loses its buttons and shows the answer that stands.
#[test]
fn a_tap_on_an_answered_question_clears_its_buttons_with_the_standing_answer() {
    let p = pair("ls-late");
    ask(&p.asker_dir.join("local.sock"), "human");
    wait_until("the question posted", || {
        !p.asker_slack.calls_to("chat.postMessage").is_empty()
    });
    let posted = p.asker_slack.calls_to("chat.postMessage")[0].clone();
    p.taker_slack.tap(SAIFUL, &button_value(&posted, "yes"));
    wait_until("the first update", || {
        p.taker_slack.calls_to("chat.update").len() == 1
    });
    p.taker_slack.tap(SAIFUL, &button_value(&posted, "no"));
    wait_until("the second update", || {
        p.taker_slack.calls_to("chat.update").len() == 2
    });
    let second = &p.taker_slack.calls_to("chat.update")[1];
    assert!(second.contains("Answered: yes"), "{second}");
    assert!(!second.contains("\"actions\""), "{second}");
}

/// The option the asker recommends is named under the question, and its
/// button is the green one.
#[test]
fn the_recommended_option_is_named_and_its_button_is_primary() {
    let dir = TempDir::new("ls-recommend");
    let log = dir.join("stderr.log");
    let slack = fake();
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    ask_body(
        &dir.join("local.sock"),
        json!({
            "id": "ABCD1234",
            "project": "walk",
            "text": "probe?",
            "options": ["yes", "no"],
            "recommend": "no",
            "audience": "human",
        }),
    );
    wait_until("the question posted", || {
        !slack.calls_to("chat.postMessage").is_empty()
    });
    let posted: Value = serde_json::from_str(&slack.calls_to("chat.postMessage")[0]).unwrap();
    let section = posted["blocks"][0]["text"]["text"].as_str().unwrap();
    assert!(section.ends_with("\n_Recommended: no_"), "{section:?}");
    let buttons = posted["blocks"][1]["elements"].as_array().unwrap();
    assert_eq!(buttons[0]["text"]["text"], "yes");
    assert!(buttons[0].get("style").is_none(), "{}", buttons[0]);
    assert_eq!(buttons[1]["text"]["text"], "no");
    assert_eq!(buttons[1]["style"], "primary");
}

/// A question answered from the terminal after its hub restarted still
/// loses its buttons: the hub finds its post in the DM by the question's
/// metadata, since the restart forgot where it posted.
#[test]
fn an_answer_after_a_restart_still_clears_the_posts_buttons() {
    let dir = TempDir::new("ls-restart-close");
    let log = dir.join("stderr.log");
    let first = fake();
    let hub = spawn_local(&dir, "cloudbox", &first, &log);
    let port = hub.port;
    ask(&dir.join("local.sock"), "human");
    wait_until("the question posted", || {
        !first.calls_to("chat.postMessage").is_empty()
    });
    drop(hub);

    let second = fake_on(Arc::clone(&first.dm));
    let _hub = spawn_local_on(&dir, "cloudbox", &second, &log, port);
    let body = json!({"question": "ABCD1234", "answer": "yes", "by": "cli"}).to_string();
    let response = on_socket(
        &dir.join("local.sock"),
        &format!(
            "POST /answer HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(status_of(&response), 200, "{response}");
    wait_until("the post updated", || {
        !second.calls_to("chat.update").is_empty()
    });
    let update: Value = serde_json::from_str(&second.calls_to("chat.update")[0]).unwrap();
    assert_eq!(update["channel"], "D0DM");
    assert_eq!(update["ts"], "1700000000.000100");
    let text = update["blocks"][0]["text"]["text"].as_str().unwrap();
    assert!(
        text.contains("probe?") && text.contains("Answered:* yes"),
        "{text:?}"
    );
    assert!(!update.to_string().contains("\"actions\""), "{update}");
}

/// Saiful's thread reply is the answer, and the message loses its buttons.
#[test]
fn a_thread_reply_answers_the_question_on_the_hub_that_asked() {
    let p = pair("ls-reply");
    asked(&p, &["yes", "no"]);
    let waiter = waiting(&p.asker_dir.join("local.sock"), 10);
    thread::sleep(Duration::from_millis(200));
    p.asker_slack.event(reply_by(SAIFUL, "use hash"));
    let (response, took) = waiter.join().unwrap();
    assert_eq!(status_of(&response), 200, "{response}");
    assert_eq!(body_of(&response), "use hash");
    assert!(took < Duration::from_secs(2), "{took:?}");

    wait_until("mem answer", || !mem_log(&p.asker_dir).is_empty());
    assert_eq!(
        mem_log(&p.asker_dir),
        ["answer --by slack -- ABCD1234 use hash"]
    );
    wait_until("the message marked answered", || {
        !p.asker_slack.calls_to("chat.update").is_empty()
    });
    let update: Value = serde_json::from_str(&p.asker_slack.calls_to("chat.update")[0]).unwrap();
    assert_eq!(update["ts"], "1700000000.000100");
    assert!(
        update["text"]
            .as_str()
            .unwrap()
            .ends_with("Answered: use hash")
    );
    assert!(!update.to_string().contains("\"actions\""), "{update}");
}

#[test]
fn a_thread_reply_on_another_machine_reaches_the_hub_that_asked() {
    let p = pair("ls-reply-fwd");
    asked(&p, &["yes", "no"]);
    let waiter = waiting(&p.asker_dir.join("local.sock"), 10);
    thread::sleep(Duration::from_millis(200));
    p.taker_slack.event(reply_by(SAIFUL, "use hash"));
    let (response, took) = waiter.join().unwrap();
    assert_eq!(status_of(&response), 200, "{response}");
    assert_eq!(body_of(&response), "use hash");
    assert!(took < Duration::from_secs(2), "{took:?}");

    wait_until("mem answer", || !mem_log(&p.asker_dir).is_empty());
    assert_eq!(
        mem_log(&p.asker_dir),
        ["answer --by slack -- ABCD1234 use hash"]
    );
    wait_until("the message marked answered", || {
        !p.taker_slack.calls_to("chat.update").is_empty()
    });
}

/// Only Saiful answers: never someone else, and never the bot's own post.
#[test]
fn a_reply_by_anyone_else_or_by_the_bot_answers_nothing() {
    let p = pair("ls-reply-refuse");
    asked(&p, &["yes", "no"]);
    p.asker_slack.event(reply_by("U0SOMEONE", "use hash"));
    let mut bot = reply_by(SAIFUL, "use hash");
    bot["bot_id"] = json!("B0BOT");
    p.asker_slack.event(bot);
    wait_until("both envelopes acked", || {
        p.asker_slack
            .acks
            .lock()
            .unwrap()
            .iter()
            .filter(|a| a.contains("env-2"))
            .count()
            == 2
    });
    let (response, _) = waiting(&p.asker_dir.join("local.sock"), 1).join().unwrap();
    assert_eq!(status_of(&response), 204, "{response}");
    assert!(p.asker_slack.calls_to("chat.update").is_empty());
    assert!(mem_log(&p.asker_dir).is_empty());
}

/// A photo with no words is evidence on the machine that asked, whichever
/// hub Slack handed it to.
#[test]
fn a_photo_alone_becomes_evidence_on_the_hub_that_asked() {
    let p = pair("ls-photo");
    asked(&p, &["yes", "no"]);
    let url = p.taker_slack.file("photo.png", PHOTO);
    p.taker_slack.event(with_photo(reply_by(SAIFUL, ""), &url));

    wait_until("mem evidence add", || !mem_log(&p.asker_dir).is_empty());
    let log = mem_log(&p.asker_dir);
    assert_eq!(log.len(), 1, "{log:?}");
    // Filed in the question's project: the hub runs from $HOME, where mem
    // could not tell which project is meant.
    assert!(
        log[0].starts_with("--project=walk evidence add --task #ABCD1234 "),
        "{log:?}"
    );
    assert!(
        log[0].ends_with(" --note photo from Slack for #ABCD1234"),
        "{log:?}"
    );
    assert_eq!(
        std::fs::read(p.asker_dir.join("evidence.bin")).unwrap(),
        PHOTO
    );
    let (response, _) = waiting(&p.asker_dir.join("local.sock"), 1).join().unwrap();
    assert_eq!(status_of(&response), 204, "{response}");
}

/// A photo that comes with words is the answer's screenshot, not evidence.
#[test]
fn a_photo_with_words_is_the_answers_screenshot() {
    let p = pair("ls-photo-text");
    asked(&p, &["yes", "no"]);
    let url = p.asker_slack.file("photo.png", PHOTO);
    p.asker_slack
        .event(with_photo(reply_by(SAIFUL, "like this"), &url));

    wait_until("mem answer", || !mem_log(&p.asker_dir).is_empty());
    let log = mem_log(&p.asker_dir);
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(
        log[0].starts_with("answer --by slack --screenshot "),
        "{log:?}"
    );
    assert!(log[0].ends_with(" -- ABCD1234 like this"), "{log:?}");
    assert_eq!(std::fs::read(p.asker_dir.join("shot.bin")).unwrap(), PHOTO);
    assert!(!p.asker_dir.join("evidence.bin").exists());
}

/// A question with no options has no buttons, so its message names it in
/// metadata, and a reply under it still finds it.
#[test]
fn a_question_without_options_carries_metadata_and_is_answered_in_its_thread() {
    let p = pair("ls-no-options");
    let posted: Value = serde_json::from_str(&asked(&p, &[])).unwrap();
    let metadata = &posted["metadata"];
    assert_eq!(metadata["event_type"], "workflow_question");
    assert_eq!(metadata["event_payload"]["q"], "ABCD1234");
    assert!(
        metadata["event_payload"]["m"]
            .as_str()
            .unwrap()
            .starts_with("127.0.0.1:"),
        "{metadata}"
    );

    let waiter = waiting(&p.asker_dir.join("local.sock"), 10);
    thread::sleep(Duration::from_millis(200));
    p.taker_slack.event(reply_by(SAIFUL, "call it hub"));
    let (response, _) = waiter.join().unwrap();
    assert_eq!(status_of(&response), 200, "{response}");
    assert_eq!(body_of(&response), "call it hub");
}

#[test]
fn an_option_is_its_buttons_text_exactly() {
    let p = pair("ls-labels");
    let posted: Value = serde_json::from_str(&asked(&p, &["a b", "yes, all"])).unwrap();
    let buttons = posted["blocks"][1]["elements"].as_array().unwrap();
    let labels: Vec<&str> = buttons
        .iter()
        .map(|b| b["text"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["a b", "yes, all"]);
}

/// A reply made while no hub was connected is read when the asking hub
/// starts again.
#[test]
fn a_reply_made_while_the_hub_was_away_answers_when_it_starts() {
    let dir = TempDir::new("ls-catch-up");
    let log = dir.join("stderr.log");
    let first = fake();
    let hub = spawn_local(&dir, "cloudbox", &first, &log);
    let port = hub.port;
    ask(&dir.join("local.sock"), "human");
    wait_until("the question posted", || {
        !first.calls_to("chat.postMessage").is_empty()
    });
    drop(hub);

    first
        .dm
        .lock()
        .unwrap()
        .messages
        .push(reply_by(SAIFUL, "use hash"));
    let second = fake_on(Arc::clone(&first.dm));
    let _hub = spawn_local_on(&dir, "cloudbox", &second, &log, port);
    let (response, _) = waiting(&dir.join("local.sock"), 10).join().unwrap();
    assert_eq!(status_of(&response), 200, "{response}");
    assert_eq!(body_of(&response), "use hash");
    wait_until("mem answer", || !mem_log(&dir).is_empty());
    assert_eq!(mem_log(&dir), ["answer --by slack -- ABCD1234 use hash"]);
}

/// Slack escapes `&`, `<` and `>` in a message's text; the answer is what
/// Saiful typed.
#[test]
fn a_thread_reply_is_recorded_as_typed_not_as_slack_escapes_it() {
    let p = pair("ls-reply-escaped");
    asked(&p, &["yes", "no"]);
    let waiter = waiting(&p.asker_dir.join("local.sock"), 10);
    thread::sleep(Duration::from_millis(200));
    p.asker_slack
        .event(reply_by(SAIFUL, "use &lt;hash&gt; &amp; keep &amp;lt;"));
    let (response, _) = waiter.join().unwrap();
    assert_eq!(body_of(&response), "use <hash> & keep &lt;");
}

/// A photo posted alone was filed when it came; reading the thread again at
/// a start must not file it twice.
#[test]
fn a_start_reads_only_the_answer_from_a_thread_not_its_photos_again() {
    let dir = TempDir::new("ls-catch-up-photo");
    let log = dir.join("stderr.log");
    let first = fake();
    let hub = spawn_local(&dir, "cloudbox", &first, &log);
    let port = hub.port;
    ask(&dir.join("local.sock"), "human");
    wait_until("the question posted", || {
        !first.calls_to("chat.postMessage").is_empty()
    });
    drop(hub);

    let second = fake_on(Arc::clone(&first.dm));
    let url = second.file("photo.png", PHOTO);
    let mut photo = with_photo(reply_by(SAIFUL, ""), &url);
    photo["ts"] = json!("1700000000.500000");
    first.dm.lock().unwrap().messages.push(photo);
    let _hub = spawn_local_on(&dir, "cloudbox", &second, &log, port);
    thread::sleep(Duration::from_millis(800));
    assert!(mem_log(&dir).is_empty(), "{:?}", mem_log(&dir));
}

/// A real photo is bigger than an ordinary request: through the hub whose
/// Slack connection got it, it still reaches the asking hub whole.
#[test]
fn a_photo_bigger_than_a_request_reaches_the_hub_that_asked() {
    let p = pair("ls-photo-big");
    asked(&p, &["yes", "no"]);
    let big: Vec<u8> = (0..300_000u32).map(|i| (i * 31 % 253) as u8).collect();
    let url = p.taker_slack.file("big.png", &big);
    p.taker_slack.event(with_photo(reply_by(SAIFUL, ""), &url));
    wait_until("mem evidence add", || !mem_log(&p.asker_dir).is_empty());
    assert_eq!(
        std::fs::read(p.asker_dir.join("evidence.bin")).unwrap(),
        big
    );
}

const VOICE: &[u8] = b"ID3\x04\x00\x00\xff\xfb\x90 fake mp3 frames";
const SCRIPT: &str = "কথা one & two.txt";

/// Asks ABCD1234 with `files`, each `(name, bytes)` written in `dir` first,
/// or left off the disk when its bytes are `None`.
fn ask_files(dir: &TempDir, files: &[(&str, Option<&[u8]>)]) {
    let listed: Vec<Value> = files
        .iter()
        .map(|(name, bytes)| {
            let path = dir.join(name);
            if let Some(bytes) = bytes {
                std::fs::write(&path, bytes).unwrap();
            }
            json!({"path": path, "name": name, "size": bytes.map_or(7, <[u8]>::len)})
        })
        .collect();
    ask_body(
        &dir.join("local.sock"),
        json!({
            "id": "ABCD1234",
            "project": "walk",
            "text": "review the voice",
            "options": ["approve", "changes"],
            "audience": "human",
            "files": listed,
        }),
    );
}

/// The calls that post the question and send its files, in order.
fn file_calls(slack: &Fake) -> Vec<String> {
    slack
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(path, _)| path.clone())
        .filter(|p| {
            p.contains("chat.postMessage") || p.contains("files.") || p.starts_with("/upload/")
        })
        .collect()
}

/// The thread lines the bot added under the question.
fn thread_lines(slack: &Fake) -> Vec<Value> {
    slack
        .calls_to("chat.postMessage")
        .iter()
        .map(|body| serde_json::from_str::<Value>(body).unwrap())
        .filter(|m| m.get("thread_ts").is_some())
        .collect()
}

/// A question's files go up in its thread, in order, each with its name
/// intact and its exact bytes.
#[test]
fn a_questions_files_go_up_in_its_thread_in_order() {
    let dir = TempDir::new("ls-files");
    let log = dir.join("stderr.log");
    let slack = fake();
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    let script = "one & two\nকথা\n".as_bytes();
    ask_files(&dir, &[("voice.mp3", Some(VOICE)), (SCRIPT, Some(script))]);
    wait_until("both files shared", || {
        slack.calls_to("files.completeUploadExternal").len() == 2
    });

    assert_eq!(
        file_calls(&slack),
        [
            "/api/chat.postMessage",
            "/api/files.getUploadURLExternal",
            "/upload/F1",
            "/api/files.completeUploadExternal",
            "/api/files.getUploadURLExternal",
            "/upload/F2",
            "/api/files.completeUploadExternal",
        ]
    );
    let asked: Vec<(String, String)> = slack
        .calls_to("files.getUploadURLExternal")
        .iter()
        .map(|body| {
            let args = form(body);
            (args["filename"].clone(), args["length"].clone())
        })
        .collect();
    assert_eq!(
        asked,
        [
            ("voice.mp3".to_string(), VOICE.len().to_string()),
            (SCRIPT.to_string(), script.len().to_string()),
        ]
    );
    let dm = slack.dm.lock().unwrap();
    let sent: Vec<(&str, usize, &str, &[u8])> = dm
        .uploads
        .iter()
        .map(|u| {
            (
                u.path.as_str(),
                u.length,
                u.auth.as_str(),
                u.bytes.as_slice(),
            )
        })
        .collect();
    assert_eq!(
        sent,
        [
            ("/upload/F1", VOICE.len(), "", VOICE),
            ("/upload/F2", script.len(), "", script),
        ]
    );
    let completed: Vec<(String, String, Value)> = slack
        .calls_to("files.completeUploadExternal")
        .iter()
        .map(|body| {
            let args = form(body);
            (
                args["channel_id"].clone(),
                args["thread_ts"].clone(),
                serde_json::from_str(&args["files"]).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        completed,
        [
            (
                "D0DM".to_string(),
                "1700000000.000100".to_string(),
                json!([{"id": "F1", "title": "voice.mp3"}])
            ),
            (
                "D0DM".to_string(),
                "1700000000.000100".to_string(),
                json!([{"id": "F2", "title": SCRIPT}])
            ),
        ]
    );
}

/// Without files:write, the thread says so, and the buttons still answer.
#[test]
fn a_file_slack_refuses_is_named_in_the_thread_and_the_buttons_still_answer() {
    let dir = TempDir::new("ls-files-scope");
    let log = dir.join("stderr.log");
    let slack = fake();
    slack.refuse_upload.store(true, Ordering::SeqCst);
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    ask_files(&dir, &[("voice.mp3", Some(VOICE))]);
    wait_until("the thread line", || !thread_lines(&slack).is_empty());
    let lines = thread_lines(&slack);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["channel"], "D0DM");
    assert_eq!(lines[0]["thread_ts"], "1700000000.000100");
    assert_eq!(
        lines[0]["text"],
        "voice.mp3 could not be sent: missing_scope (add files:write to the Slack app)"
    );
    let logged = std::fs::read_to_string(&log).unwrap();
    let said: Vec<&str> = logged
        .lines()
        .filter(|l| l.contains("voice.mp3 could not be sent"))
        .collect();
    assert_eq!(said.len(), 1, "{logged}");
    assert!(said[0].contains("#ABCD1234"), "{logged}");

    let posted = slack.calls_to("chat.postMessage")[0].clone();
    slack.tap(SAIFUL, &button_value(&posted, "approve"));
    wait_until("the message marked answered", || {
        !slack.calls_to("chat.update").is_empty()
    });
    let update: Value = serde_json::from_str(&slack.calls_to("chat.update")[0]).unwrap();
    assert_eq!(update["ts"], "1700000000.000100");
    assert!(
        update["text"]
            .as_str()
            .unwrap()
            .ends_with("Answered: approve")
    );
}

/// A file gone from disk by the post is named in the thread; the next one
/// still goes up.
#[test]
fn a_file_gone_from_disk_is_named_and_the_next_still_goes_up() {
    let dir = TempDir::new("ls-files-gone");
    let log = dir.join("stderr.log");
    let slack = fake();
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    ask_files(&dir, &[("gone.mp3", None), (SCRIPT, Some(b"the script"))]);
    wait_until("the script shared", || {
        !slack.calls_to("files.completeUploadExternal").is_empty()
    });
    let lines = thread_lines(&slack);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let text = lines[0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("gone.mp3 could not be sent: ") && text.contains("No such file"),
        "{text}"
    );
    let asked = slack.calls_to("files.getUploadURLExternal");
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(form(&asked[0])["filename"], SCRIPT);
    assert_eq!(slack.dm.lock().unwrap().uploads[0].bytes, b"the script");
}

/// Ringing a posted question again keeps its message, so its files are not
/// sent twice.
#[test]
fn a_re_ring_of_a_posted_question_sends_its_files_no_more() {
    let dir = TempDir::new("ls-files-reroute");
    let log = dir.join("stderr.log");
    let slack = fake();
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    ask_files(&dir, &[("voice.mp3", Some(VOICE))]);
    wait_until("the file shared", || {
        !slack.calls_to("files.completeUploadExternal").is_empty()
    });
    // A route to a device the tailnet does not list rings Phone again.
    let body = r#"{"route":"device","machine":"elsewhere"}"#;
    let response = on_socket(
        &dir.join("local.sock"),
        &format!(
            "POST /route HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert_eq!(status_of(&response), 200, "{response}");
    wait_until("the re-ring", || {
        std::fs::read_to_string(&log).is_ok_and(|l| l.contains("#ABCD1234 not taken by elsewhere"))
    });
    thread::sleep(Duration::from_millis(300));
    assert_eq!(slack.calls_to("chat.postMessage").len(), 1);
    assert_eq!(slack.calls_to("files.getUploadURLExternal").len(), 1);
    assert_eq!(slack.dm.lock().unwrap().uploads.len(), 1);
}

/// The bot's own file in the thread is no answer; Saiful's words after it
/// are.
#[test]
fn the_bots_file_in_the_thread_answers_nothing_and_saifuls_reply_does() {
    let dir = TempDir::new("ls-files-reply");
    let log = dir.join("stderr.log");
    let slack = fake();
    let _hub = spawn_local(&dir, "cloudbox", &slack, &log);
    ask(&dir.join("local.sock"), "human");
    wait_until("the question posted", || {
        !slack.calls_to("chat.postMessage").is_empty()
    });
    // Slack shares an uploaded file as the bot's user, with no bot_id.
    let url = slack.file("cover.png", PHOTO);
    let mut shared = with_photo(reply_by("U0BOT", ""), &url);
    shared["ts"] = json!("1700000000.500000");
    slack.event(shared);
    wait_until("the share acked", || {
        slack
            .acks
            .lock()
            .unwrap()
            .iter()
            .any(|a| a.contains("env-2"))
    });
    let (response, _) = waiting(&dir.join("local.sock"), 1).join().unwrap();
    assert_eq!(status_of(&response), 204, "{response}");
    assert!(mem_log(&dir).is_empty(), "{:?}", mem_log(&dir));

    let waiter = waiting(&dir.join("local.sock"), 10);
    thread::sleep(Duration::from_millis(200));
    slack.event(reply_by(SAIFUL, "use hash"));
    let (response, _) = waiter.join().unwrap();
    assert_eq!(status_of(&response), 200, "{response}");
    assert_eq!(body_of(&response), "use hash");
    wait_until("mem answer", || !mem_log(&dir).is_empty());
    assert_eq!(mem_log(&dir), ["answer --by slack -- ABCD1234 use hash"]);
}

/// A hub that runs walk01, stalled: its mem lists walk01 with this
/// machine (`mini`) as runner, its amx lists the session stopped, and its
/// systemd-run records each call to `ran`. It posts the stall itself.
fn spawn_runner(dir: &TempDir, slack: &Fake, log: &Path) -> Hub {
    spawn_runner_with(
        dir,
        slack,
        log,
        "walk01-w2",
        r#"[{"id":"walk01-w2","state":"stopped","ended":9,"created":5}]"#,
    )
}

/// `spawn_runner` with the runner's amx id and what amx lists.
fn spawn_runner_with(dir: &TempDir, slack: &Fake, log: &Path, runner: &str, amx: &str) -> Hub {
    let project = json!({
        "name": "walk01", "checkouts": ["/x"], "roadmap_status": "approved",
        "milestone": "w2", "milestones_done": 1, "milestones_total": 3,
        "runner": {"machine": "mini", "id": runner, "milestone": null,
                   "since": "2026-10-16T00:00:00Z"}});
    spawn_runner_of(dir, slack, log, project, amx)
}

/// `spawn_runner` of `project`, its row as mem lists it.
fn spawn_runner_of(dir: &TempDir, slack: &Fake, log: &Path, project: Value, amx: &str) -> Hub {
    let bin = dir.join("bin");
    std::fs::write(
        dir.join("projects.json"),
        json!({ "projects": [project] }).to_string(),
    )
    .unwrap();
    std::fs::write(dir.join("amx.json"), amx).unwrap();
    std::fs::write(dir.join("handoff.json"), r#"{"body":"Next: w2."}"#).unwrap();
    common::fixture_mem(
        &bin,
        &format!(
            "case \"$*\" in\n\
             *questions*) echo '{{\"questions\":[]}}' ;;\n\
             'projects --json') cat '{d}/projects.json' ;;\n\
             handoff*) cat '{d}/handoff.json' 2>/dev/null || {{ echo 'mem: no handoff recorded for this project' >&2; exit 1; }} ;;\n\
             esac",
            d = dir.path().display()
        ),
    );
    common::fixture_bin(
        &bin,
        "amx",
        &format!("cat '{}/amx.json'", dir.path().display()),
    );
    common::fixture_bin(
        &bin,
        "systemd-run",
        &format!("echo \"$*\" >> '{}/ran'", dir.path().display()),
    );
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("config/qshell")).unwrap();
    std::fs::write(home.join("config/qshell/machine"), "mac-mini").unwrap();
    let socket = dir.join("local.sock");
    Hub::spawn_with_stderr(
        &home,
        &[&bin],
        &["local", "--port", "0"],
        &[
            ("HUB_PEER_TOKEN", TOKEN),
            ("HUB_LOCAL_SOCKET", socket.to_str().unwrap()),
            ("HUB_HOST", "127.0.0.1"),
            ("WORKFLOW_MACHINE", "mini"),
            ("HUB_STALL_CHECK_MS", "100"),
            ("HUB_STALL_AFTER_MS", "200"),
            ("SLACK_BOT_TOKEN", BOT),
            ("SLACK_APP_TOKEN", APP),
            ("SLACK_USER_ID", SAIFUL),
            ("SLACK_API_URL", &slack.api),
        ],
        std::fs::File::create(log).unwrap(),
    )
}

fn ran(dir: &TempDir) -> Vec<String> {
    std::fs::read_to_string(dir.join("ran"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// The Resume button's value on the stall the runner posted.
fn resume_value(slack: &Fake) -> String {
    wait_until("the stall posted", || {
        slack
            .calls_to("chat.postMessage")
            .iter()
            .any(|p| p.contains("stalled on mini"))
    });
    let posted = slack
        .calls_to("chat.postMessage")
        .into_iter()
        .find(|p| p.contains("stalled on mini"))
        .unwrap();
    let message: Value = serde_json::from_str(&posted).unwrap();
    message["blocks"][1]["elements"][0]["value"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_resume_tap_on_another_machine_starts_the_run_on_its_runner_once() {
    let runner_dir = TempDir::new("ls-resume-runner");
    let taker_dir = TempDir::new("ls-resume-taker");
    let runner_slack = fake();
    let taker_slack = fake_on(Arc::clone(&runner_slack.dm));
    let _runner = spawn_runner(&runner_dir, &runner_slack, &runner_dir.join("err.log"));
    let _taker = spawn_local(&taker_dir, "nuc", &taker_slack, &taker_dir.join("err.log"));
    let value = resume_value(&runner_slack);
    let carried: Value = serde_json::from_str(&value).unwrap();
    assert_eq!(carried["k"], "resume");
    assert_eq!(carried["m"], "mini");
    assert_eq!(carried["p"], "walk01");
    assert!(
        carried["h"].as_str().unwrap().starts_with("127.0.0.1:"),
        "the button names the runner's hub: {value}"
    );

    // Slack hands the tap to the nuc's connection.
    let at = Instant::now();
    taker_slack.tap(SAIFUL, &value);
    wait_until("the start", || !ran(&runner_dir).is_empty());
    assert!(at.elapsed() < Duration::from_secs(5), "{:?}", at.elapsed());
    assert_eq!(
        ran(&runner_dir),
        ["--user --scope --quiet workflow go walk01"]
    );
    wait_until("the stall message updated", || {
        taker_slack
            .calls_to("chat.update")
            .iter()
            .any(|u| u.contains("resumed on mini"))
    });
    let update: Value = serde_json::from_str(&taker_slack.calls_to("chat.update")[0]).unwrap();
    assert!(update["blocks"][1].is_null(), "no button is left: {update}");

    // A second tap on the same button starts nothing more.
    taker_slack.tap(SAIFUL, &value);
    thread::sleep(Duration::from_millis(800));
    assert_eq!(ran(&runner_dir).len(), 1, "{:?}", ran(&runner_dir));
}

#[test]
fn a_resume_tap_on_the_runners_own_connection_starts_it_there() {
    let dir = TempDir::new("ls-resume-own");
    let slack = fake();
    let _runner = spawn_runner(&dir, &slack, &dir.join("err.log"));
    let value = resume_value(&slack);
    slack.tap(SAIFUL, &value);
    wait_until("the start", || !ran(&dir).is_empty());
    assert_eq!(ran(&dir), ["--user --scope --quiet workflow go walk01"]);
}

/// The milestone that stalled starts again, from either machine's Slack
/// connection, and not whichever other one is ready.
#[test]
fn a_resume_tap_on_a_parallel_milestones_stall_starts_that_milestone() {
    let runner_dir = TempDir::new("ls-resume-par");
    let taker_dir = TempDir::new("ls-resume-par-taker");
    let runner_slack = fake();
    let taker_slack = fake_on(Arc::clone(&runner_slack.dm));
    let run = |slug: &str| {
        json!({"machine": "mini", "id": format!("walk01-{slug}"), "milestone": slug,
               "since": "2026-12-20T00:00:00Z", "landed": false, "handoff": null})
    };
    let project = json!({
        "name": "walk01", "checkouts": ["/x"], "roadmap_status": "approved",
        "milestone": "m55-b", "milestones_done": 1, "milestones_total": 4,
        "parallel": true, "runner": null, "runners": [run("m55-b"), run("m56-a")]});
    let _runner = spawn_runner_of(
        &runner_dir,
        &runner_slack,
        &runner_dir.join("err.log"),
        project,
        r#"[{"id":"walk01-m55-b","state":"working","ended":0,"created":5},
            {"id":"walk01-m56-a","state":"stopped","ended":9,"created":5}]"#,
    );
    let _taker = spawn_local(&taker_dir, "nuc", &taker_slack, &taker_dir.join("err.log"));
    let value = resume_value(&runner_slack);
    taker_slack.tap(SAIFUL, &value);
    wait_until("the start", || !ran(&runner_dir).is_empty());
    assert_eq!(
        ran(&runner_dir),
        ["--user --scope --quiet workflow go walk01 --milestone m56-a --beside"]
    );
    wait_until("the stall message updated", || {
        taker_slack
            .calls_to("chat.update")
            .iter()
            .any(|u| u.contains("walk01: m56-a resumed on mini"))
    });
}

/// An older hub passes a tap on without the milestone it does not know: the
/// one that stalled starts again all the same, not the next ready one.
#[test]
fn a_resume_without_its_milestone_still_starts_the_one_that_stalled() {
    let dir = TempDir::new("ls-resume-par-old");
    let slack = fake();
    let project = json!({
        "name": "walk01", "checkouts": ["/x"], "roadmap_status": "approved",
        "milestone": "m55-b", "milestones_done": 1, "milestones_total": 4,
        "parallel": true, "runner": null,
        "runners": [{"machine": "mini", "id": "walk01-m56-a", "milestone": "m56-a",
                     "since": "2026-12-20T00:00:00Z", "landed": false, "handoff": null}]});
    let runner = spawn_runner_of(
        &dir,
        &slack,
        &dir.join("err.log"),
        project,
        r#"[{"id":"walk01-m56-a","state":"stopped","ended":9,"created":5}]"#,
    );
    let body = br#"{"project":"walk01"}"#;
    let (status, _) =
        hub::local::request(&runner.origin()[7..], "POST", "/resume", TOKEN, body).unwrap();
    assert_eq!(status, 200);
    assert_eq!(
        ran(&dir),
        ["--user --scope --quiet workflow go walk01 --milestone m56-a --beside"]
    );
}

#[test]
fn a_resume_tap_by_anyone_but_saiful_starts_nothing() {
    let dir = TempDir::new("ls-resume-refuse");
    let slack = fake();
    let _runner = spawn_runner(&dir, &slack, &dir.join("err.log"));
    let value = resume_value(&slack);
    slack.tap("U0SOMEONE", &value);
    thread::sleep(Duration::from_millis(800));
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
}

#[test]
fn a_forged_resume_on_the_peer_port_needs_the_token_and_a_stalled_run_here() {
    let dir = TempDir::new("ls-resume-forge");
    let slack = fake();
    let runner = spawn_runner(&dir, &slack, &dir.join("err.log"));
    let body = r#"{"project":"walk01"}"#;
    let (status, _) = hub::local::request(
        &runner.origin()[7..],
        "POST",
        "/resume",
        "wrong",
        body.as_bytes(),
    )
    .unwrap();
    assert_eq!(status, 401);
    let (status, _) = hub::local::request(
        &runner.origin()[7..],
        "POST",
        "/resume",
        TOKEN,
        br#"{"project":"walk09"}"#,
    )
    .unwrap();
    assert_eq!(status, 404, "not a run of this machine");
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
}

/// The usual stall after a landing: the runner is the last milestone's
/// orchestrator, idle in amx, and no successor started. The bell and the
/// tap read it alike, so the tap starts the next one.
#[test]
fn a_resume_tap_starts_a_stall_whose_runner_finished_an_earlier_milestone() {
    let dir = TempDir::new("ls-resume-landed");
    let slack = fake();
    let _runner = spawn_runner_with(
        &dir,
        &slack,
        &dir.join("err.log"),
        "walk01-w1",
        r#"[{"id":"walk01-w1","state":"idle","ended":0,"created":5}]"#,
    );
    let value = resume_value(&slack);
    slack.tap(SAIFUL, &value);
    wait_until("the start", || !ran(&dir).is_empty());
    assert_eq!(ran(&dir), ["--user --scope --quiet workflow go walk01"]);
}

/// A stall's old button tapped after the run went on and parked on a
/// question starts nothing beside the parked session.
#[test]
fn a_resume_tap_on_a_run_that_has_parked_since_starts_nothing() {
    let dir = TempDir::new("ls-resume-parked");
    let slack = fake();
    let _runner = spawn_runner(&dir, &slack, &dir.join("err.log"));
    let value = resume_value(&slack);
    std::fs::write(
        dir.join("handoff.json"),
        r#"{"body":"parked: waiting on #Q1"}"#,
    )
    .unwrap();
    slack.tap(SAIFUL, &value);
    wait_until("the stall message updated", || {
        slack
            .calls_to("chat.update")
            .iter()
            .any(|u| u.contains("walk01"))
    });
    assert!(ran(&dir).is_empty(), "{:?}", ran(&dir));
}

/// mem answers a project that never wrote a handoff with an error; the
/// bell rings such a stall, and the tap starts it just the same.
#[test]
fn a_resume_tap_starts_a_stall_with_no_handoff_at_all() {
    let dir = TempDir::new("ls-resume-nohandoff");
    let slack = fake();
    let _runner = spawn_runner(&dir, &slack, &dir.join("err.log"));
    std::fs::remove_file(dir.join("handoff.json")).unwrap();
    let value = resume_value(&slack);
    slack.tap(SAIFUL, &value);
    wait_until("the start", || !ran(&dir).is_empty());
    assert_eq!(ran(&dir), ["--user --scope --quiet workflow go walk01"]);
}

/// A cloud thread that parked has stopped its VM, whose hub asked the
/// question: a tap on it cannot reach that hub, so it goes to the store
/// from here, where the next thread reads it, and the post shows it answered.
#[test]
fn a_tap_on_a_gone_cloud_vms_question_is_written_to_the_store() {
    let dir = TempDir::new("ls-gone-cloud");
    let slack = fake();
    let log = dir.join("stderr.log");
    let _hub = spawn_local(&dir, "mini", &slack, &log);
    thread::sleep(Duration::from_millis(300));
    let value = json!({"q": "ABCD1234", "o": "0", "m": "cloud-vm.gone.invalid"}).to_string();
    slack.tap(SAIFUL, &value);
    wait_until("the answer written to the store", || {
        mem_log(&dir)
            .iter()
            .any(|l| l == "answer --by slack -- ABCD1234 0")
    });
    wait_until("the message marked answered", || {
        !slack.calls_to("chat.update").is_empty()
    });
}

/// A device that asked and is away keeps its question: its own hub records
/// the answer when the tap reaches it, and two would answer once it did.
#[test]
fn a_tap_on_an_away_devices_question_is_not_written_here() {
    let dir = TempDir::new("ls-gone-device");
    let slack = fake();
    let log = dir.join("stderr.log");
    let _hub = spawn_local(&dir, "mini", &slack, &log);
    thread::sleep(Duration::from_millis(300));
    let value = json!({"q": "ABCD1234", "o": "0", "m": "nuc.gone.invalid"}).to_string();
    slack.tap(SAIFUL, &value);
    wait_until("the tap logged as not delivered", || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .contains("did not reach nuc.gone.invalid")
    });
    assert!(
        !mem_log(&dir).iter().any(|l| l.starts_with("answer")),
        "{:?}",
        mem_log(&dir)
    );
}

/// The same for an answer typed in the question's Slack thread.
#[test]
fn a_thread_reply_to_a_gone_cloud_vms_question_is_written_to_the_store() {
    let dir = TempDir::new("ls-gone-cloud-reply");
    let slack = fake();
    slack.dm.lock().unwrap().messages.push(json!({
        "text": "w11-first: what should --first print for an empty file?",
        "metadata": {
            "event_type": "workflow_question",
            "event_payload": {"q": "ABCD1234", "m": "cloud-vm.gone.invalid"},
        },
        "ts": "1700000000.000100",
    }));
    let log = dir.join("stderr.log");
    let _hub = spawn_local(&dir, "mini", &slack, &log);
    thread::sleep(Duration::from_millis(300));
    slack.event(reply_by(SAIFUL, "zero"));
    wait_until("the answer written to the store", || {
        mem_log(&dir)
            .iter()
            .any(|l| l == "answer --by slack -- ABCD1234 zero")
    });
    wait_until("the message marked answered", || {
        !slack.calls_to("chat.update").is_empty()
    });
}

/// A hub with no Slack bot token cannot post a question that rings Phone,
/// and says so: a cloud thread's question that never reached the phone left
/// no word in its hub's log.
#[test]
fn a_hub_with_no_slack_token_says_it_cannot_post() {
    let dir = TempDir::new("slack-none");
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let socket = dir.join("local.sock");
    let log = dir.join("hub.log");
    let _hub = Hub::spawn_with_stderr(
        &home,
        &[],
        &["local", "--port", "0"],
        &[
            ("HUB_PEER_TOKEN", TOKEN),
            ("HUB_LOCAL_SOCKET", socket.to_str().unwrap()),
        ],
        std::fs::File::create(&log).unwrap(),
    );
    common::wait_for("the socket", Duration::from_secs(5), || socket.exists());
    ask(&socket, "saiful");
    common::wait_for("the log line", Duration::from_secs(5), || {
        std::fs::read_to_string(&log).unwrap_or_default().contains(
            "#ABCD1234 not posted to Slack: this hub has no SLACK_BOT_TOKEN and SLACK_USER_ID",
        )
    });
}
