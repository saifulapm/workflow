//! The `hub` binary: parse four flags, load the config, bind loopback, serve.
//! `hub pair` loads the same config and pairs a device instead.

use std::io::Write;
use std::net::TcpListener;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use hub::access::Access;
use hub::app::App;
use hub::config::Config;
use hub::doorbell::Doorbell;
use hub::mcp::Mcp;
use hub::{config, http, local, pair};

const USAGE: &str = "\
hub — mem's phone-facing view

Usage: hub [OPTIONS]
       hub pair [OPTIONS]
       hub pair --web
       hub local [--port <PORT>]
       hub ping <HOST[:PORT]>
       hub wall-check
       hub share sync
       hub share seed
       hub share mint <RUNNER> <MACHINE>
       hub share put-bin <NAME> <FILE>

Commands:
  pair          Print a link that pairs a phone or laptop with this hub, and
                wait for it to be opened; with --web, a single-use link that
                pairs it with the hub web at HUB_WEB_URL, from the store
                (HUB_STORE_URL and HUB_STORE_TOKEN); each one unset reads
                from ~/.config/hub/local.env
  local         Run this machine's local hub: the peer port (8789) for other
                local hubs, and a socket for mem. A device needs
                HUB_PEER_TOKEN, the device token, and takes HUB_CLOUD_TOKEN
                for asking only; a cloud session needs HUB_CLOUD_TOKEN and
                HUB_PEER_TOKEN_SHA256, the device token's sha256, and opens
                no Slack socket
  ping          Ask another local hub its machine name, with the token
                this machine's local hub sends
  wall-check    Compare each tool's version behind a device tmux session's
                wall with outside it, in each project's checkout here
  share sync    Bring this machine's replica up to the store (HUB_STORE_URL
                and HUB_STORE_TOKEN) once, landing every shared project, and
                end; it fails when the store cannot be reached
  share seed    Import into the store every item, page and file this
                machine's store holds and the store does not, as far as
                the store's import budget for the day allows; exits 0
                once the store holds them all, 3 when the day's budget is
                spent (run it again after 06:00 Dhaka), 1 when anything else
                stopped it
  share mint    Print a new store token for one machine, by its runner
                name and the mem machine name it writes as (either may end
                in * for every longer name it begins), from the store
                (HUB_STORE_URL) and the shared store bearer read from stdin
  share put-bin Put FILE in the store (HUB_STORE_URL and HUB_STORE_TOKEN)
                as the binary NAME, such as mem-x86_64, which a cloud
                session's setup fetches, and print the bytes stored

Options:
      --config <PATH>  Config file (default $XDG_CONFIG_HOME/hub/config.toml)
      --port <PORT>    Port to bind on 127.0.0.1, overriding the config.
                       0 picks a free one and prints it.
  -h, --help           Print help
  -V, --version        Print version
";

struct Args {
    pair: bool,
    /// `pair --web`: a link that pairs a device with the hub web.
    web: bool,
    local: bool,
    ping: Option<String>,
    /// `share sync`: fill the replica from the store once.
    sync: bool,
    /// `share seed`: the import into the store.
    seed: bool,
    /// `share mint <runner> <machine>`: a machine's own store token.
    mint: Option<(String, String)>,
    /// `share put-bin <name> <file>`: a build for cloud sessions.
    put_bin: Option<(String, String)>,
    config: Option<PathBuf>,
    port: Option<u16>,
}

fn parse(argv: impl Iterator<Item = String>) -> Result<Option<Args>> {
    let mut args = Args {
        pair: false,
        web: false,
        local: false,
        ping: None,
        sync: false,
        seed: false,
        mint: None,
        put_bin: None,
        config: None,
        port: None,
    };
    let mut argv = argv.skip(1);
    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "pair" => args.pair = true,
            "--web" => args.web = true,
            "local" => args.local = true,
            "share" => match argv.next().as_deref() {
                Some("sync") => args.sync = true,
                Some("seed") => args.seed = true,
                Some("mint") => {
                    let runner = argv.next().context("share mint needs a runner name")?;
                    let machine = argv
                        .next()
                        .context("share mint needs the machine name it writes as")?;
                    args.mint = Some((runner, machine))
                }
                Some("put-bin") => {
                    let name = argv.next().context("share put-bin needs a name")?;
                    let file = argv.next().context("share put-bin needs a file")?;
                    args.put_bin = Some((name, file));
                }
                _ => anyhow::bail!("share takes sync, seed, mint or put-bin\n\n{USAGE}"),
            },
            "wall-check" => std::process::exit(hub::wall::cli()),
            "ping" => match argv.next().context("ping needs a host")? {
                help if help == "-h" || help == "--help" => {
                    print!("{USAGE}");
                    return Ok(None);
                }
                host => args.ping = Some(host),
            },
            "--config" => {
                let value = argv.next().context("--config needs a path")?;
                args.config = Some(PathBuf::from(value));
            }
            "--port" => {
                let value = argv.next().context("--port needs a number")?;
                args.port = Some(value.parse().with_context(|| format!("--port {value}"))?);
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("hub {} {}", env!("CARGO_PKG_VERSION"), env!("HUB_COMMIT"));
                return Ok(None);
            }
            other => anyhow::bail!("unexpected argument '{other}'\n\n{USAGE}"),
        }
    }
    Ok(Some(args))
}

