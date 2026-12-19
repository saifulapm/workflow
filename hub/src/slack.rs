//! Slack: questions go to Saiful's DM as buttons, and his taps come back over
//! Socket Mode.
//!
//! The Web API goes through ureq and Socket Mode through tungstenite, both
//! blocking, so `run_socket` owns a thread of its own. The two tokens come
//! from the environment and travel only in `Authorization` headers: never in
//! a URL, an argument, a log line, an error or `Debug`.

use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tungstenite::error::UrlError;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

const DEFAULT_API: &str = "https://slack.com/api";
/// Slack cuts a button's text at 75 characters.
const LABEL_MAX: usize = 75;
const API_TIMEOUT: Duration = Duration::from_secs(10);
const BACKOFF_START: Duration = Duration::from_secs(1);
const BACKOFF_CAP: Duration = Duration::from_secs(60);
/// How long Socket Mode may stay silent, pings unanswered included, before
/// the connection is taken for dead: a laptop that slept, or a NAT entry that
/// was dropped, leaves a read that would otherwise block for good.
const QUIET: Duration = Duration::from_secs(90);
/// Slack's limits: a section's text, a message's text, and the buttons in
/// one actions block.
const SECTION_MAX: usize = 3000;
/// chat.postMessage takes 40,000, but chat.update, which closes the message,
/// refuses a `text` over 4,000 with `msg_too_long`.
const TEXT_MAX: usize = 4000;
const BUTTONS_MAX: usize = 25;
/// The `event_type` of the metadata that names a posted question.
const METADATA_TYPE: &str = "workflow_question";
/// The largest photo a reply may bring.
const PHOTO_MAX: u64 = 8 * 1024 * 1024;
/// How many of the DM's newest messages the catch-up reads.
const HISTORY: &str = "100";
/// The slowest an upload may send before it is taken for stalled, in bytes
/// a second: ureq times a body as a whole, not each write.
const UPLOAD_FLOOR: u64 = 64 * 1024;
/// How long the upload URL may take to answer once it has the bytes.
const UPLOAD_ANSWER: Duration = Duration::from_secs(60);

pub struct Question {
    pub id: String,
    pub project: String,
    pub machine: String,
    pub text: String,
    pub options: Vec<String>,
    /// The option the asker would pick: named under the question, and its
    /// button is Slack's primary one.
    pub recommend: Option<String>,
}

/// A file a question carries, on the machine that asked: mem gives its path,
/// its name and its size in bytes when asked.
#[derive(Debug, Clone, Deserialize)]
pub struct Attached {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
}

/// Where a posted question lives, for `mark_answered`.
#[derive(Debug)]
pub struct Posted {
    pub channel: String,
    pub ts: String,
}

/// Saiful's tap on a button: the asking machine, the question and the option.
/// A tap on a stall's Resume button carries `resume` instead, and `machine`
/// is then the runner's local hub.
#[derive(Debug)]
pub struct Tap {
    pub machine: String,
    pub question: String,
    pub answer: String,
    pub channel: String,
    pub ts: String,
    pub resume: Option<Resume>,
}

/// What a stall's Resume button names: the project, the milestone when it
/// is a parallel project's, and its runner by the name workflow records.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Resume {
    #[serde(rename = "p")]
    pub project: String,
    #[serde(rename = "m")]
    pub runner: String,
    #[serde(rename = "s", default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
}

impl Resume {
    /// The resume of what `s` runs on `runner`.
    pub fn of(s: &hubpages::page_home::ProjectSummary, runner: &str) -> Resume {
        Resume {
            project: s.name.clone(),
            runner: runner.to_string(),
            milestone: s.milestone.clone().filter(|_| s.own_handoff.is_some()),
        }
    }

    /// `shop`, or `shop: m56-a` for one milestone of several.
    pub fn what(&self) -> String {
        match &self.milestone {
            Some(milestone) => format!("{}: {milestone}", self.project),
            None => self.project.clone(),
        }
    }
}

