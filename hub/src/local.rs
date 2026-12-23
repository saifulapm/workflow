//! The local hub: `hub local`, one per machine and one per cloud session.
//!
//! Local hubs reach each other on one TCP port over the tailnet, and every
//! request there carries the peer token. mem reaches its own
//! machine's local hub on a unix socket instead, so the token never reaches
//! mem. A cloud VM's userspace Tailscale hands tailnet connections in from
//! 127.0.0.1, so the address a request came from proves nothing; the token
//! and the socket's file mode are the only guards.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine as _;

use crate::http::{Request, Response};
use crate::localdevice::{Chosen, LocalDevice};
use crate::localroute::{Kind, LocalRoute, Stamped};
use crate::open::{Known, Open};
use crate::share::Store;
use crate::slack::{Attached, Posted, Question, Slack, Tap};

/// The port local hubs talk to each other on. The hub web keeps 8787.
pub const PORT: u16 = 8789;

/// How long a peer may take to answer.
const PEER_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest a wait is held open; mem asks again.
const MAX_HOLD: Duration = Duration::from_secs(25);

/// The peer tokens, from the environment only: a flag would put them in `ps`.
/// A device holds the device token (`HUB_PEER_TOKEN`) and may hold the cloud
/// token (`HUB_CLOUD_TOKEN`) too; a cloud session holds the cloud token and
/// the device token's sha256 (`HUB_PEER_TOKEN_SHA256`), so an agent there can
/// never send what a device sends.
pub fn token_from_env() -> Result<Tokens> {
    let var = |name| {
        let value = std::env::var(name).unwrap_or_default();
        Some(value.trim().to_string()).filter(|v| !v.is_empty())
    };
    let cloud = var("HUB_CLOUD_TOKEN");
    if let Some(device) = var("HUB_PEER_TOKEN") {
        let _ = HELD.set((Some(device.clone()), cloud.clone()));
        return Ok(Tokens {
            send: device.clone(),
            device: Device::Token(device),
            cloud,
        });
    }
    match (cloud, var("HUB_PEER_TOKEN_SHA256")) {
        (Some(cloud), Some(sha256)) => Ok(Tokens {
            send: cloud.clone(),
            device: Device::Sha256(sha256),
            cloud: Some(cloud),
        }),
        _ => bail!(
            "neither HUB_PEER_TOKEN nor HUB_CLOUD_TOKEN with HUB_PEER_TOKEN_SHA256 is set; \
             the local hub will not take requests it cannot check"
        ),
    }
}

/// The device and cloud tokens a device hub holds, for `request_within`,
/// which must never send the device token to a cloud VM.
static HELD: std::sync::OnceLock<(Option<String>, Option<String>)> = std::sync::OnceLock::new();

/// What a cloud token may ask of a hub: ping, read the route, ring, and tell
/// of a question or its close. Never answer one, choose the route or device.
fn cloud_may(method: &str, path: &str) -> bool {
    matches!(
        (method, path),
        ("GET", "/ping" | "/route") | ("POST", "/ring" | "/question" | "/closed")
    )
}

/// The bearer a peer request carries. A cloud VM (`cloud_vm`, asked only
/// when the device token would go) never gets the device token: anything
/// listening on its peer port would then act as a device. It gets the cloud
/// token for what a cloud token may ask, and nothing otherwise; the store
/// carries the rest.
fn peer_bearer<'a>(
    cloud_vm: impl FnOnce() -> bool,
    method: &str,
    path: &str,
    token: &'a str,
    device: Option<&str>,
    cloud: Option<&'a str>,
) -> Option<&'a str> {
    if device != Some(token) || !cloud_vm() {
        return Some(token);
    }
    cloud.filter(|_| cloud_may(method, path))
}

/// A request a device hub does not send to a cloud VM.
#[derive(Debug)]
struct NotForCloud;

impl std::fmt::Display for NotForCloud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not sent to a cloud VM with the device token")
    }
}

impl std::error::Error for NotForCloud {}

/// The tokens this hub sends and takes on the peer port.
pub struct Tokens {
    send: String,
    device: Device,
    cloud: Option<String>,
}

/// How a device's bearer is known: by the token itself, or, in a cloud
/// session, only by its sha256.
enum Device {
    Token(String),
    Sha256(String),
}

impl Tokens {
    /// The token this hub's own peer requests carry.
    pub fn send(&self) -> &str {
        &self.send
    }

    /// Whether this hub runs without the device token, as a cloud session.
    pub fn cloud(&self) -> bool {
        matches!(self.device, Device::Sha256(_))
    }

    fn is_device(&self, request: &Request) -> bool {
        let Some(given) = bearer(request) else {
            return false;
        };
        match &self.device {
            Device::Token(token) => same(given, token),
            Device::Sha256(hex) => {
                use sha2::Digest as _;
                let digest = sha2::Sha256::digest(given.as_bytes());
                let given: String = digest.iter().map(|b| format!("{b:02x}")).collect();
                same(&given, hex)
            }
        }
    }

    fn is_cloud(&self, request: &Request) -> bool {
        match (bearer(request), &self.cloud) {
            (Some(given), Some(cloud)) => same(given, cloud),
            _ => false,
        }
    }
}

/// The name other local hubs reach this one by: `HUB_HOST`, else this
/// machine's tailnet name, else its machine name, with the port when it is not
/// the usual one. A Slack button carries it, so a tap finds its way back.
pub fn host(machine: &str, port: u16) -> String {
    let name = std::env::var("HUB_HOST")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .or_else(crate::tailnet_name)
        .unwrap_or_else(|| machine.to_string());
    if port == PORT {
        name
    } else {
        format!("{name}:{port}")
    }
}

/// `HUB_LOCAL_SOCKET`, else `hub/local.sock` under the state directory. mem
/// works out the same path; a test that moves the state directory can never
/// reach the real local hub, and so never posts to Slack.
pub fn socket_path() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("HUB_LOCAL_SOCKET").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    Ok(crate::config::state_home()?.join("hub/local.sock"))
}

pub struct Local {
    machine: String,
    /// What `host` gives: the name peers and Slack buttons use.
    host: String,
    /// What this hub's peer requests carry.
    token: String,
    tokens: Tokens,
    slack: Option<Arc<Slack>>,
    /// Whether this machine's mem writes its own store; a cloud session's
    /// runs on the mem server, which refuses an answer.
    records: bool,
    /// The questions asked on this machine, by short id.
    asked: Mutex<HashMap<String, Asked>>,
    /// Every open question this hub knows, asked here or on a peer.
    known: Arc<Known>,
    /// The Slack message (channel, ts) of each question this hub posted, so
    /// an answer from anywhere takes its buttons away.
    posted: Arc<Mutex<HashMap<String, (String, String)>>>,
    /// Where this machine's person questions ring.
    route_now: LocalRoute,
    /// Where a cloud thread's device calls go.
    device_now: LocalDevice,
    /// Answers by question short id, kept for a wait that comes later.
    answers: Arc<Mutex<HashMap<String, String>>>,
    answered: Condvar,
    /// Bumped, under the answers lock, when the store may have gained an
    /// answer some other way; a wait then ends early so mem looks again.
    nudged: AtomicU64,
    /// Set by mem's `POST /share/kick`, taken by the sharing thread.
    kick: Arc<AtomicBool>,
    /// The store, while sharing is on; mem's file fetches go there.
    store: Option<Store>,
    /// The device tunnel's Access app, with HUB_DEVICE_ACCESS_AUD and
    /// HUB_DEVICE_ACCESS_TEAM set: its token opens `POST /device` alone.
    device_access: Option<crate::access::Access>,
}

impl Local {
    pub fn new(machine: String, host: String, tokens: Tokens, slack: Option<Arc<Slack>>) -> Local {
        let remote = std::env::var_os("MEM_REMOTE").is_some_and(|v| !v.is_empty());
        Local {
            machine,
            known: Arc::new(Known::load(host.clone())),
            posted: Arc::new(Mutex::new(HashMap::new())),
            route_now: LocalRoute::load(host.clone()),
            device_now: LocalDevice::load(),
            host,
            token: tokens.send.clone(),
            tokens,
            slack,
            records: !remote,
            asked: Mutex::new(HashMap::new()),
            answers: Arc::new(Mutex::new(HashMap::new())),
            answered: Condvar::new(),
            nudged: AtomicU64::new(0),
            kick: Arc::new(AtomicBool::new(false)),
            store: None,
            device_access: match (
                std::env::var("HUB_DEVICE_ACCESS_AUD"),
                std::env::var("HUB_DEVICE_ACCESS_TEAM"),
            ) {
                (Ok(aud), Ok(team)) if !aud.is_empty() && !team.is_empty() => {
                    Some(crate::access::Access::new(&aud, &team))
                }
                _ => None,
            },
        }
    }

    pub fn with_store(mut self, store: Option<Store>) -> Local {
        self.store = store;
        self
    }