fn main() {
    if let Err(e) = run() {
        eprintln!("hub: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let Some(args) = parse(std::env::args())? else {
        return Ok(());
    };
    if let Some(target) = args.ping {
        return ping(&target);
    }
    if args.sync {
        let store = hub::share::from_env()
            .context("hub share sync needs HUB_STORE_URL and HUB_STORE_TOKEN")?;
        let applied = hub::share::sync(&store)?;
        eprintln!("hub: share sync: the replica is up to the store ({applied} messages)");
        return Ok(());
    }
    if args.seed {
        let store = hub::share::from_env()
            .context("hub share seed needs HUB_STORE_URL and HUB_STORE_TOKEN")?;
        let seeded = hub::seed::run(&store)?;
        println!("{}", seeded.summary());
        std::process::exit(seeded.code());
    }
    if let Some((name, file)) = args.put_bin {
        let store = hub::share::from_env()
            .context("hub share put-bin needs HUB_STORE_URL and HUB_STORE_TOKEN")?;
        let stored = hub::bin_upload::run(&store, &name, &file)?;
        println!("stored {name}: {stored} bytes");
        return Ok(());
    }
    if let Some((runner, machine)) = args.mint {
        return hub::mint::run(&runner, &machine);
    }
    if args.local {
        // It outlives the folder a cloud session started it in, and mem run
        // from a deleted one fails.
        if let Some(home) = std::env::var_os("HOME") {
            std::env::set_current_dir(home).context("the local hub works from HOME")?;
        }
        return run_local(args.port.unwrap_or(local::PORT));
    }
    if args.pair && args.web {
        // A shell has none of hub-local's settings: what the environment
        // lacks comes from its env file.
        let file = local_env(&config::config_home()?.join("hub/local.env"));
        let lookup = |name: &str| std::env::var(name).ok().or_else(|| file.get(name).cloned());
        let store = hub::share::from_lookup(lookup)
            .context("hub pair --web needs HUB_STORE_URL and HUB_STORE_TOKEN")?;
        // The store's name admits only machines; a browser opens the link
        // on the hub web's.
        let web = lookup("HUB_WEB_URL")
            .filter(|v| !v.trim().is_empty())
            .context("hub pair --web needs HUB_WEB_URL, the hub web's address")?;
        println!("{}", store.pair_link(web.trim())?);
        return Ok(());
    }
    let config_path = match args.config {
        Some(path) => path,
        None => config::default_path()?,
    };
    let config = config::load_or_create(&config_path)?;
    let port = args.port.unwrap_or(config.port);
    if args.pair {
        return pair_device(&config, port);
    }

    // Loopback only. Exposure is `tailscale serve`'s job, and a bind
    // to 0.0.0.0 would put this on every café network the laptop joins.
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("binding 127.0.0.1:{port}"))?;
    let bound = listener.local_addr()?;

    // The start line is a contract with the tests: they read the port off it,
    // which is what makes `--port 0` usable and keeps a test off port 8787.
    println!("hub listening on {bound}");
    std::io::stdout().flush()?;

    let mcp = mcp_listener(&config)?;
    let mem_binary = config.mem_binary.clone();
    let hub_binary = config.hub_binary.clone();
    let app = Arc::new(App::new(config, bound.port(), hub::machine_name()));

    // mem's MCP endpoint, for the tunnel. Its own handler: the Access token
    // is its guard, so the pages' pairing and origin checks never see it.
    if let Some((listener, access)) = mcp {
        let mcp = Mcp::new(access, Arc::clone(&app.mem), mem_binary, hub_binary);
        std::thread::Builder::new()
            .name("hub-mcp".to_string())
            .spawn(move || http::serve(listener, move |request| mcp.handle(request)))
            .context("starting the mcp listener")?;
    }

    // A doorbell that cannot start is a doorbell that does not ring; it is
    // not a reason to refuse to serve the page.
    match Doorbell::from_app(&app) {
        Ok(doorbell) => {
            let mem = Arc::clone(&app.mem);
            std::thread::Builder::new()
                .name("hub-doorbell".to_string())
                .spawn(move || doorbell.run(mem))
                .context("starting the doorbell thread")?;
        }
        Err(e) => eprintln!("hub: doorbell disabled: {e:#}"),
    }

    http::serve(listener, move |request| app.handle(request))
}