/// A Resume button's `value`: `k` is `resume`, `h` the runner's local hub.
#[derive(Deserialize)]
struct ResumeValue {
    k: String,
    h: String,
    #[serde(flatten)]
    resume: Resume,
}

/// Saiful's reply in a question's thread: its words and the photos it brought.
#[derive(Debug)]
pub struct Reply {
    pub channel: String,
    /// The question's message.
    pub thread_ts: String,
    pub question: String,
    /// The asking machine.
    pub machine: String,
    pub text: String,
    pub photos: Vec<Vec<u8>>,
}

/// What a button's `value` carries, kept short for Slack's 2000-character cap.
#[derive(Serialize, Deserialize)]
struct ButtonValue {
    m: String,
    q: String,
    o: String,
}

type Log = Box<dyn Fn(&str) + Send + Sync>;

pub struct Slack {
    bot_token: String,
    app_token: String,
    user_id: String,
    api_url: String,
    agent: ureq::Agent,
    log: Log,
    quiet: Duration,
    /// An HTTP proxy Socket Mode tunnels through, as a cloud VM needs.
    proxy: Option<String>,
    /// The hub web's address, which a cut question links to.
    web: Option<String>,
}

/// Written by hand so the tokens never reach a `{:?}`.
impl std::fmt::Debug for Slack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slack")
            .field("user_id", &self.user_id)
            .field("api_url", &self.api_url)
            .finish_non_exhaustive()
    }
}