    /// What the sharing thread watches for mem's kicks.
    pub fn kick(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.kick)
    }

    /// A request on the peer port.
    pub fn peer(&self, request: &Request) -> Response {
        // A cloud session's device call, through the device tunnel: Access
        // let it in and signed what it saw, and that opens this one path.
        if let Some(access) = &self.device_access
            && let Some(jwt) = request.header("cf-access-jwt-assertion")
            && request.method == "POST"
            && request.path == "/device"
        {
            let now = jiff::Timestamp::now().as_second();
            return match access.check(Some(jwt), now) {
                Ok(()) => self.device(request),
                Err(why) => {
                    eprintln!("hub: local: device call refused: {why}");
                    Response::text(401, "refused by Access")
                }
            };
        }
        if self.tokens.is_device(request) {
            return self.route(request);
        }
        if !self.tokens.is_cloud(request) {
            return Response::text(401, "a peer token is needed");
        }
        // A cloud session's agent holds the cloud token, so it may ring and
        // tell of its own questions but never answer one.
        if cloud_may(&request.method, &request.path) {
            self.route(request)
        } else {
            Response::text(403, "a cloud session may only ask")
        }
    }

    /// A request on mem's socket. Only mem may kick the sharing thread or
    /// fetch a shared file, so the peer port serves neither.
    pub fn mem(&self, request: &Request) -> Response {
        match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/share/kick") => {
                self.kick.store(true, Ordering::SeqCst);
                // mem kicks after every write, an answer written straight
                // to the store among them.
                self.nudge();
                Response::new(204, "text/plain; charset=utf-8", "")
            }
            ("POST", "/answer") => self.answer_from_mem(request),
            // Asked only here, by mem: a peer could otherwise register a
            // question under any id, a roadmap review's among them.
            ("POST", "/ask") => match serde_json::from_slice::<Asked>(&request.body) {
                Ok(asked) => {
                    let open = Open {
                        id: asked.id.clone(),
                        project: asked.project.clone(),
                        machine: self.host.clone(),
                        text: asked.text.clone(),
                        options: asked.options.clone(),
                        recommend: asked.recommend.clone(),
                        person: asked.audience.as_deref() != Some("orchestrator"),
                        ring: None,
                    };
                    self.known.add(open.clone());
                    tell_peers(
                        &self.host,
                        &self.token,
                        "/question",
                        serde_json::to_vec(&open).unwrap_or_default(),
                        Some((Arc::clone(&self.known), open.id.clone())),
                    );
                    self.post(&asked, open);
                    self.asked
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(asked.id.clone(), asked);
                    Response::text(200, "ok")
                }
                Err(e) => Response::text(400, &format!("not a question: {e}")),
            },
            // A route chosen on this machine; a peer's comes stamped.
            ("POST", "/route") => match serde_json::from_slice::<Stamped>(&request.body) {
                Ok(chosen) if chosen.at.is_none() => {
                    let chosen = self.route_now.choose(chosen, &self.host);
                    self.reroute(&chosen);
                    let body = serde_json::to_vec(&chosen).unwrap_or_default();
                    self.tell_peers("/route", body.clone());
                    Response::new(200, "application/json", body)
                }
                Ok(_) => self.route(request),
                Err(e) => Response::text(400, &format!("route to phone or device: {e}")),
            },
            // A device chosen on this machine; a peer's comes stamped.
            // A cloud session's choice would reach every device hub.
            ("POST", "/device/choice") if self.tokens.cloud() => {
                Response::text(403, "a cloud session cannot choose the device")
            }
            ("POST", "/device/choice") => match serde_json::from_slice::<Chosen>(&request.body) {
                Ok(chosen) if chosen.at.is_none() && chosen.is_name() => {
                    let chosen = self.device_now.choose(&chosen.device);
                    let body = serde_json::to_vec(&chosen).unwrap_or_default();
                    self.tell_peers("/device/choice", body.clone());
                    Response::new(200, "application/json", body)
                }
                Ok(chosen) if chosen.at.is_some() => self.route(request),
                Ok(_) => Response::text(400, "a device is a machine name"),
                Err(e) => Response::text(400, &format!("choose a device by its name: {e}")),
            },
            ("GET", "/share/file") => self.file(request),
            // Mem's socket only, as the kick is: a peer could otherwise make
            // this hub ask a third one.
            ("GET", "/run") => self.run(request),
            _ => self.route(request),
        }
    }

    /// Whether an amx run is live on `machine`: `{"state":"live"}`, `dead`,
    /// `offline` when no peer answers to that name, and `unknown` whenever the
    /// machine could not say. Only a listing that lacks the run or shows it
    /// ended says dead, because the caller takes a turn away from a dead run.
    fn run(&self, request: &Request) -> Response {
        let get = |key| request.query.get(key).filter(|v| !v.is_empty());
        let (Some(machine), Some(id)) = (get("machine"), get("id")) else {
            return Response::text(400, "expected machine and id");
        };
        let state = if machine == self.machine {
            run_state(crate::fleet::run_live(id))
        } else if let Some(peer) = self.peer_named(machine) {
            let path = format!("/run/here?id={}", crate::form::encode_component(id));
            match request_within(&peer, "GET", &path, &self.token, b"", PEER_TIMEOUT) {
                Ok((200, body)) => match serde_json::from_str::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|v| v["state"].as_str().map(str::to_string))
                    .as_deref()
                {
                    Some("live") => "live",
                    Some("dead") => "dead",
                    _ => "unknown",
                },
                Ok((status, _)) => {
                    eprintln!("hub: local: {machine} on {peer} answered {status} to /run/here");
                    "unknown"
                }
                Err(e) => {
                    eprintln!("hub: local: /run/here on {machine} at {peer}: {e:#}");
                    "unknown"
                }
            }
        } else {
            "offline"
        };
        Response::new(200, "application/json", format!(r#"{{"state":"{state}"}}"#))
    }

    /// Whether amx here lists the run live, for a peer that asks. 503 when
    /// amx here cannot say.
    fn run_here(&self, request: &Request) -> Response {
        let Some(id) = request.query.get("id").filter(|v| !v.is_empty()) else {
            return Response::text(400, "expected id");
        };
        match crate::fleet::run_live(id) {
            Some(live) => Response::new(
                200,
                "application/json",
                format!(r#"{{"state":"{}"}}"#, run_state(Some(live))),
            ),
            None => Response::text(503, "amx here cannot be read"),
        }
    }

    /// A shared project's evidence or raw file from the store, for mem to
    /// keep in its replica: 404 while sharing is off or when the store has
    /// none, 502 when the store cannot be reached or answers otherwise.
    fn file(&self, request: &Request) -> Response {
        let Some(store) = &self.store else {
            return Response::not_found();
        };
        let Some(path) = request
            .query
            .get("path")
            .filter(|path| crate::share::is_file_path(path))
        else {
            return Response::text(400, "expected projects/<id>/evidence|raw/<name>");
        };
        match store.get_file(path) {
            Ok(Some(bytes)) => Response::new(200, "application/octet-stream", bytes),
            Ok(None) => Response::not_found(),
            Err(e) => {
                eprintln!("hub: local: fetching {path}: {e:#}");
                Response::text(502, "the store could not be reached")
            }
        }
    }

    fn route(&self, request: &Request) -> Response {
        let method = request.method.as_str();
        match (method, request.path.as_str()) {
            ("GET", "/ping") => Response::text(200, &self.machine),
            (_, "/ping") => Response::method_not_allowed("GET"),
            ("POST", "/device") => self.device(request),
            // A call another hub sent on because this one is the chosen device.
            ("POST", "/device/here") => crate::device::serve(&self.machine, request),
            ("GET", "/run/here") => self.run_here(request),
            // The asking hub offers its question to this, the route device.
            ("POST", "/ring") => match serde_json::from_slice::<Open>(&request.body) {
                Ok(open) if !plain_id(&open.id) => Response::text(400, "not a question id"),
                // This hub rings what it asked itself; a ring in its name for
                // a question it never asked is a forgery.
                Ok(open) if self.asks(&open.id) || open.machine == self.host => {
                    Response::text(409, "this hub asked it, and rings it itself")
                }
                Ok(_) if crate::presence::sample().away() => Response::text(409, "away"),
                Ok(open) => {
                    if self.known.take(open, &self.host) {
                        Response::text(200, "taken")
                    } else {
                        Response::text(409, "it rings elsewhere now")
                    }
                }
                Err(e) => Response::text(400, &format!("not a question: {e}")),
            },
            ("POST", "/question") => match serde_json::from_slice::<Open>(&request.body) {
                Ok(open) if !plain_id(&open.id) => Response::text(400, "not a question id"),
                Ok(open) => {
                    // This hub alone speaks for the questions it asked; its
                    // copy is what tells a roadmap review after a restart.
                    let mine = open.machine == self.host || self.asked_here(&open.id).is_some();
                    if !mine {
                        self.known.add(open);
                    }
                    Response::text(200, "ok")
                }
                Err(e) => Response::text(400, &format!("not a question: {e}")),
            },
            ("POST", "/closed") => match serde_json::from_slice::<Closed>(&request.body) {
                // This hub closes its own questions, when they are answered.
                Ok(closed) if self.asks(&closed.question) => Response::text(200, "ok"),
                Ok(closed) => {
                    self.known.close(&closed.question);
                    Response::text(200, "ok")
                }
                Err(e) => Response::text(400, &format!("not a question id: {e}")),
            },
            ("GET", "/route") => Response::new(
                200,
                "application/json",
                serde_json::to_string(&self.route_now.get()).unwrap_or_default(),
            ),
            // A change made on this machine carries no stamp; a peer's does.
            ("POST", "/route") => match serde_json::from_slice::<Stamped>(&request.body) {
                Ok(theirs) if theirs.at.is_some() => {
                    if self.route_now.offer(theirs.clone()) {
                        self.reroute(&theirs);
                    }
                    Response::text(200, "ok")
                }
                Ok(_) => Response::text(400, "a peer's route carries the time it was chosen"),
                Err(e) => Response::text(400, &format!("route to phone or device: {e}")),
            },
            ("GET", "/device/choice") => Response::new(
                200,
                "application/json",
                serde_json::to_string(&self.device_now.get()).unwrap_or_default(),
            ),
            // A change made on this machine carries no stamp; a peer's does.
            ("POST", "/device/choice") => match serde_json::from_slice::<Chosen>(&request.body) {
                Ok(theirs) if theirs.at.is_some() && theirs.is_name() => {
                    self.device_now.offer(theirs);
                    Response::text(200, "ok")
                }
                Ok(theirs) if theirs.at.is_none() => {
                    Response::text(400, "a peer's device carries the time it was chosen")
                }
                Ok(_) => Response::text(400, "a device is a machine name"),
                Err(e) => Response::text(400, &format!("choose a device by its name: {e}")),
            },
            ("GET", "/questions") => {
                Response::new(200, "application/json", self.known.doc().to_string())
            }
            // A photo Saiful posted alone in the thread of a question asked
            // here, from the hub whose Slack connection got it.
            ("POST", "/evidence") => {
                let given =
                    serde_json::from_slice::<serde_json::Value>(&request.body).unwrap_or_default();
                let (Some(id), Some(data)) = (given["question"].as_str(), given["data"].as_str())
                else {
                    return Response::text(400, "expected a question and its photo's data");
                };
                let Ok(photo) = base64::engine::general_purpose::STANDARD.decode(data) else {
                    return Response::text(400, "the photo is not base64");
                };
                let here = self
                    .asked
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(id)
                    || self.asked_here(id).is_some();
                if !here {
                    return Response::not_found();
                }
                self.on_reply(crate::slack::Reply {
                    channel: String::new(),
                    thread_ts: String::new(),
                    question: id.to_string(),
                    machine: self.host.clone(),
                    text: String::new(),
                    photos: vec![photo],
                });
                Response::text(200, "ok")
            }
            // A Resume tap that reached another machine's hub.
            ("POST", "/resume") => {
                let body =
                    serde_json::from_slice::<serde_json::Value>(&request.body).unwrap_or_default();
                let milestone = body["milestone"].as_str();
                match body["project"].as_str() {
                    Some(project)
                        if project_name(project) && milestone.is_none_or(crate::model::is_slug) =>
                    {
                        let status = crate::runs::resume_stalled(project, milestone);
                        Response::text(
                            status,
                            if status == 200 {
                                "started"
                            } else {
                                "not started"
                            },
                        )
                    }
                    _ => Response::text(400, "a resume names its project"),
                }
            }
            ("POST", "/answer") => match serde_json::from_slice::<Answer>(&request.body) {
                // Only the surfaces a hub passes on travel between hubs; an
                // answer claiming any other would be recorded under a name
                // nobody checked.
                Ok(answer) if !TRAVELS.contains(&answer.by.as_str()) => Response::text(
                    400,
                    "only a Slack, popup or terminal answer travels between hubs",
                ),
                Ok(answer) if self.is_review(&answer.question) => {
                    Response::text(403, REVIEW_REFUSAL)
                }
                // Nowhere to keep it: a tap on an old message whose asker
                // forgot it must not read as taken.
                Ok(answer) if !self.asks(&answer.question) => Response::not_found(),
                Ok(answer) => {
                    let shots = match answer.shots().iter().map(|s| s.attachment()).collect() {
                        Ok(shots) => shots,
                        Err(e) => return Response::text(400, &e),
                    };
                    match self.deliver(&answer.question, &answer.answer, &answer.by, shots) {
                        Ok(()) => Response::text(200, "ok"),
                        // The answer that stands, so the tapping hub can show it.
                        Err(standing) => Response::text(409, &standing),
                    }
                }
                Err(e) => Response::text(400, &format!("not an answer: {e}")),
            },
            ("GET", path) if path.starts_with("/wait/") => {
                let id = &path["/wait/".len()..];
                let hold = request
                    .query
                    .get("s")
                    .and_then(|s| s.parse().ok())
                    .map(Duration::from_secs)
                    .unwrap_or(MAX_HOLD)
                    .min(MAX_HOLD);
                match self.wait(id, hold) {
                    Some(answer) => Response::new(200, "text/plain; charset=utf-8", answer),
                    None => Response::new(204, "text/plain; charset=utf-8", ""),
                }
            }
            _ => Response::not_found(),
        }
    }

    /// Whether `question`, asked here, is a roadmap review: answering it
    /// starts work, so it is answered on the hub and never by a tap.
    /// A device call goes to the device Saiful named for its run, else its
    /// project's own device when a device set one, else the chosen device:
    /// served here when that is this
    /// machine, sent on to the peer whose hub answers to its name, and
    /// answered "no device online" otherwise, with the devices that are. The
    /// route plays no part. A peer serves what it is sent without reading its
    /// own choice, so a stale copy there cannot send the call back.
    fn device(&self, request: &Request) -> Response {
        let device = crate::device::run_device(request)
            .or_else(|| crate::device::project_device(request))
            .unwrap_or_else(|| self.device_now.get().device);
        if device == self.machine {
            return crate::device::serve(&self.machine, request);
        }
        // The device that just failed is not online, whatever its ping says.
        let offline = || {
            let online: Vec<String> = self
                .devices_online()
                .into_iter()
                .filter(|name| *name != device)
                .collect();
            crate::device::unserved(request, &device, &online)
        };
        let Some(peer) = self.peer_named(&device) else {
            return offline();
        };
        // The device stops a call at its own timeout; wait a little past it.
        let within = crate::device::timeout() + Duration::from_secs(15);
        match request_within(
            &peer,
            "POST",
            "/device/here",
            &self.token,
            &request.body,
            within,
        ) {
            // A hub from before device calls cannot serve one.
            Ok((404, _)) => {
                eprintln!("hub: local: {device} on {peer} has no device calls; update its hub");
                offline()
            }
            Ok((status, body)) => Response::new(status, "application/json", body),
            Err(e) => {
                eprintln!("hub: local: device call to {device} on {peer}: {e:#}");
                offline()
            }
        }
    }

    /// The online peer whose hub answers `/ping` with `machine`: a peer is
    /// known by its tailnet host, a device by its machine name.
    fn peer_named(&self, machine: &str) -> Option<String> {
        self.device_peers().find(|peer| {
            matches!(
                self.ping(peer),
                Some(name) if name == machine
            )
        })
    }

    /// The devices online now: this machine, when it is one, then each peer
    /// whose hub answers `/ping` with a device's name, in tailnet order.
    fn devices_online(&self) -> Vec<String> {
        let mut online = Vec::new();
        let here = std::iter::once(self.machine.clone());
        for name in here.chain(self.device_peers().filter_map(|peer| self.ping(&peer))) {
            if crate::device::DEVICES.contains(&name.as_str()) && !online.contains(&name) {
                online.push(name);
            }
        }
        online
    }

    /// The tailnet peers that may be a device: not this hub, not a cloud's.
    fn device_peers(&self) -> impl Iterator<Item = String> + '_ {
        crate::tailnet_peers()
            .into_iter()
            .filter(|peer| *peer != self.host && !crate::cloud_peer(peer))
    }

    /// The machine name `peer`'s hub answers `/ping` with.
    fn ping(&self, peer: &str) -> Option<String> {
        match request_within(peer, "GET", "/ping", &self.token, b"", PING_WITHIN) {
            Ok((200, name)) => Some(name.trim().to_string()),
            _ => None,
        }
    }

    fn is_review(&self, question: &str) -> bool {
        if let Some(asked) = self
            .asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(question)
        {
            return asked.is_review();
        }
        self.asked_here(question)
            .is_some_and(|open| is_review(&open.text, &open.options))
    }

    /// Whether this hub asked `question`, now or before a restart.
    fn asks(&self, question: &str) -> bool {
        self.asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(question)
            || self.asked_here(question).is_some()
    }

    /// The open question `question`, when this hub asked it: the copy kept
    /// across a restart, for a question asked before it.
    fn asked_here(&self, question: &str) -> Option<Open> {
        self.known.get(question).filter(|o| o.machine == self.host)
    }

    /// An answer given on this machine (`mem answer`, the popup): kept here
    /// when the question was asked here, else passed to the hub that asked
    /// it. A 404 tells mem to write it to the store itself.
    fn answer_from_mem(&self, asked: &Request) -> Response {
        let given = match serde_json::from_slice::<Given>(&asked.body) {
            Ok(given) if !given.by.trim().is_empty() => given,
            Ok(_) => return Response::text(400, "an answer is signed by its surface"),
            Err(e) => return Response::text(400, &format!("not an answer: {e}")),
        };
        let mut shots = Vec::new();
        for path in given.screenshot.iter().chain(&given.screenshots) {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    shots.push((name, bytes));
                }
                Err(e) => return Response::text(400, &format!("reading {}: {e}", path.display())),
            }
        }
        let here = self
            .asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&given.question)
            || self.asked_here(&given.question).is_some();
        if here {
            if self.is_review(&given.question) {
                return Response::text(403, REVIEW_REFUSAL);
            }
            return match self.deliver(&given.question, &given.answer, &given.by, shots) {
                Ok(()) => Response::text(200, "ok"),
                Err(standing) => Response::text(409, &standing),
            };
        }
        let Some(open) = self.known.get(&given.question) else {
            return Response::not_found();
        };
        if !TRAVELS.contains(&given.by.as_str()) {
            return Response::text(
                403,
                &format!(
                    "#{} was asked on {}; only a slack, popup or cli answer travels \
                     between machines: answer there, or here with --by cli",
                    given.question, open.machine
                ),
            );
        }
        let mut body = serde_json::json!({
            "question": given.question,
            "answer": given.answer,
            "by": given.by,
        });
        if !shots.is_empty() {
            body["screenshots"] = encoded(&shots);
        }
        // The asking machine refuses a body over this, which mem could only
        // report as an unreachable machine.
        if body.to_string().len() > crate::http::MAX_UPLOAD_BODY {
            return Response::text(
                413,
                "the attachments are too large to send to the machine that asked (8 MiB at most)",
            );
        }
        match request(
            &open.machine,
            "POST",
            "/answer",
            &self.token,
            body.to_string().as_bytes(),
        ) {
            Ok((status @ (200 | 403 | 409), text)) => Response::text(status, text.trim()),
            Ok((status, _)) => {
                eprintln!(
                    "hub: local: {} answered {status} to the answer to #{}",
                    open.machine, given.question
                );
                Response::text(502, "the asking machine refused the answer")
            }
            // A cloud VM asked: mem writes the answer to the store, which
            // the thread reads, rather than this hub sending it the device token.
            Err(e) if e.is::<NotForCloud>() => Response::not_found(),
            Err(e) => {
                eprintln!(
                    "hub: local: the answer to #{} did not reach {}: {e:#}",
                    given.question, open.machine
                );
                Response::text(502, "the asking machine could not be reached")
            }
        }
    }

    /// A cloud thread's VM, `cloud-<name>` on the tailnet, is gone once the
    /// thread parks or ends, and one that still runs reads the store as it
    /// waits: an answer that cannot reach it is written to the store from
    /// here, as the hub web writes one, rather than dropped. A device that
    /// asked is left alone, since its own hub records the answer it takes.
    fn record_for_gone_cloud(&self, machine: &str, question: &str, answer: &str, by: &str) -> bool {
        if !self.records || !machine.starts_with("cloud-") {
            return false;
        }
        let written = std::process::Command::new("mem")
            .args(["answer", "--by", by, "--", question, answer])
            .env("MEM_ANSWER_DIRECT", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|out| out.status.success());
        if written {
            eprintln!("hub: local: #{question} answered in the store, since {machine} is gone");
        }
        written
    }

    /// The route this hub holds.
    pub fn route_now(&self) -> Stamped {
        self.route_now.get()
    }

    /// A route from the store, taken only when it is newer than this hub's.
    pub fn offer_route(&self, theirs: Stamped) -> bool {
        let taken = self.route_now.offer(theirs.clone());
        if taken {
            self.reroute(&theirs);
        }
        taken
    }

    /// Ends every wait early, so each mem waiting looks at its store again.
    pub fn nudge(&self) {
        let _answers = self.answers.lock().unwrap_or_else(|e| e.into_inner());
        self.nudged.fetch_add(1, Ordering::SeqCst);
        self.answered.notify_all();
    }

    /// Rings a person's question on its route, on a thread of its own so
    /// mem is not kept waiting. An orchestrator's question never rings, and
    /// a roadmap review stays on the hub.
    fn post(&self, asked: &Asked, open: Open) {
        if !open.person {
            return;
        }
        if asked.is_review() {
            eprintln!(
                "hub: local: #{} not posted to Slack: a roadmap review is answered on the hub",
                open.id
            );
            return;
        }
        let ringer = self.ringer_for(&open, asked.files.clone());
        let route = self.route_now.get();
        std::thread::spawn(move || ringer.ring(&route, open));
    }

    /// `files` come from this hub's own record of the question, never from
    /// `open`, which peers are told and whose machines cannot read them.
    fn ringer_for(&self, open: &Open, files: Vec<Attached>) -> Ringer {
        Ringer {
            files,
            slack: self.slack.clone(),
            known: Arc::clone(&self.known),
            posted: Arc::clone(&self.posted),
            answers: Arc::clone(&self.answers),
            host: self.host.clone(),
            token: self.token.clone(),
            question: Question {
                id: open.id.clone(),
                project: open.project.clone().unwrap_or_default(),
                machine: self.host.clone(),
                text: open.text.clone(),
                options: open.options.clone(),
                recommend: open.recommend.clone(),
            },
        }
    }

    /// A route this hub has just taken moves the person questions it asked
    /// that ring somewhere else: each is rung again on the new route, on a
    /// thread of its own. A question not yet rung, or one that never rings,
    /// is left alone.
    fn reroute(&self, route: &Stamped) {
        let target = match (route.route, &route.machine) {
            (Kind::Device, Some(machine)) => machine.as_str(),
            _ => "phone",
        };
        for open in self.known.asked_by(&self.host) {
            if !open.person || open.ring.as_deref().is_none_or(|ring| ring == target) {
                continue;
            }
            let files = self
                .asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&open.id)
                .map(|asked| asked.files.clone())
                .unwrap_or_default();
            let ringer = self.ringer_for(&open, files);
            let route = route.clone();
            std::thread::spawn(move || ringer.ring(&route, open));
        }
    }

    /// Saiful's tap: the answer goes to the hub that asked, this one or a
    /// peer, and the message loses its buttons once that hub has it.
    pub fn on_tap(&self, tap: Tap) {
        if let Some(resume) = tap.resume.clone() {
            self.on_resume(&tap, &resume);
            return;
        }
        // The answer the message ends up showing: this tap's, or the one
        // that already stood, so a late tap still clears the buttons.
        let shown = if tap.machine == self.host {
            match self.deliver(&tap.question, &tap.answer, "slack", Vec::new()) {
                Ok(()) => Some(tap.answer.clone()),
                Err(standing) => Some(standing),
            }
        } else {
            let body = serde_json::json!({
                "question": tap.question,
                "answer": tap.answer,
                "by": "slack",
            })
            .to_string();
            match request(
                &tap.machine,
                "POST",
                "/answer",
                &self.token,
                body.as_bytes(),
            ) {
                Ok((200, _)) => Some(tap.answer.clone()),
                Ok((409, standing)) => Some(standing.trim().to_string()),
                Ok((status, _)) => {
                    eprintln!(
                        "hub: local: {} answered {status} to the answer to #{}",
                        tap.machine, tap.question
                    );
                    None
                }
                Err(e) => {
                    eprintln!(
                        "hub: local: the answer to #{} did not reach {}: {e:#}",
                        tap.question, tap.machine
                    );
                    self.record_for_gone_cloud(&tap.machine, &tap.question, &tap.answer, "slack")
                        .then(|| tap.answer.clone())
                }
            }
        };
        let Some(shown) = shown else {
            return;
        };
        eprintln!("hub: local: #{} answered from Slack", tap.question);
        if let Some(slack) = &self.slack {
            let (project, text) = self
                .asked
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&tap.question)
                .map(|a| (a.project.clone().unwrap_or_default(), a.text.clone()))
                .unwrap_or_else(|| (String::new(), format!("#{}", tap.question)));
            if let Err(e) = slack.mark_answered(&tap.channel, &tap.ts, &shown, &project, &text) {
                eprintln!("hub: local: #{} not marked answered: {e:#}", tap.question);
            }
        }
    }

    /// Saiful's tap on a stall's Resume: the runner's hub, this one or a
    /// peer, runs the project again, and the message loses its button.
    fn on_resume(&self, tap: &Tap, resume: &crate::slack::Resume) {
        let status = if tap.machine == self.host {
            crate::runs::resume_stalled(&resume.project, resume.milestone.as_deref())
        } else {
            let body = serde_json::json!({
                "project": resume.project,
                "milestone": resume.milestone,
            })
            .to_string();
            match request(
                &tap.machine,
                "POST",
                "/resume",
                &self.token,
                body.as_bytes(),
            ) {
                Ok((status, _)) => status,
                Err(e) => {
                    eprintln!(
                        "hub: local: Resume {} did not reach {}: {e:#}",
                        resume.what(),
                        tap.machine
                    );
                    return;
                }
            }
        };
        let line = match status {
            200 => format!("{} resumed on {}", resume.what(), resume.runner),
            409 => format!("{} needs no Resume on {} now", resume.what(), resume.runner),
            status => {
                eprintln!(
                    "hub: local: {} answered {status} to Resume {}",
                    tap.machine,
                    resume.what()
                );
                return;
            }
        };
        eprintln!("hub: local: {line}");
        if let Some(slack) = &self.slack
            && let Err(e) = slack.replace_with_line(&tap.channel, &tap.ts, &line)
        {
            eprintln!("hub: local: the stall message kept its button: {e:#}");
        }
    }

    /// Saiful's reply in a question's thread, for the hub that asked, this
    /// one or a peer. Words are the answer, with the first photo as its
    /// screenshot, and the message loses its buttons; a photo alone is
    /// evidence on the question.
    pub fn on_reply(&self, reply: crate::slack::Reply) {
        let id = reply.question;
        if reply.text.trim().is_empty() {
            for photo in &reply.photos {
                if reply.machine != self.host {
                    let body = serde_json::json!({
                        "question": id,
                        "data": base64::engine::general_purpose::STANDARD.encode(photo),
                    })
                    .to_string();
                    match request(
                        &reply.machine,
                        "POST",
                        "/evidence",
                        &self.token,
                        body.as_bytes(),
                    ) {
                        Ok((200, _)) => {}
                        Ok((status, _)) => eprintln!(
                            "hub: local: {} answered {status} to a photo for #{id}",
                            reply.machine
                        ),
                        Err(e) => eprintln!(
                            "hub: local: a photo for #{id} did not reach {}: {e:#}",
                            reply.machine
                        ),
                    }
                    continue;
                }
                let Some(file) = save_shot(&id, 0, None, photo) else {
                    continue;
                };
                let task = format!("#{id}");
                // In the question's project: the hub runs from $HOME, where
                // mem could not tell which project is meant.
                let project = self
                    .asked
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&id)
                    .and_then(|a| a.project.clone())
                    .or_else(|| self.asked_here(&id).and_then(|o| o.project));
                let mut command = std::process::Command::new("mem");
                if let Some(project) = &project {
                    command.arg(format!("--project={project}"));
                }
                match command
                    .args(["evidence", "add", "--task", &task])
                    .arg(&file)
                    .args(["--note", &format!("photo from Slack for {task}")])
                    .stdin(std::process::Stdio::null())
                    .output()
                {
                    Ok(out) if out.status.success() => {}
                    Ok(out) => eprintln!(
                        "hub: local: mem evidence add for {task} failed: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                    Err(e) => eprintln!("hub: local: mem evidence add for {task}: {e}"),
                }
                let _ = std::fs::remove_file(file);
            }
            return;
        }
        // Read before the answer closes the question here.
        let (project, text) = self
            .asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .map(|a| (a.project.clone().unwrap_or_default(), a.text.clone()))
            .or_else(|| {
                self.known
                    .get(&id)
                    .map(|o| (o.project.unwrap_or_default(), o.text))
            })
            .unwrap_or_else(|| (String::new(), format!("#{id}")));
        let shots: Vec<Attachment> = reply.photos.into_iter().map(|b| (None, b)).collect();
        let shown = if reply.machine == self.host {
            match self.deliver(&id, &reply.text, "slack", shots) {
                Ok(()) => Some(reply.text.clone()),
                Err(standing) => Some(standing),
            }
        } else {
            let mut body = serde_json::json!({
                "question": id,
                "answer": reply.text,
                "by": "slack",
            });
            if !shots.is_empty() {
                body["screenshots"] = encoded(&shots);
            }
            match request(
                &reply.machine,
                "POST",
                "/answer",
                &self.token,
                body.to_string().as_bytes(),
            ) {
                Ok((200, _)) => Some(reply.text.clone()),
                Ok((409, standing)) => Some(standing.trim().to_string()),
                Ok((status, _)) => {
                    eprintln!(
                        "hub: local: {} answered {status} to the answer to #{id}",
                        reply.machine
                    );
                    None
                }
                Err(e) => {
                    eprintln!(
                        "hub: local: the answer to #{id} did not reach {}: {e:#}",
                        reply.machine
                    );
                    self.record_for_gone_cloud(&reply.machine, &id, &reply.text, "slack")
                        .then(|| reply.text.clone())
                }
            }
        };
        let Some(shown) = shown else {
            return;
        };
        eprintln!("hub: local: #{id} answered in its Slack thread");
        if let Some(slack) = &self.slack
            && let Err(e) =
                slack.mark_answered(&reply.channel, &reply.thread_ts, &shown, &project, &text)
        {
            eprintln!("hub: local: #{id} not marked answered: {e:#}");
        }
    }

    /// Reads what Saiful wrote in the threads of the questions still open
    /// here while no hub was connected: in each thread, the first reply
    /// with words answers. A photo posted alone was filed when it came, so
    /// it is not filed again.
    pub fn catch_up_replies(&self) {
        let Some(slack) = &self.slack else {
            return;
        };
        let replies = slack.replies_in_history(|question, machine| {
            machine == self.host && self.asked_here(question).is_some()
        });
        let replies = match replies {
            Ok(replies) => replies,
            Err(e) => {
                eprintln!("hub: local: reading the Slack DM: {e:#}");
                return;
            }
        };
        let mut answered = std::collections::HashSet::new();
        for reply in replies {
            if reply.text.trim().is_empty() || answered.contains(&reply.question) {
                continue;
            }
            answered.insert(reply.question.clone());
            self.on_reply(reply);
        }
    }

    /// Keeps the answer and wakes every wait on it, then records it in this
    /// machine's store when the question was asked here, signed by the
    /// surface that took it. The first answer stands: when the question
    /// already has one, here or in the store (a terminal, the hub web), nothing
    /// is done and that answer comes back as the error.
    pub fn deliver(
        &self,
        question: &str,
        answer: &str,
        by: &str,
        shots: Vec<Attachment>,
    ) -> Result<(), String> {
        let project = self
            .asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(question)
            .map(|a| a.project.clone())
            .or_else(|| self.asked_here(question).map(|o| o.project));
        let asked_here = project.is_some();
        let mut answers = self.answers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(standing) = answers.get(question).cloned() {
            drop(answers);
            // A second answer comes from a surface that still showed the
            // question, perhaps a peer that missed the close: close it again.
            if asked_here {
                self.closed(question, &standing);
            }
            return Err(standing);
        }
        if self.records
            && let Some(project) = &project
            && let Some(standing) = answered_in_store(project.as_deref(), question)
        {
            answers.insert(question.to_string(), standing.clone());
            self.answered.notify_all();
            drop(answers);
            self.closed(question, &standing);
            return Err(standing);
        }
        answers.insert(question.to_string(), answer.to_string());
        self.answered.notify_all();
        drop(answers);
        if asked_here {
            self.closed(question, answer);
        }
        if self.records && asked_here {
            let mut argv = vec!["answer".to_string(), "--by".into(), by.into()];
            let files: Vec<PathBuf> = shots
                .iter()
                .enumerate()
                .filter_map(|(n, (name, bytes))| save_shot(question, n, name.as_deref(), bytes))
                .collect();
            for file in &files {
                argv.extend(["--screenshot".into(), file.display().to_string()]);
            }
            // `--`, so an option that starts with a dash is not read as a flag.
            argv.extend(["--".into(), question.into(), answer.into()]);
            let question = question.to_string();
            std::thread::spawn(move || {
                // Straight to the store: this hub is where mem's answer
                // would be handed, so handing it here again would loop.
                match std::process::Command::new("mem")
                    .args(&argv)
                    .env("MEM_ANSWER_DIRECT", "1")
                    .stdin(std::process::Stdio::null())
                    .output()
                {
                    Ok(out) if out.status.success() => {}
                    Ok(out) => eprintln!(
                        "hub: local: mem answer {question} failed: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                    Err(e) => eprintln!("hub: local: mem answer {question}: {e}"),
                }
                for file in files {
                    let _ = std::fs::remove_file(file);
                }
            });
        }
        Ok(())
    }

    /// Drops an answered question here and on every peer, so no bar counts
    /// it, and takes the buttons off its Slack message.
    fn closed(&self, question: &str, answer: &str) {
        let open = self.known.get(question);
        // Only a question that rang the phone was posted.
        let rang = open
            .as_ref()
            .is_some_and(|o| o.ring.as_deref() == Some("phone"));
        let (project, text) = open.map_or((String::new(), None), |o| {
            (o.project.unwrap_or_default(), Some(o.text))
        });
        self.known.close(question);
        let body = serde_json::json!({ "question": question }).to_string();
        self.tell_peers("/closed", body.into_bytes());
        let posted = self
            .posted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(question);
        let Some(slack) = self.slack.clone() else {
            return;
        };
        if posted.is_none() && !rang {
            return;
        }
        let text = text.unwrap_or_else(|| format!("#{question}"));
        let (question, answer, host) =
            (question.to_string(), answer.to_string(), self.host.clone());
        std::thread::spawn(move || {
            // A hub that restarted since it posted no longer knows where:
            // the DM's metadata does.
            let posted = match posted {
                Some(posted) => Some(posted),
                None => match slack.find_post(&question, &host) {
                    Ok(found) => found.map(|p| (p.channel, p.ts)),
                    Err(e) => {
                        eprintln!("hub: local: #{question}'s Slack post not found: {e:#}");
                        None
                    }
                },
            };
            if let Some((channel, ts)) = posted
                && let Err(e) = slack.mark_answered(&channel, &ts, &answer, &project, &text)
            {
                eprintln!("hub: local: #{question} not marked answered: {e:#}");
            }
        });
    }

    fn tell_peers(&self, path: &'static str, body: Vec<u8>) {
        tell_peers(&self.host, &self.token, path, body, None);
    }

    /// Asks every peer for its open questions, once at start, so a hub that
    /// was away learns what was asked meanwhile and forgets what was answered.
    pub fn learn_from_peers(&self) {
        self.catch_up(false);
    }

    /// Takes the newest route, the newest device choice and the open
    /// questions from every online peer.
    /// At start a peer's news of every question is taken, for an asker that
    /// is away; in a sweep only the questions each peer asked itself, so a
    /// peer that missed a close cannot pass the question on again. A sweep
    /// says nothing of a peer it cannot reach: the start said it once.
    fn catch_up(&self, sweeping: bool) {
        let say = |line: String| {
            if !sweeping {
                eprintln!("{line}");
            }
        };
        for peer in crate::tailnet_peers() {
            if peer == self.host {
                continue;
            }
            match request(&peer, "GET", "/route", &self.token, b"") {
                Ok((200, body)) => match serde_json::from_str::<Stamped>(&body) {
                    Ok(theirs) => {
                        if self.route_now.offer(theirs.clone()) {
                            self.reroute(&theirs);
                        }
                    }
                    Err(e) => say(format!("hub: local: {peer} sent no route: {e}")),
                },
                Ok((status, _)) => say(format!("hub: local: {peer} answered {status} to /route")),
                Err(e) => {
                    say(format!("hub: local: /route did not reach {peer}: {e:#}"));
                    continue;
                }
            }
            // A cloud VM is never asked: what it says of the device is a
            // thread's word.
            let choice = (!crate::cloud_peer(&peer))
                .then(|| request(&peer, "GET", "/device/choice", &self.token, b""));
            match choice {
                None => {}
                Some(Ok((200, body))) => match serde_json::from_str::<Chosen>(&body) {
                    Ok(theirs) if theirs.is_name() => {
                        self.device_now.offer(theirs);
                    }
                    _ => say(format!("hub: local: {peer} sent no device choice")),
                },
                // A peer from before the device choice has none to give.
                Some(Ok((404, _))) => {}
                Some(Ok((status, _))) => say(format!(
                    "hub: local: {peer} answered {status} to /device/choice"
                )),
                Some(Err(e)) => say(format!(
                    "hub: local: /device/choice did not reach {peer}: {e:#}"
                )),
            }
            match request(&peer, "GET", "/questions", &self.token, b"") {
                Ok((200, body)) => match serde_json::from_str::<Listed>(&body) {
                    Ok(mut listed) => {
                        if sweeping {
                            listed.questions.retain(|o| o.machine == listed.host);
                        }
                        self.known.reconcile(&listed.host, listed.questions);
                    }
                    Err(e) => say(format!("hub: local: {peer} sent no question list: {e}")),
                },
                Ok((status, _)) => {
                    say(format!(
                        "hub: local: {peer} answered {status} to /questions"
                    ));
                }
                // A cloud VM's list is not asked for with the device token;
                // its questions reach this hub when it tells of them.
                Err(e) if e.is::<NotForCloud>() => {}
                Err(e) => say(format!(
                    "hub: local: /questions did not reach {peer}: {e:#}"
                )),
            }
        }
    }

    /// Every `HUB_SWEEP_MS` (30 s), catches up with the peers, then closes
    /// each question asked here that the store already holds an answer for:
    /// one written straight to it, or one from the hub web, which never
    /// passed this hub.
    pub fn sweep(&self) -> ! {
        let every = std::env::var("HUB_SWEEP_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .map_or(Duration::from_secs(30), Duration::from_millis);
        loop {
            std::thread::sleep(every);
            // A machine that slept through questions, listed offline so no
            // asker reached it, catches up here.
            self.catch_up(true);
            if !self.records {
                continue;
            }
            for open in self.known.asked_by(&self.host) {
                let Some(standing) = answered_in_store(open.project.as_deref(), &open.id) else {
                    continue;
                };
                let mut answers = self.answers.lock().unwrap_or_else(|e| e.into_inner());
                answers.entry(open.id.clone()).or_insert(standing.clone());
                self.answered.notify_all();
                drop(answers);
                self.closed(&open.id, &standing);
            }
        }
    }

    /// The answer to `question`, waiting up to `hold` for it.
    fn wait(&self, question: &str, hold: Duration) -> Option<String> {
        let deadline = Instant::now() + hold;
        let mut answers = self.answers.lock().unwrap_or_else(|e| e.into_inner());
        let nudged = self.nudged.load(Ordering::SeqCst);
        loop {
            if let Some(answer) = answers.get(question) {
                return Some(answer.clone());
            }
            if self.nudged.load(Ordering::SeqCst) != nudged {
                return None;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            answers = self
                .answered
                .wait_timeout(answers, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

/// How long a send to a peer that could not be reached is tried again.
const RETRY_FOR: Duration = Duration::from_secs(60 * 60);

/// How often an unreached peer or Slack is tried again: 3 s, so a question
/// goes out within seconds of the network coming back, or `HUB_RETRY_MS`.
fn retry_every() -> Duration {
    std::env::var("HUB_RETRY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(Duration::from_secs(3), Duration::from_millis)
}

/// POSTs `body` to `path` on every peer but `host`, off this thread. A
/// round sends to every peer at once, so one that is listed but off holds up
/// nobody; peers that could not be reached are tried again each
/// `retry_every`, for `RETRY_FOR`, and for a question only while `open`
/// still lists it.
fn tell_peers(
    host: &str,
    token: &str,
    path: &'static str,
    body: Vec<u8>,
    open: Option<(Arc<Known>, String)>,
) {
    let host = host.to_string();
    let token = token.to_string();
    std::thread::spawn(move || {
        let until = Instant::now() + RETRY_FOR;
        let mut heard: Vec<String> = Vec::new();
        // One line for each peer that cannot be reached, not one a round.
        let mut told: Vec<String> = Vec::new();
        loop {
            let peers: Vec<String> = crate::tailnet_peers()
                .into_iter()
                .filter(|p| *p != host && !heard.contains(p))
                .collect();
            let reached: Vec<(String, Result<(), String>)> = std::thread::scope(|scope| {
                let sends: Vec<_> = peers
                    .into_iter()
                    .map(|peer| {
                        let (token, body) = (&token, &body);
                        scope.spawn(move || {
                            let reached = match request(&peer, "POST", path, token, body) {
                                Ok((200, _)) => Ok(()),
                                Ok((status, _)) => {
                                    eprintln!("hub: local: {peer} answered {status} to {path}");
                                    Ok(())
                                }
                                // Nothing listens there: a machine with no
                                // local hub, nothing to try again.
                                Err(e) if refused(&e) => Ok(()),
                                Err(e) => Err(format!("{e:#}")),
                            };
                            (peer, reached)
                        })
                    })
                    .collect();
                sends.into_iter().filter_map(|s| s.join().ok()).collect()
            });
            // No peers at all is most likely this machine off the network.
            let mut missed = reached.is_empty() && heard.is_empty();
            for (peer, reached) in reached {
                match reached {
                    Ok(()) => heard.push(peer),
                    Err(e) => {
                        missed = true;
                        if !told.contains(&peer) {
                            eprintln!("hub: local: {path} did not reach {peer}, trying again: {e}");
                            told.push(peer);
                        }
                    }
                }
            }
            if !missed || Instant::now() >= until {
                return;
            }
            std::thread::sleep(retry_every());
            let still_open = open
                .as_ref()
                .is_none_or(|(known, id)| known.get(id).is_some());
            if !still_open {
                return;
            }
        }
    });
}

/// Whether `id` could be one of mem's short ids: letters and digits only.
/// A project name as mem takes one: letters, digits, `-`, `_` and `.`, not
/// leading with a dot.
fn project_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The state word for what amx here said: `None` is unknown, not dead.
fn run_state(live: Option<bool>) -> &'static str {
    match live {
        Some(true) => "live",
        Some(false) => "dead",
        None => "unknown",
    }
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Whether Slack could not be reached at all, as against answering no.
fn unreachable(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|cause| cause.downcast_ref::<ureq::Error>().is_some())
}

/// Whether a connection was refused: the machine is there, its hub is not.
fn refused(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        cause.is::<NotForCloud>()
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionRefused)
    })
}

/// How long a peer has to say its machine name.
const PING_WITHIN: Duration = Duration::from_secs(3);

/// How long the route device has to take a question before it goes to
/// Phone: 10 s, or `HUB_RING_MS`.
fn ring_timeout() -> Duration {
    std::env::var("HUB_RING_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(Duration::from_secs(10), Duration::from_millis)
}

/// What the asking hub needs, off its own thread, to ring one question.
struct Ringer {
    slack: Option<Arc<Slack>>,
    known: Arc<Known>,
    posted: Arc<Mutex<HashMap<String, (String, String)>>>,
    answers: Arc<Mutex<HashMap<String, String>>>,
    host: String,
    token: String,
    question: Question,
    /// The question's files, sent into its thread after it is posted.
    files: Vec<Attached>,
}

impl Ringer {
    /// Device when the route device takes it, else Phone; then every peer
    /// hears where it rings, so the route device drops a popup it showed
    /// too late.
    fn ring(&self, route: &Stamped, open: Open) {
        let device = match (route.route, &route.machine) {
            (Kind::Device, Some(machine)) => Some(machine.as_str()),
            _ => None,
        };
        let taken = device.filter(|machine| self.taken_by(machine, &open));
        let ring = taken.unwrap_or("phone").to_string();
        if let Some(machine) = device
            && taken.is_none()
        {
            eprintln!(
                "hub: local: #{} not taken by {machine}; ringing Phone",
                open.id
            );
        }
        // Answered while the route device was asked: leave it closed.
        let Some(open) = self.known.set_ring(&open.id, &ring) else {
            return;
        };
        tell_peers(
            &self.host,
            &self.token,
            "/question",
            serde_json::to_vec(&open).unwrap_or_default(),
            Some((Arc::clone(&self.known), open.id.clone())),
        );
        // A question moved back to Phone keeps the message it already has.
        let on_slack = self
            .posted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&open.id);
        if taken.is_none() && !on_slack {
            self.post_to_slack();
        }
    }

    /// Whether the route device took the question: this machine when someone
    /// is at it, else a peer the tailnet lists online that says so in time.
    fn taken_by(&self, machine: &str, open: &Open) -> bool {
        if machine == self.host {
            return !crate::presence::sample().away();
        }
        if !crate::tailnet_peers().iter().any(|p| p == machine) {
            eprintln!("hub: local: {machine} is offline");
            return false;
        }
        // A question already rung is being moved: say where to.
        let mut offered = open.clone();
        if offered.ring.is_some() {
            offered.ring = Some(machine.to_string());
        }
        let body = serde_json::to_vec(&offered).unwrap_or_default();
        match request_within(machine, "POST", "/ring", &self.token, &body, ring_timeout()) {
            Ok((200, _)) => true,
            Ok((status, why)) => {
                eprintln!(
                    "hub: local: {machine} answered {status} to /ring: {}",
                    why.trim()
                );
                false
            }
            Err(e) => {
                eprintln!("hub: local: /ring did not reach {machine}: {e:#}");
                false
            }
        }
    }

    /// Posts the question, trying again while it is open and Slack cannot
    /// be reached: asked with no network, it goes out once there is one.
    fn post_to_slack(&self) {
        let id = &self.question.id;
        let Some(slack) = &self.slack else {
            eprintln!(
                "hub: local: #{id} not posted to Slack: this hub has no SLACK_BOT_TOKEN and SLACK_USER_ID"
            );
            return;
        };
        loop {
            match slack.post_question(&self.question) {
                Ok(posted) => {
                    eprintln!("hub: local: #{id} posted to Slack");
                    self.posted
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(id.clone(), (posted.channel.clone(), posted.ts.clone()));
                    if self.known.get(id).is_none() {
                        self.mark_late(slack);
                    }
                    // Only here, after a post that made the message: a
                    // re-ring keeps the message, and a restarted hub has no
                    // record of the files, so each goes up once.
                    self.send_files(slack, &posted);
                    return;
                }
                // Slack's own refusal (a bad token, a message too long)
                // comes back the same however often it is tried.
                Err(e) if !unreachable(&e) => {
                    eprintln!("hub: local: #{id} not posted to Slack: {e:#}");
                    return;
                }
                Err(e) => eprintln!("hub: local: #{id} not posted to Slack yet: {e:#}"),
            }
            std::thread::sleep(retry_every());
            if self.known.get(id).is_none() {
                return;
            }
        }
    }

    /// Marks a message whose question was answered before Slack said where
    /// the message is: the close found none to mark.
    fn mark_late(&self, slack: &Slack) {
        let Question {
            id, project, text, ..
        } = &self.question;
        let answers = self.answers.lock().unwrap_or_else(|e| e.into_inner());
        let Some(answer) = answers.get(id).cloned() else {
            return;
        };
        drop(answers);
        let posted = self
            .posted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        if let Some((channel, ts)) = posted
            && let Err(e) = slack.mark_answered(&channel, &ts, &answer, project, text)
        {
            eprintln!("hub: local: #{id} not marked answered: {e:#}");
        }
    }

    /// Shares each file in the question's thread, in order; one that cannot
    /// go is named there instead, and the next still goes.
    fn send_files(&self, slack: &Slack, posted: &Posted) {
        let id = &self.question.id;
        for file in &self.files {
            let Err(why) = slack.upload(posted, file) else {
                continue;
            };
            let line = format!("{} could not be sent: {why}", file.name);
            eprintln!("hub: local: #{id}: {line}");
            if let Err(e) = slack.post_in_thread(&posted.channel, &posted.ts, &line) {
                eprintln!("hub: local: #{id}: no thread line for {}: {e:#}", file.name);
            }
        }
    }
}

/// A question as mem hands it over.
#[derive(Debug, serde::Deserialize)]
pub struct Asked {
    pub id: String,
    pub project: Option<String>,
    pub text: String,
    #[serde(default)]
    pub options: Vec<String>,
    pub recommend: Option<String>,
    pub audience: Option<String>,
    #[serde(default)]
    pub files: Vec<Attached>,
}

impl Asked {
    /// The hub's own rule for a roadmap review, as the connector applies it.
    fn is_review(&self) -> bool {
        is_review(&self.text, &self.options)
    }
}

/// The hub's own rule for a roadmap review, as the connector applies it.
fn is_review(text: &str, options: &[String]) -> bool {
    let text = text.trim();
    crate::page_control::is_approval(text)
        || (options.iter().any(|o| o == "approve") && text.to_lowercase().contains("roadmap"))
}

/// The surfaces whose answers one local hub passes to another.
const TRAVELS: [&str; 3] = ["slack", "popup", "cli"];

const REVIEW_REFUSAL: &str = "a roadmap review is Saiful's to answer, on the hub";

/// An answer given on this machine, as mem hands it over: each image is a
/// file here. `screenshot`, one image, is what an older mem sends.
#[derive(Debug, serde::Deserialize)]
struct Given {
    question: String,
    answer: String,
    by: String,
    screenshot: Option<PathBuf>,
    #[serde(default)]
    screenshots: Vec<PathBuf>,
}

/// A file that goes with an answer: the name it had, when it had one, and
/// its bytes.
type Attachment = (Option<String>, Vec<u8>);

/// Attachments as they travel between hubs, in order. An older hub reads
/// the data and ignores the name.
fn encoded(shots: &[Attachment]) -> serde_json::Value {
    let all: Vec<_> = shots
        .iter()
        .map(|(name, bytes)| {
            let mut shot =
                serde_json::json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes)});
            if let Some(name) = name {
                shot["name"] = serde_json::json!(name);
            }
            shot
        })
        .collect();
    serde_json::Value::Array(all)
}