/// Binds `mcp_port` on loopback and prints the second start line, the one
/// the tests read the port off. Without both Access keys there is nothing to
/// check a token against, so the endpoint stays shut rather than open.
fn mcp_listener(config: &Config) -> Result<Option<(TcpListener, Access)>> {
    let Some(port) = config.mcp_port else {
        return Ok(None);
    };
    let (Some(aud), Some(team)) = (&config.access_aud, &config.access_team) else {
        eprintln!("hub: mcp disabled: mcp_port needs access_aud and access_team");
        return Ok(None);
    };
    // The connector is optional and the tailnet pages are not: a port
    // someone else holds shuts the connector, never the hub.
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("hub: mcp disabled: binding 127.0.0.1:{port}: {e}");
            return Ok(None);
        }
    };
    println!("mcp listening on {}", listener.local_addr()?);
    std::io::stdout().flush()?;
    Ok(Some((listener, Access::new(aud, team))))
}

/// `hub local`: the peer port and mem's socket, 0600. Loopback only, like the
/// web hub: tailnet peers arrive through `tailscale serve --tcp` on a device
/// and through userspace Tailscale's own forwarding in a cloud VM, so the port
/// never faces a café network. The peer token still guards it.
fn run_local(port: u16) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let tokens = local::token_from_env()?;
    let cloud = tokens.cloud();
    http::allow_answer_uploads();
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("binding 127.0.0.1:{port}"))?;
    let socket_path = local::socket_path()?;
    if let Some(dir) = socket_path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let socket = bind_socket(&socket_path)?;
    std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("closing {} to this user", socket_path.display()))?;

    // The tests read the port off this line, as off the web hub's.
    println!("local hub listening on {}", listener.local_addr()?);
    println!("local hub socket {}", socket_path.display());
    std::io::stdout().flush()?;

    let machine = hub::machine_name();
    let host = local::host(&machine, listener.local_addr()?.port());
    // A machine without the Slack tokens still passes answers between hubs.
    let slack = match hub::slack::Slack::from_env(tokens.cloud()) {
        Ok(slack) => slack.map(Arc::new),
        Err(e) => {
            eprintln!("hub: local: Slack is off: {e:#}");
            None
        }
    };
    // Sharing only with both set: a test that names neither never reaches
    // the real store.
    let store = hub::share::from_env();
    let nudger = machine.clone();
    let nudge_bell = slack.clone();
    let local = Arc::new(
        local::Local::new(machine, host.clone(), tokens, slack.clone()).with_store(store.clone()),
    );
    {
        let local = Arc::clone(&local);
        std::thread::Builder::new()
            .name("hub-learn".to_string())
            .spawn(move || local.learn_from_peers())
            .context("starting the question catch-up")?;
    }
    {
        let local = Arc::clone(&local);
        std::thread::Builder::new()
            .name("hub-sweep".to_string())
            .spawn(move || local.sweep())
            .context("starting the answered-question sweep")?;
    }
    std::thread::Builder::new()
        .name("hub-tabs".to_string())
        .spawn(|| hub::device::sweep_sessions())
        .context("starting the browser session sweep")?;
    let notice = slack.clone();
    // The stall bell posts to Slack too, store or none.
    let bell = slack.clone();
    if cloud && slack.is_some() {
        // Slack hands a tap to any open socket; a hub without the device
        // token could not pass another machine's tap on, and must not take it.
        eprintln!("hub: local: a cloud session opens no Slack socket; taps reach the devices");
    }
    if let Some(slack) = slack.filter(|_| !cloud) {
        let local = Arc::clone(&local);
        let replies = Arc::clone(&local);
        let catch_up = Arc::clone(&local);
        let reader = Arc::clone(&slack);
        std::thread::Builder::new()
            .name("hub-slack".to_string())
            // Each tap and reply on a thread of its own: a peer that is slow
            // to answer must not hold up the acks of the envelopes behind it.
            .spawn(move || {
                slack.listen(
                    move |tap| {
                        let local = Arc::clone(&local);
                        std::thread::spawn(move || local.on_tap(tap));
                    },
                    move |event| {
                        let (local, reader) = (Arc::clone(&replies), Arc::clone(&reader));
                        std::thread::spawn(move || {
                            if let Some(reply) = reader.reply(&event) {
                                local.on_reply(reply);
                            }
                        });
                    },
                )
            })
            .context("starting the Slack socket")?;
        std::thread::Builder::new()
            .name("hub-slack-catch-up".to_string())
            .spawn(move || catch_up.catch_up_replies())
            .context("starting the Slack catch-up")?;
    }
    let sharing = store.is_some();
    if let Some(store) = store {
        let kick = local.kick();
        let applied = Arc::clone(&local);
        hub::share::when_applied(move || applied.nudge());
        let (reads, offers) = (Arc::clone(&local), Arc::clone(&local));
        hub::share::when_routed(move || reads.route_now(), move |r| offers.offer_route(r));
        std::thread::Builder::new()
            .name("hub-share".to_string())
            .spawn(move || hub::share::run(store, kick, notice))
            .context("starting the sharing socket")?;
    }
    // A parked cloud thread wakes on a message only, which the mini sends.
    // It goes by the machine name its items are stamped with, not the
    // runner name, so it needs no tailnet.
    std::thread::Builder::new()
        .name("hub-nudge".to_string())
        .spawn(move || hub::nudge::run(&nudger, nudge_bell))
        .context("starting the nudge")?;
    // The runs of this machine, under its runner name: without one no run
    // here could be matched to its report. tailscale may not answer yet
    // when the unit starts, so the name is asked again until it does,
    // rather than the jobs going missing for the process's whole life.
    // A parked session's answers may come with no network at all, from the
    // popup or `mem answer` here, so the parked check and the rings need no
    // store; the report and the commands do.
    let hub_host = host.clone();
    std::thread::Builder::new()
        .name("hub-runs".to_string())
        .spawn(move || {
            let name = hub::fleet::wait_for_runner_name();
            if sharing {
                hub::runs::start(name.clone());
                let report = name.clone();
                if let Err(e) = std::thread::Builder::new()
                    .name("hub-report".to_string())
                    .spawn(move || hub::fleet::run(report))
                {
                    eprintln!("hub: starting the machine report: {e}");
                }
            }
            // The stall bell watches amx, and a cloud session has none:
            // the thread is its run.
            let stalls = name.clone();
            if hub::fleet::cloud_session().is_none()
                && let Err(e) = std::thread::Builder::new()
                    .name("hub-stalls".to_string())
                    .spawn(move || hub::stalls::run(stalls, hub_host, bell))
            {
                eprintln!("hub: starting the stall bell: {e}");
            }
            hub::parked::run(name)
        })
        .context("starting this machine's runs")?;
    let for_mem = Arc::clone(&local);
    std::thread::Builder::new()
        .name("hub-local-socket".to_string())
        .spawn(move || http::serve_unix(socket, move |request| for_mem.mem(request)))
        .context("starting the local socket")?;
    http::serve(listener, move |request| local.peer(request))
}