impl Slack {
    /// Logs to stderr; `with_log` sends the lines elsewhere.
    pub fn new(bot_token: String, app_token: String, user_id: String, api_url: String) -> Slack {
        // The system's roots, not a bundled list: a cloud VM's proxy signs
        // with a CA only the system store holds. ureq takes that proxy from
        // the environment by itself.
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(API_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        Slack {
            bot_token,
            app_token,
            user_id,
            api_url: api_url.trim_end_matches('/').to_string(),
            agent,
            log: Box::new(|line| eprintln!("{line}")),
            quiet: QUIET,
            proxy: None,
            web: None,
        }
    }

    /// The hub web's address (`HUB_WEB_URL`); blank is no address.
    pub fn with_web(mut self, web: Option<String>) -> Slack {
        self.web = web
            .map(|w| w.trim().trim_end_matches('/').to_string())
            .filter(|w| !w.is_empty());
        self
    }

    /// Socket Mode through an HTTP proxy (`http://host:port`), with CONNECT.
    pub fn with_proxy(mut self, proxy: Option<String>) -> Slack {
        self.proxy = proxy;
        self
    }

    /// How long Socket Mode may stay silent; it is pinged at a third of that.
    pub fn with_quiet(mut self, quiet: Duration) -> Slack {
        self.quiet = quiet;
        self
    }

    pub fn with_log(mut self, log: impl Fn(&str) + Send + Sync + 'static) -> Slack {
        self.log = Box::new(log);
        self
    }

    /// `None` when either token is unset: a machine without Slack still runs
    /// its local hub. With `post_only` (a cloud session's hub, which never
    /// listens), the bot token is enough.
    pub fn from_env(post_only: bool) -> Result<Option<Slack>> {
        let var = |name| std::env::var(name).ok().filter(|v: &String| !v.is_empty());
        let app = var("SLACK_APP_TOKEN").or_else(|| post_only.then(String::new));
        let (Some(bot), Some(app)) = (var("SLACK_BOT_TOKEN"), app) else {
            return Ok(None);
        };
        let Some(user) = var("SLACK_USER_ID") else {
            bail!("SLACK_USER_ID is unset, so no tap could count");
        };
        let api = var("SLACK_API_URL").unwrap_or_else(|| DEFAULT_API.to_string());
        // ureq reads the proxy variables itself; tungstenite needs telling.
        Ok(Some(
            Slack::new(bot, app, user, api)
                .with_proxy(crate::proxy::from_env())
                .with_web(var("HUB_WEB_URL")),
        ))
    }

    /// Posts to the bot's DM with Saiful, one button per option.
    pub fn post_question(&self, q: &Question) -> Result<Posted> {
        // Slack refuses a button with no label, and more than 25 in a block.
        let buttons: Vec<Value> = q
            .options
            .iter()
            .enumerate()
            .filter(|(_, option)| !option.trim().is_empty())
            .take(BUTTONS_MAX)
            .map(|(i, option)| {
                let value = ButtonValue {
                    m: q.machine.clone(),
                    q: q.id.clone(),
                    o: option.clone(),
                };
                let mut button = json!({
                    "type": "button",
                    "action_id": i.to_string(),
                    "text": {"type": "plain_text", "text": label(option)},
                    "value": serde_json::to_string(&value).expect("strings serialize"),
                });
                if q.recommend.as_ref() == Some(option) {
                    button["style"] = json!("primary");
                }
                button
            })
            .collect();
        // The recommendation last, so a cut takes the question's tail first.
        let recommended = match q.recommend.as_deref().map(str::trim) {
            Some(r) if !r.is_empty() => format!("\n_Recommended: {}_", escape(r)),
            _ => String::new(),
        };
        let lead = format!("*{}* on `{}`\n", escape(&q.project), escape(&q.machine));
        let room = SECTION_MAX - recommended.chars().count() - lead.chars().count();
        let mut blocks = vec![
            json!({"type": "section", "text": {"type": "mrkdwn", "text": format!(
                "{lead}{}{recommended}",
                self.head(&q.project, &q.text, room, escape)
            )}}),
        ];
        // Slack refuses an actions block with no elements; a question
        // without options is answered in its thread.
        if !buttons.is_empty() {
            blocks.push(json!({"type": "actions", "elements": buttons}));
        }
        // The metadata names the question for a reply in its thread, which
        // a question without buttons has no other way to do.
        let lead = format!("{} on {}: ", q.project, q.machine);
        let body = json!({
            "channel": self.user_id,
            "text": format!(
                "{lead}{}",
                self.head(&q.project, &q.text, TEXT_MAX - lead.chars().count(), str::to_string)
            ),
            "blocks": blocks,
            "metadata": {
                "event_type": METADATA_TYPE,
                "event_payload": {"q": q.id, "m": q.machine},
            },
        });
        let reply = self.call("chat.postMessage", &self.bot_token, Some(&body))?;
        Ok(Posted {
            channel: reply["channel"].as_str().unwrap_or_default().to_string(),
            ts: reply["ts"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// Posts a stall to the bot's DM with Saiful, with one Resume button
    /// that names what to run again and the machine to run it on.
    pub fn post_stall(&self, text: &str, resume: &Resume, hub: &str) -> Result<Posted> {
        let mut value = json!(resume);
        value["k"] = json!("resume");
        value["h"] = json!(hub);
        let body = json!({
            "channel": self.user_id,
            "text": cut(text, TEXT_MAX),
            "blocks": [
                {"type": "section", "text": {"type": "mrkdwn", "text": cut(&escape(text), SECTION_MAX)}},
                {"type": "actions", "elements": [{
                    "type": "button",
                    "action_id": "resume",
                    "text": {"type": "plain_text", "text": "Resume"},
                    "value": value.to_string(),
                }]},
            ],
        });
        let reply = self.call("chat.postMessage", &self.bot_token, Some(&body))?;
        Ok(Posted {
            channel: reply["channel"].as_str().unwrap_or_default().to_string(),
            ts: reply["ts"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// Posts one plain line to the bot's DM with Saiful.
    pub fn post_text(&self, text: &str) -> Result<()> {
        let body = json!({"channel": self.user_id, "text": text});
        self.call("chat.postMessage", &self.bot_token, Some(&body))?;
        Ok(())
    }

    /// Posts one plain line in the thread of the message at `ts`.
    pub fn post_in_thread(&self, channel: &str, ts: &str, text: &str) -> Result<()> {
        let body = json!({"channel": channel, "thread_ts": ts, "text": text});
        self.call("chat.postMessage", &self.bot_token, Some(&body))?;
        Ok(())
    }

    /// Shares `file` in the thread of the question at `posted`, sent from
    /// disk as it is read. `Err` is what the thread says of it: Slack's
    /// error, or why the file could not be read.
    pub fn upload(&self, posted: &Posted, file: &Attached) -> std::result::Result<(), String> {
        let opened = std::fs::File::open(&file.path).map_err(|e| e.to_string())?;
        let size = opened.metadata().map_err(|e| e.to_string())?.len();
        if size != file.size {
            return Err(format!(
                "it is {size} bytes now, not the {} it was asked with",
                file.size
            ));
        }
        let length = size.to_string();
        let given = self
            .form(
                "files.getUploadURLExternal",
                &[("filename", &file.name), ("length", &length)],
            )
            .map_err(|e| said(&e))?;
        let (Some(url), Some(id)) = (given["upload_url"].as_str(), given["file_id"].as_str())
        else {
            return Err("Slack gave no upload_url".to_string());
        };
        // The URL is signed, so the bot token stays off it. The agent's 10 s
        // for a whole call would cut a large file off.
        let sent = self
            .agent
            .post(url)
            .config()
            .timeout_global(None)
            .timeout_connect(Some(API_TIMEOUT))
            .timeout_send_request(Some(API_TIMEOUT))
            .timeout_send_body(Some(API_TIMEOUT + Duration::from_secs(size / UPLOAD_FLOOR)))
            .timeout_recv_response(Some(UPLOAD_ANSWER))
            .build()
            .header("Content-Type", "application/octet-stream")
            .send(opened)
            .map_err(|e| e.to_string())?;
        if !sent.status().is_success() {
            return Err(format!("the upload answered {}", sent.status()));
        }
        let files = json!([{"id": id, "title": file.name}]).to_string();
        self.form(
            "files.completeUploadExternal",
            &[
                ("files", &files),
                ("channel_id", &posted.channel),
                ("thread_ts", &posted.ts),
            ],
        )
        .map_err(|e| said(&e))?;
        Ok(())
    }

    /// Replaces a message's blocks with one line, so it offers no second tap.
    pub fn replace_with_line(&self, channel: &str, ts: &str, line: &str) -> Result<()> {
        let body = json!({
            "channel": channel,
            "ts": ts,
            "text": cut(line, TEXT_MAX),
            "blocks": [{"type": "section", "text": {"type": "mrkdwn", "text": cut(&escape(line), SECTION_MAX)}}],
        });
        self.call("chat.update", &self.bot_token, Some(&body))?;
        Ok(())
    }

    /// Replaces the buttons with the answer, so the message offers no second tap.
    pub fn mark_answered(
        &self,
        channel: &str,
        ts: &str,
        answer: &str,
        project: &str,
        text: &str,
    ) -> Result<()> {
        // The answer whole, as far as it goes, and the question in what is
        // left: Slack refuses a section over its limit, and the buttons stay.
        let answered = cut(&format!("*Answered:* {}", escape(answer)), SECTION_MAX / 2);
        let room = SECTION_MAX - answered.chars().count() - 1;
        let line = format!("{}\n{answered}", self.head(project, text, room, escape));
        let said = cut(&format!("Answered: {answer}"), TEXT_MAX / 2);
        let room = TEXT_MAX - said.chars().count() - 1;
        let body = json!({
            "channel": channel,
            "ts": ts,
            "text": format!("{} {said}", self.head(project, text, room, str::to_string)),
            "blocks": [{"type": "section", "text": {"type": "mrkdwn", "text": line}}],
        });
        self.call("chat.update", &self.bot_token, Some(&body))?;
        Ok(())
    }

    /// A question's `text` as `room` characters hold it, `esc` applied. One
    /// that does not fit keeps its first lines (a character cut when no line
    /// break falls in range) and ends with a line to the hub, where it is
    /// whole.
    fn head(&self, project: &str, text: &str, room: usize, esc: fn(&str) -> String) -> String {
        let whole = esc(text);
        if whole.chars().count() <= room {
            return whole;
        }
        let rest = match &self.web {
            Some(web) => format!(
                "… the rest is in the hub: {web}/p/{}/questions",
                path_component(project)
            ),
            None => "… the rest is in the hub".to_string(),
        };
        let budget = room.saturating_sub(rest.chars().count() + 1);
        let (mut end, mut used) = (0, 0);
        for (i, c) in text.char_indices() {
            used += esc(c.encode_utf8(&mut [0; 4])).chars().count();
            if used > budget {
                break;
            }
            end = i + c.len_utf8();
        }
        // Back to the last line break, unless that would drop more than half
        // of what fits: a short first line and one long paragraph would
        // otherwise show the first line alone.
        let mut kept = &text[..end];
        if !text[end..].starts_with('\n')
            && let Some(at) = kept.rfind('\n')
            && at >= end / 2
        {
            kept = &kept[..at];
        }
        format!("{}\n{rest}", esc(kept.trim_end()))
    }

    /// Holds a Socket Mode connection for good, calling `on_tap` for each of
    /// Saiful's button taps. Slack's `disconnect` reconnects at once; an
    /// error reconnects after a backoff that doubles up to a minute.
    pub fn run_socket(&self, on_tap: impl FnMut(Tap)) -> ! {
        self.listen(on_tap, |_| {})
    }

    /// `run_socket`, calling `on_message` as well with each DM message event,
    /// for `reply` to read off the socket's thread: reading a reply's question
    /// and its photos takes calls to Slack.
    pub fn listen(&self, mut on_tap: impl FnMut(Tap), mut on_message: impl FnMut(Value)) -> ! {
        let mut backoff = BACKOFF_START;
        loop {
            if let Err(error) = self.session(&mut on_tap, &mut on_message, &mut backoff) {
                (self.log)(&format!("slack: socket: {error:#}"));
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(BACKOFF_CAP);
            }
        }
    }

    /// One connection, until Slack asks for a new one (`Ok`) or it fails.
    fn session(
        &self,
        on_tap: &mut impl FnMut(Tap),
        on_message: &mut impl FnMut(Value),
        backoff: &mut Duration,
    ) -> Result<()> {
        let reply = self.call("apps.connections.open", &self.app_token, None)?;
        let url = reply["url"]
            .as_str()
            .context("apps.connections.open returned no url")?;
        // The URL carries a one-use ticket, and tungstenite's connect error
        // quotes the URL whole, so that error is replaced.
        let connected = crate::proxy::connect(url, self.proxy.as_deref());
        let (mut socket, _) = connected
            .map_err(|error| match error {
                tungstenite::Error::Url(UrlError::UnableToConnect(_)) => {
                    anyhow!("unable to connect")
                }
                error => anyhow!(error),
            })
            .context("connecting to Socket Mode")?;
        read_timeout(&mut socket, Some(self.quiet / 3)).context("timing Socket Mode reads")?;
        let mut heard = Instant::now();
        loop {
            let message = match socket.read() {
                Ok(message) => {
                    heard = Instant::now();
                    message
                }
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    if heard.elapsed() >= self.quiet {
                        bail!("Socket Mode was silent for {:?}", self.quiet);
                    }
                    socket
                        .send(Message::Ping(Default::default()))
                        .context("pinging Socket Mode")?;
                    continue;
                }
                Err(e) => return Err(e).context("reading Socket Mode"),
            };
            let Message::Text(text) = message else {
                continue;
            };
            let Ok(envelope) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            // Slack retries an envelope that is not acked within 3 s, so the
            // ack goes before anything else.
            if let Some(id) = envelope["envelope_id"].as_str() {
                let ack = json!({"envelope_id": id}).to_string();
                socket
                    .send(Message::text(ack))
                    .context("acking an envelope")?;
            }
            match envelope["type"].as_str() {
                Some("hello") => *backoff = BACKOFF_START,
                Some("disconnect") => return Ok(()),
                Some("interactive") => self.interactive(&envelope["payload"], on_tap),
                Some("events_api") if envelope["payload"]["event"]["type"] == "message" => {
                    on_message(envelope["payload"]["event"].clone());
                }
                _ => {}
            }
        }
    }

    fn interactive(&self, payload: &Value, on_tap: &mut impl FnMut(Tap)) {
        if payload["type"] != "block_actions" {
            return;
        }
        let raw = payload["actions"][0]["value"].as_str().unwrap_or_default();
        let user = payload["user"]["id"].as_str().unwrap_or_default();
        let container = &payload["container"];
        let field = |name: &str| container[name].as_str().unwrap_or_default().to_string();
        if let Ok(value) = serde_json::from_str::<ResumeValue>(raw)
            && value.k == "resume"
        {
            if user != self.user_id {
                (self.log)(&format!(
                    "slack: refused a tap by {user} on Resume {}",
                    value.resume.project
                ));
                return;
            }
            on_tap(Tap {
                machine: value.h,
                question: String::new(),
                answer: String::new(),
                channel: field("channel_id"),
                ts: field("message_ts"),
                resume: Some(value.resume),
            });
            return;
        }
        let Ok(value) = serde_json::from_str::<ButtonValue>(raw) else {
            return;
        };
        if user != self.user_id {
            (self.log)(&format!(
                "slack: refused a tap by {user} on question {}",
                value.q
            ));
            return;
        }
        on_tap(Tap {
            machine: value.m,
            question: value.q,
            answer: value.o,
            channel: field("channel_id"),
            ts: field("message_ts"),
            resume: None,
        });
    }

    /// A DM message event, when it is Saiful's reply in the thread of a
    /// posted question.
    pub fn reply(&self, event: &Value) -> Option<Reply> {
        if event["type"] != "message" || !self.by_saiful(event) {
            return None;
        }
        let channel = event["channel"].as_str()?;
        // A parent with replies carries its own ts as `thread_ts`.
        let thread_ts = event["thread_ts"]
            .as_str()
            .filter(|t| Some(*t) != event["ts"].as_str())?;
        let parent = self.form(
            "conversations.replies",
            &[
                ("channel", channel),
                ("ts", thread_ts),
                ("limit", "1"),
                ("include_all_metadata", "true"),
            ],
        );
        let parent = match parent {
            Ok(parent) => parent,
            Err(error) => {
                (self.log)(&format!("slack: reading a reply's question: {error:#}"));
                return None;
            }
        };
        let (question, machine) = question_of(&parent["messages"][0])?;
        Some(self.reply_in(channel, thread_ts, question, machine, event))
    }

    /// Whether `message` is Saiful's own words: never the bot's post, and
    /// never an edit or a deletion.
    fn by_saiful(&self, message: &Value) -> bool {
        message.get("bot_id").is_none()
            && message["user"] == self.user_id.as_str()
            && matches!(message["subtype"].as_str(), None | Some("file_share"))
    }

    fn reply_in(
        &self,
        channel: &str,
        thread_ts: &str,
        question: String,
        machine: String,
        message: &Value,
    ) -> Reply {
        let photos = message["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|file| {
                file["mimetype"]
                    .as_str()
                    .is_some_and(|m| m.starts_with("image/"))
            })
            .filter_map(|file| {
                file["url_private_download"]
                    .as_str()
                    .or(file["url_private"].as_str())
            })
            .filter_map(|url| match self.download(url) {
                Ok(bytes) => Some(bytes),
                Err(error) => {
                    (self.log)(&format!("slack: a photo for #{question}: {error:#}"));
                    None
                }
            })
            .collect();
        Reply {
            channel: channel.to_string(),
            thread_ts: thread_ts.to_string(),
            question,
            machine,
            text: unescape(message["text"].as_str().unwrap_or_default()),
            photos,
        }
    }

    /// Saiful's replies, oldest first, in the threads of the DM's newest
    /// messages whose question `wanted(question, machine)` picks: what he
    /// wrote while no hub was connected. Slack keeps the DM, so nothing
    /// needs saving here.
    pub fn replies_in_history(&self, wanted: impl Fn(&str, &str) -> bool) -> Result<Vec<Reply>> {
        let opened = self.form("conversations.open", &[("users", &self.user_id)])?;
        let channel = opened["channel"]["id"]
            .as_str()
            .context("conversations.open returned no channel")?;
        let history = self.form(
            "conversations.history",
            &[
                ("channel", channel),
                ("limit", HISTORY),
                ("include_all_metadata", "true"),
            ],
        )?;
        let mut replies = Vec::new();
        for parent in history["messages"].as_array().into_iter().flatten() {
            if parent["reply_count"].as_u64().unwrap_or(0) == 0 {
                continue;
            }
            let Some((question, machine)) = question_of(parent).filter(|(q, m)| wanted(q, m))
            else {
                continue;
            };
            let ts = parent["ts"].as_str().unwrap_or_default();
            let thread = self.form("conversations.replies", &[("channel", channel), ("ts", ts)])?;
            for message in thread["messages"].as_array().into_iter().flatten() {
                if message["ts"] != ts && self.by_saiful(message) {
                    replies.push(self.reply_in(
                        channel,
                        ts,
                        question.clone(),
                        machine.clone(),
                        message,
                    ));
                }
            }
        }
        Ok(replies)
    }

    /// Where `question`, asked on `machine`, was posted, from the metadata
    /// of the DM's newest messages: for a hub that restarted since it posted.
    pub fn find_post(&self, question: &str, machine: &str) -> Result<Option<Posted>> {
        let opened = self.form("conversations.open", &[("users", &self.user_id)])?;
        let channel = opened["channel"]["id"]
            .as_str()
            .context("conversations.open returned no channel")?;
        let history = self.form(
            "conversations.history",
            &[
                ("channel", channel),
                ("limit", HISTORY),
                ("include_all_metadata", "true"),
            ],
        )?;
        let found = history["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| question_of(m).is_some_and(|(q, m)| q == question && m == machine));
        Ok(found.map(|m| Posted {
            channel: channel.to_string(),
            ts: m["ts"].as_str().unwrap_or_default().to_string(),
        }))
    }

    /// A file Saiful shared, fetched with the bot token (files:read).
    fn download(&self, url: &str) -> Result<Vec<u8>> {
        // The token goes to Slack's file host only, or to the API's own
        // origin, which is where a test's fake Slack serves its files.
        let api_origin = format!("{}/", origin(&self.api_url));
        if !url.starts_with("https://files.slack.com/") && !url.starts_with(&api_origin) {
            bail!("a file outside Slack");
        }
        let mut response = self
            .agent
            .get(url)
            .header("Authorization", &format!("Bearer {}", self.bot_token))
            .call()
            .context("fetching a file")?;
        if !response.status().is_success() {
            bail!("fetching a file: {}", response.status());
        }
        response
            .body_mut()
            .with_config()
            .limit(PHOTO_MAX)
            .read_to_vec()
            .context("reading a file")
    }

    /// POSTs a method its arguments as a form, which every method takes,
    /// percent-encoded: a file's name may hold spaces, `&` or Bangla.
    fn form(&self, method: &str, args: &[(&str, &str)]) -> Result<Value> {
        let body: Vec<String> = args
            .iter()
            .map(|(k, v)| format!("{}={}", path_component(k), path_component(v)))
            .collect();
        let sent = self
            .agent
            .post(&format!("{}/{method}", self.api_url))
            .header("Authorization", &format!("Bearer {}", self.bot_token))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(&body.join("&"));
        read_reply(method, sent)
    }

    /// POSTs one Web API method. Slack answers 200 with `ok: false` on most
    /// failures, so `ok` decides.
    fn call(&self, method: &str, token: &str, body: Option<&Value>) -> Result<Value> {
        let url = format!("{}/{method}", self.api_url);
        let request = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {token}"));
        let sent = match body {
            Some(body) => request
                .header("Content-Type", "application/json; charset=utf-8")
                .send(&body.to_string()),
            None => request
                .header("Content-Type", "application/x-www-form-urlencoded")
                .send_empty(),
        };
        read_reply(method, sent)
    }
}

/// A Web API reply, when its `ok` is true.
fn read_reply(
    method: &str,
    sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value> {
    let mut response = sent.with_context(|| format!("slack {method}"))?;
    let text = response
        .body_mut()
        .read_to_string()
        .with_context(|| format!("slack {method}: reading the reply"))?;
    let reply: Value = serde_json::from_str(&text)
        .with_context(|| format!("slack {method}: a reply that is not JSON"))?;
    if reply["ok"] != true {
        let error = reply["error"].as_str().unwrap_or("no error given");
        return Err(Refused {
            method: method.to_string(),
            error: error.to_string(),
        }
        .into());
    }
    Ok(reply)
}

/// Slack's `ok: false`, with its error as Slack names it.
#[derive(Debug)]
struct Refused {
    method: String,
    error: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "slack {}: {}", self.method, self.error)
    }
}

impl std::error::Error for Refused {}

/// What a thread line says of a failed call: Slack's own error, with the
/// fix for a missing scope, or the whole error when Slack gave none.
fn said(e: &anyhow::Error) -> String {
    match e.downcast_ref::<Refused>() {
        Some(r) if r.error == "missing_scope" => {
            "missing_scope (add files:write to the Slack app)".to_string()
        }
        Some(r) => r.error.clone(),
        None => format!("{e:#}"),
    }
}

/// The question a posted message asks, and the machine that asked it: from
/// its metadata, else from a button, as a message posted before the
/// metadata carries it.
fn question_of(message: &Value) -> Option<(String, String)> {
    let metadata = &message["metadata"];
    if metadata["event_type"] == METADATA_TYPE {
        let payload = &metadata["event_payload"];
        return Some((
            payload["q"].as_str()?.to_string(),
            payload["m"].as_str()?.to_string(),
        ));
    }
    message["blocks"]
        .as_array()?
        .iter()
        .flat_map(|block| block["elements"].as_array().into_iter().flatten())
        .find_map(|element| serde_json::from_str::<ButtonValue>(element["value"].as_str()?).ok())
        .map(|value| (value.q, value.m))
}

/// A message's text as typed: Slack escapes `&`, `<` and `>`, and `&` last
/// so an escape Saiful typed stays as he typed it.
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// `scheme://host[:port]` of `url`.
fn origin(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |i| i + 3);
    match url[after_scheme..].find('/') {
        Some(slash) => &url[..after_scheme + slash],
        None => url,
    }
}

fn read_timeout(
    socket: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    timeout: Option<Duration>,
) -> std::io::Result<()> {
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => stream.set_read_timeout(timeout),
        MaybeTlsStream::Rustls(stream) => stream.get_mut().set_read_timeout(timeout),
        _ => Ok(()),
    }
}

fn label(option: &str) -> String {
    cut(option, LABEL_MAX)
}

/// `text` whole when it fits in `max` characters, else cut to fit with `…`.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

/// `part` percent-encoded for one path segment or one form value.
fn path_component(part: &str) -> String {
    part.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Slack's mrkdwn reads `&`, `<` and `>` as markup.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