/// An attachment as it travels between hubs. `name` is missing from an
/// older hub.
#[derive(Debug, serde::Deserialize)]
struct Shot {
    data: String,
    #[serde(default)]
    name: Option<String>,
}

impl Shot {
    fn attachment(&self) -> Result<Attachment, String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&self.data)
            .map_err(|e| format!("the screenshot is not base64: {e}"))?;
        Ok((self.name.clone(), bytes))
    }
}

/// The part of an attachment's name that is safe in a file name: its last
/// path component with anything but letters, digits, dot, dash and
/// underscore made an underscore, no leading dot, the last 64 characters.
/// None when nothing is left, or no name came.
fn safe_name(name: Option<&str>) -> Option<String> {
    let last = name?.rsplit(['/', '\\']).next()?;
    let clean: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim_start_matches('.');
    let start = clean.len().saturating_sub(64);
    let clean = clean[start..].trim_start_matches('.');
    (!clean.is_empty()).then(|| clean.to_string())
}

/// Keeps an attachment where mem can file it, 0600 under the state
/// directory, until mem has. It keeps the name it came with, else is a png.
fn save_shot(question: &str, n: usize, name: Option<&str>, bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    // A question id names the file, so it may name nothing else.
    if question.is_empty() || !question.chars().all(|c| c.is_ascii_alphanumeric()) {
        eprintln!("hub: local: not keeping a screenshot for the id {question:?}");
        return None;
    }
    let dir = crate::config::state_home().ok()?.join("hub/screenshots");
    std::fs::create_dir_all(&dir).ok()?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tail = safe_name(name).map_or_else(|| ".png".to_string(), |name| format!("-{name}"));
    let path = dir.join(format!("{question}-{nanos}-{n}{tail}"));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut file| file.write_all(bytes));
    match written {
        Ok(()) => Some(path),
        Err(e) => {
            eprintln!("hub: local: keeping the screenshot for #{question}: {e}");
            None
        }
    }
}