/// `hub ping`: prints the machine name another local hub answers with.
fn ping(target: &str) -> Result<()> {
    let tokens = local::token_from_env()?;
    let (status, body) = local::request(target, "GET", "/ping", tokens.send(), b"")?;
    if status != 200 {
        anyhow::bail!("{target} answered {status}: {}", body.trim());
    }
    println!("{}", body.trim());
    Ok(())
}

/// A socket left by the last run is removed first; the new one is 0660, so
/// the group the directory names is who may connect.
fn bind_socket(path: &std::path::Path) -> Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;

    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
    }
    let listener =
        UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))
        .with_context(|| format!("opening {} to its group", path.display()))?;
    Ok(listener)
}

/// `hub pair`: writes a code, prints its link, and waits for a device to
/// spend it or for it to expire.
/// The `KEY=VALUE` lines of an env file such as hub-local's, none when it
/// cannot be read.
fn local_env(path: &std::path::Path) -> std::collections::HashMap<String, String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_string(), value.to_string()))
        .collect()
}

fn pair_device(config: &Config, port: u16) -> Result<()> {
    let code = pair::new_code()?;
    let expires_ms = jiff::Timestamp::now().as_millisecond() + pair::CODE_TTL.as_millis() as i64;
    pair::add_code(&pair::pair_path()?, &code, expires_ms)?;
    let base = pair::base_url(config, port, &hub::machine_name());
    println!("Open on the device, within 10 minutes:");
    println!("  {}", pair::link(&base, &code));
    std::io::stdout().flush()?;
    match pair::wait(&code, expires_ms)? {
        Some(device) => {
            println!("✓ paired: {device} (cookie for 1 year)");
            Ok(())
        }
        None => {
            eprintln!("the code expired; run hub pair again");
            std::process::exit(1);
        }
    }
}
