//! `workflow` -- hygiene checks and the git hooks that run them.
//!
//!   workflow hygiene         agent files and process references in a repo
//!   workflow lint-msg        check a commit message, branch name or PR body
//!   workflow hook            the body of a git hook stub
//!   workflow install         write the embedded skills, agents and hook stubs
//!   workflow go              start the orchestrator for a project's next milestone
//!   workflow turn            take, give or test in the walk turn of a parallel project
//!   workflow switch          move this machine's memory onto the Cloudflare store
//!
//! Exit codes are a contract; `workflow help` prints them.
//!
//! Process state lives in mem, never in the repo. Everything here is driven by
//! git and mem, so it works the same under any agent runtime.

pub mod check;
pub mod claim;
pub mod cli;
pub mod cloud;
pub mod device;
pub mod embedded;
pub mod exit;
pub mod fmt_staged;
pub mod gitcmd;
pub mod go;
pub mod group;
pub mod guard;
pub mod guard_bash;
pub mod hook;
pub mod hygiene;
pub mod install;
pub mod land;
pub mod landed;
pub mod lint;
pub mod lint_staged;
pub mod machine;
pub mod mask;
pub mod memcli;
pub mod parallel;
pub mod paths;
pub mod pause;
pub mod project_new;
pub mod release;
pub mod room;
pub mod route;
#[cfg(test)]
mod scratch;
pub mod shell;
pub mod shopify;
pub mod suite_hook;
pub mod switch;
pub mod touched_tests;
pub mod turn;
pub mod wait;
pub mod walked;
pub mod watch;
pub mod worktree;

use clap::Parser;

use cli::{CheckAction, ClaimAction, Cli, Command};

/// Everything the commands say to a human goes to stderr, prefixed, so stdout
/// stays the answer.
pub fn warn(msg: impl AsRef<str>) {
    eprintln!("workflow: {}", msg.as_ref());
}

/// `help`, no command and an unknown command are answered here rather than by
/// clap: their output and their exit codes are part of the contract.
pub fn main(argv: Vec<String>) -> i32 {
    match argv.get(1).map(String::as_str) {
        None => {
            print!("{}", cli::USAGE);
            return exit::USAGE;
        }
        Some("help") | Some("-h") | Some("--help") => {
            print!("{}", cli::USAGE);
            return exit::OK;
        }
        _ => {}
    }

    let cli = match Cli::try_parse_from(&argv) {
        Ok(c) => c,
        Err(e) => {
            // Only a command clap does not know is answered here. An option it
            // does not know belongs to a command that was spelled right, and
            // clap's own message names the option; blaming argv[1] would send
            // the reader to check the one thing that was correct.
            let unknown = e.kind() == clap::error::ErrorKind::InvalidSubcommand;
            if unknown && !argv[1].starts_with('-') {
                warn(format!("unknown command: {}", argv[1]));
                eprint!("{}", cli::USAGE);
                return exit::USAGE;
            }
            // Anything else clap has an opinion about -- --help, --version, a
            // missing value -- it prints itself, with its own exit code.
            let _ = e.print();
            return if e.use_stderr() {
                exit::USAGE
            } else {
                exit::OK
            };
        }
    };

    run(cli)
}

pub fn run(cli: Cli) -> i32 {
    match cli.command {
        Command::LintMsg { msgfile, string } => {
            lint::cmd_lint_msg(msgfile.as_deref(), string.as_deref())
        }
        Command::Hygiene {
            staged,
            tree,
            history,
            message,
            string,
            path,
            json,
            fix,
        } => hygiene::cmd_hygiene(
            hygiene::Scope {
                staged,
                tree,
                history,
                message: message.as_deref(),
                string: string.as_deref(),
            },
            path.as_deref(),
            json,
            fix,
        ),
        Command::Guard { check } => match check.as_str() {
            "bash" => guard_bash::cmd_guard_bash(),
            "edit" => guard_bash::cmd_guard_edit(),
            "agent" => guard_bash::cmd_guard_agent(),
            _ => guard::cmd_guard_pnpm(),
        },
        Command::Mask => mask::cmd_mask(),
        Command::Worktree { action } => match action.as_str() {
            "remove" => worktree::cmd_worktree_remove(),
            _ => worktree::cmd_worktree_create(),
        },
        Command::Hook { name, stub, args } => hook::cmd_hook(&name, stub.as_deref(), &args),
        Command::Install => install::cmd_install(),
        Command::Land => land::cmd_land(),
        Command::Turn { action } => turn::cmd_turn(&action),
        Command::Claim {
            action: ClaimAction::Give { milestone },
        } => parallel::cmd_claim_give(&milestone),
        Command::WaitAnswer { ids } => wait::cmd_wait(&ids),
        Command::Watch { quiet, paths } => watch::cmd_watch(&quiet, &paths),
        Command::TouchedTests { since } => touched_tests::cmd_touched_tests(&since),
        Command::ProjectText { project } => cloud::cmd_project_text(project.as_deref()),
        Command::ProjectNew { project } => project_new::cmd_project_new(project.as_deref()),
        Command::CloudSetup { bootstrap } => cloud::cmd_cloud_setup(bootstrap),
        Command::CloudSwitch { store } => cloud::cmd_cloud_switch(&store),
        Command::Go {
            project,
            milestone,
            model,
            effort,
            beside,
            wide,
            dry_run,
            cloud,
            print,
        } => {
            let opts = go::Options {
                project: project.as_deref(),
                milestone: milestone.as_deref(),
                model: model.as_deref().unwrap_or(go::DEFAULT_MODEL),
                effort: effort.as_deref().unwrap_or(go::DEFAULT_EFFORT),
                beside,
                wide,
            };
            // A dry run of a cloud start prints its prompt and starts nothing.
            if cloud {
                return cloud::cmd_go_cloud(&opts, print, dry_run);
            }
            go::cmd_go(&opts, dry_run)
        }
        Command::Plan {
            project,
            cloud: _,
            print,
        } => cloud::cmd_plan_cloud(project.as_deref(), print),
        Command::Pause { project, by } => pause::cmd_pause(&project, by.as_deref()),
        Command::Unpause { project } => pause::cmd_unpause(&project),
        Command::Route { to } => route::cmd_route(to.as_deref()),
        Command::Device { args } => device::cmd_device(&args),
        Command::Shopify { verb, name } => shopify::cmd_shopify(&verb, &name),
        Command::Switch { store } => switch::cmd_switch(&store),
        Command::Check {
            action: CheckAction::Add { heading },
        } => check::cmd_check_add(&heading),
        Command::Check {
            action: CheckAction::Refill,
        } => check::cmd_check_refill(),
        Command::Release { milestone, dry_run } => release::cmd_release(&milestone, dry_run),
    }
}