/// An answer as a peer hands it in, with the surface that took it.
#[derive(Debug, serde::Deserialize)]
struct Answer {
    question: String,
    answer: String,
    by: String,
    /// One image, as an older hub sends it.
    screenshot: Option<Shot>,
    #[serde(default)]
    screenshots: Vec<Shot>,
}

impl Answer {
    fn shots(&self) -> Vec<&Shot> {
        self.screenshot.iter().chain(&self.screenshots).collect()
    }
}

/// A question a peer says was answered.
#[derive(Debug, serde::Deserialize)]
struct Closed {
    question: String,
}

/// A peer's open questions, as `GET /questions` gives them.
#[derive(Debug, serde::Deserialize)]
struct Listed {
    #[serde(rename = "self")]
    host: String,
    questions: Vec<Open>,
}

/// The answer this machine's store already holds for `question`, if any.
fn answered_in_store(project: Option<&str>, question: &str) -> Option<String> {
    let mut command = std::process::Command::new("mem");
    if let Some(project) = project {
        command.arg(format!("--project={project}"));
    }
    let out = command
        .args(["questions", "--json"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let listed: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    listed["questions"]
        .as_array()?
        .iter()
        .find(|q| q["short_id"] == question)
        .filter(|q| q["answered"] == true)
        .and_then(|q| q["answer"].as_str())
        .map(str::to_string)
}

/// The token in `Authorization: Bearer <token>`.
fn bearer(request: &Request) -> Option<&str> {
    request
        .header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
}

/// Whether `given` is `token`, compared in constant time.
fn same(given: &str, token: &str) -> bool {
    let (a, b) = (given.as_bytes(), token.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Sends one request to the local hub at `target` (`host` or `host:port`)
/// and returns its status and body. With `HUB_SOCKS5` set (a cloud VM's
/// tailscaled), the connection goes through that SOCKS5 listener, by name.
pub fn request(
    target: &str,
    method: &str,
    path: &str,
    token: &str,
    body: &[u8],
) -> Result<(u16, String)> {
    request_within(target, method, path, token, body, PEER_TIMEOUT)
}

/// `request`, given up after `within` for the connection and for each read
/// and write.
pub fn request_within(
    target: &str,
    method: &str,
    path: &str,
    token: &str,
    body: &[u8],
    within: Duration,
) -> Result<(u16, String)> {
    let (host, port) = split_target(target)?;
    let (device, cloud) = HELD
        .get()
        .map_or((None, None), |(d, c)| (d.as_deref(), c.as_deref()));
    let Some(token) = peer_bearer(
        || crate::cloud_peer(&host),
        method,
        path,
        token,
        device,
        cloud,
    ) else {
        // Every caller takes this as a cloud VM's and goes on quietly; a
        // host not named so was refused by the tailnet's word, a renamed
        // VM or a device the lookup missed, and either should show.
        if !host.starts_with("cloud-") {
            eprintln!(
                "hub: local: {host} is not a device the tailnet lists untagged; \
                 {method} {path} not sent with the device token"
            );
        }
        return Err(NotForCloud.into());
    };
    let mut stream = match std::env::var("HUB_SOCKS5").ok().filter(|v| !v.is_empty()) {
        Some(proxy) => socks5_connect(&proxy, &host, port)?,
        None => {
            connect_within(&host, port, within).with_context(|| format!("connecting {target}"))?
        }
    };
    stream.set_read_timeout(Some(within))?;
    stream.set_write_timeout(Some(within))?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .with_context(|| format!("{target} sent no status line"))?;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
    }
    let mut body = String::new();
    reader.read_to_string(&mut body)?;
    Ok((status, body))
}

/// A connect that gives up after `within`, so a peer that is listed
/// but off costs seconds, not the system's two minutes.
fn connect_within(host: &str, port: u16, within: Duration) -> std::io::Result<TcpStream> {
    use std::net::ToSocketAddrs;
    let mut last = std::io::Error::other("no address");
    for addr in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, within) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn split_target(target: &str) -> Result<(String, u16)> {
    match target.rsplit_once(':') {
        Some((host, port)) => Ok((
            host.to_string(),
            port.parse().with_context(|| format!("port in {target}"))?,
        )),
        None => Ok((target.to_string(), PORT)),
    }
}

/// A SOCKS5 CONNECT with no authentication, naming the host so the proxy
/// resolves it (tailscaled knows MagicDNS names; this machine may not).
fn socks5_connect(proxy: &str, host: &str, port: u16) -> Result<TcpStream> {
    let (proxy_host, proxy_port) = split_target(proxy)?;
    let mut stream = connect_within(&proxy_host, proxy_port, PEER_TIMEOUT)
        .with_context(|| format!("connecting the SOCKS5 proxy {proxy}"))?;
    stream.set_read_timeout(Some(PEER_TIMEOUT))?;
    stream.write_all(&[5, 1, 0])?;
    let mut choice = [0u8; 2];
    stream.read_exact(&mut choice)?;
    if choice != [5, 0] {
        bail!("SOCKS5 proxy {proxy} wants authentication");
    }
    let name = host.as_bytes();
    if name.len() > 255 {
        bail!("host name too long for SOCKS5: {host}");
    }
    let mut connect = vec![5, 1, 0, 3, name.len() as u8];
    connect.extend_from_slice(name);
    connect.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&connect)?;
    let mut reply = [0u8; 4];
    stream.read_exact(&mut reply)?;
    if reply[1] != 0 {
        bail!(
            "SOCKS5 proxy {proxy} could not reach {host}:{port} (code {})",
            reply[1]
        );
    }
    let rest = match reply[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len)?;
            len[0] as usize + 2
        }
        other => bail!("SOCKS5 proxy {proxy} sent address type {other}"),
    };
    let mut skip = vec![0u8; rest];
    stream.read_exact(&mut skip)?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::peer_bearer;

    const DEVICE: &str = "device-token";
    const CLOUD: &str = "cloud-token";

    #[test]
    fn a_device_peer_gets_the_device_token() {
        let bearer = peer_bearer(
            || false,
            "POST",
            "/route",
            DEVICE,
            Some(DEVICE),
            Some(CLOUD),
        );
        assert_eq!(bearer, Some(DEVICE));
    }

    #[test]
    fn a_cloud_peer_gets_the_cloud_token_for_what_it_may_ask() {
        for (method, path) in [
            ("GET", "/ping"),
            ("GET", "/route"),
            ("POST", "/ring"),
            ("POST", "/question"),
            ("POST", "/closed"),
        ] {
            let bearer = peer_bearer(|| true, method, path, DEVICE, Some(DEVICE), Some(CLOUD));
            assert_eq!(bearer, Some(CLOUD), "{method} {path}");
        }
    }

    #[test]
    fn a_cloud_peer_never_gets_the_device_token() {
        for (method, path) in [
            ("POST", "/route"),
            ("POST", "/answer"),
            ("POST", "/device/choice"),
            ("GET", "/questions"),
            ("GET", "/device/choice"),
        ] {
            let bearer = peer_bearer(|| true, method, path, DEVICE, Some(DEVICE), Some(CLOUD));
            assert_eq!(bearer, None, "{method} {path}");
        }
        let bearer = peer_bearer(|| true, "GET", "/route", DEVICE, Some(DEVICE), None);
        assert_eq!(bearer, None, "a device hub with no cloud token");
    }

    #[test]
    fn a_cloud_hub_sends_its_cloud_token_anywhere() {
        let bearer = peer_bearer(|| true, "GET", "/questions", CLOUD, None, Some(CLOUD));
        assert_eq!(bearer, Some(CLOUD));
    }
}
