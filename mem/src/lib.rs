//! `mem` — the system of record for AI workflow state.
//!
//! Files in `~/.local/share/mem/store` are the source of truth; the SQLite
//! index in `~/.cache/mem` is disposable and rebuildable from them.

pub mod app;
pub mod atomic;
pub mod cli;
pub mod digest;
pub mod exit;
pub mod git;
pub mod hooks;
pub mod ids;
pub mod index;
pub mod item;
pub mod lint;
pub mod localhub;
pub mod maint;
pub mod paths;
pub mod plancost;
pub mod project;
pub mod questions;
pub mod records;
pub mod remote;
pub mod search;
pub mod sections;
pub mod session;
pub mod share;
pub mod store;
pub mod sync;
pub mod timefmt;
pub mod verbs;
pub mod write;

/// Runs one invocation and returns its exit code. Errors are printed once, on
/// stderr, and turned into the exit code they carry.
pub fn run(cli: cli::Cli) -> i32 {
    match dispatch(&cli) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("mem: {err}");
            exit::code_of(&err)
        }
    }
}

/// The id `context --brief` counts batches under; an empty flag is none.
fn with_session(app: app::App, flag: &Option<String>) -> app::App {
    match flag.as_deref().and_then(session::nonempty) {
        Some(id) => app::App {
            session_id: Some(id),
            ..app
        },
        None => app,
    }
}

fn dispatch(cli: &cli::Cli) -> anyhow::Result<i32> {
    let Some(command) = &cli.command else {
        eprintln!("mem: no command given — try `mem --help`");
        return Ok(exit::USAGE);
    };
    let app = app::App::new(cli)?;
    // The hub's own share commands never import: they run outside any checkout.
    if !matches!(command, cli::Command::Share { .. })
        && let Err(e) = share::import(
            &app.dirs.share_db(),
            &app.store.root,
            &app.machine,
            &app.cwd,
        )
    {
        eprintln!("mem: {} left in place: {e}", share::OUTBOX_FILE);
    }
    match command {
        cli::Command::Context {
            project,
            full,
            budget,
            brief,
            hook_json,
            session_id,
        } => {
            let app = with_session(app, session_id);
            let app = if project.is_some() {
                app::App {
                    project: project.clone(),
                    ..app
                }
            } else {
                app
            };
            verbs::context(&app, *full, *budget, *brief, *hook_json)
        }
        cli::Command::Precompact { hook_json: _ } => hooks::precompact(&app),
        cli::Command::StopHook { session_id } => hooks::stop(&with_session(app, session_id)),
        cli::Command::Search {
            query,
            kind,
            r#type,
            limit,
            min_score,
        } => match (query.as_deref(), kind.as_deref()) {
            (Some(query), kind) => {
                verbs::search_verb(&app, query, kind, r#type.as_deref(), *limit, *min_score)
            }
            // No query and a kind: the kind, newest first, the way `mem log
            // --kind` lists it, so a kind can be listed without inventing a query.
            (None, Some(kind)) => verbs::log(
                &app,
                None,
                *limit,
                None,
                Some(kind),
                r#type.as_deref(),
                true,
            ),
            (None, None) => Err(exit::usage(
                "search takes a query, or --kind <kind> to list that kind newest first",
            )),
        },
        cli::Command::List => Err(exit::usage(
            "mem has no list: `mem log` lists recent entries, `mem search <query>` finds items, \
             `mem search --kind <kind>` lists one kind",
        )),
        cli::Command::Show { ids } => verbs::show(&app, ids),
        cli::Command::Projects => verbs::projects(&app),
        cli::Command::Project { command } => match command {
            cli::ProjectCommand::Current => verbs::project_current(&app),
            cli::ProjectCommand::Add { subdir, name } => {
                verbs::project_add(&app, subdir, name.as_deref())
            }
            cli::ProjectCommand::Set { command } => match command {
                cli::ProjectSetCommand::Verify { cmd } => verbs::project_set(&app, "verify", cmd),
                cli::ProjectSetCommand::HygieneExempt { globs } => {
                    verbs::project_set(&app, "hygiene_exempt", globs)
                }
                cli::ProjectSetCommand::LandCi { file } => {
                    verbs::project_set(&app, "land_ci", file)
                }
                cli::ProjectSetCommand::Device { device } => verbs::project_device(&app, device),
                cli::ProjectSetCommand::CloudSecrets { lines } => {
                    verbs::project_cloud_secrets(&app, lines)
                }
                cli::ProjectSetCommand::Stage { stage } => verbs::project_stage(&app, stage),
                cli::ProjectSetCommand::Remote { url } => verbs::project_set(&app, "remote", url),
                cli::ProjectSetCommand::Paused { who } => verbs::project_pause(&app, who),
                cli::ProjectSetCommand::Runner {
                    machine,
                    id,
                    milestone,
                    account,
                } => verbs::project_runner(
                    &app,
                    machine,
                    id,
                    milestone.as_deref(),
                    account.as_deref(),
                ),
                cli::ProjectSetCommand::Parallel { value } => {
                    verbs::project_set(&app, "parallel", value)
                }
                cli::ProjectSetCommand::Wide { value } => verbs::project_set(&app, "wide", value),
                cli::ProjectSetCommand::Share => verbs::project_share(&app),
                cli::ProjectSetCommand::Cloud { .. } => Err(exit::usage(
                    "the Claude Project carries every cloud run: type \"Run the next milestone \
of <project>.\" in the project's Claude Project; `mem project unset cloud` clears an old setting"
                        .to_string(),
                )),
            },
            cli::ProjectCommand::Rename { name } => verbs::project_rename(&app, name),
            cli::ProjectCommand::Delete { project, yes } => {
                verbs::project_delete(&app, project, *yes)
            }
            cli::ProjectCommand::Unset { key, milestone } => {
                verbs::project_unset(&app, key.stored(), milestone.as_deref())
            }
            cli::ProjectCommand::Worktree { path, clear } => {
                verbs::project_worktree(&app, path.as_deref(), *clear)
            }
        },
        cli::Command::Save {
            text,
            kind,
            r#type,
            title,
            tags,
            supersedes,
        } => verbs::save(
            &app,
            kind,
            text,
            verbs::SaveMeta {
                title: title.as_deref(),
                r#type: r#type.as_deref(),
                tags,
                supersedes: supersedes.as_deref(),
            },
        ),
        cli::Command::Log {
            text,
            limit,
            since,
            kind,
            r#type,
        } => verbs::log(
            &app,
            text.as_deref(),
            *limit,
            since.as_deref(),
            kind.as_deref(),
            r#type.as_deref(),
            false,
        ),
        cli::Command::Handoff { set, stdin, title } => {
            verbs::handoff(&app, set.as_deref(), *stdin, title.as_deref())
        }
        cli::Command::Reindex { full } => verbs::reindex(&app, *full),
        cli::Command::Snapshot => verbs::snapshot(&app),
        cli::Command::Prune { apply } => verbs::prune(&app, apply),
        cli::Command::Sync => verbs::sync(&app),
        cli::Command::Share { command } => verbs::share(&app, command),
        cli::Command::Doctor { fix } => verbs::doctor(&app, *fix),
        cli::Command::Ask {
            question,
            options,
            option,
            recommend,
            audience,
            attach,
        } => verbs::ask(
            &app,
            question,
            &verbs::choices(options, option)?,
            recommend.as_deref(),
            *audience,
            attach,
        ),
        cli::Command::Questions {
            pending,
            all_projects,
            audience,
            wait,
            timeout,
        } => verbs::questions(
            &app,
            *pending,
            *all_projects,
            *audience,
            wait.as_deref(),
            timeout,
        ),
        cli::Command::Answer {
            id,
            text,
            option,
            by,
            supersedes,
            screenshot,
        } => verbs::answer(
            &app,
            id,
            text.as_deref(),
            option.as_deref(),
            by.as_deref(),
            supersedes.as_deref(),
            screenshot,
        ),
        cli::Command::Decide { text, by, replaces } => {
            records::decide(&app, text, by.as_str(), replaces.as_deref())
        }
        cli::Command::Evidence { command } => match command {
            cli::EvidenceCommand::Add { task, file, note } => {
                records::evidence_add(&app, task, file, note)
            }
            cli::EvidenceCommand::List => records::evidence_list(&app),
            cli::EvidenceCommand::Cat { id } => records::evidence_cat(&app, id),
        },
        cli::Command::Finding { command } => match command {
            cli::FindingCommand::Add {
                milestone,
                step,
                text,
                evidence,
            } => records::finding_add(&app, milestone, step, text, evidence.as_deref()),
            cli::FindingCommand::List { open, milestone } => {
                records::finding_list(&app, *open, milestone.as_deref())
            }
            cli::FindingCommand::Close { id, by } => records::finding_close(&app, id, by),
        },
        cli::Command::Raw { command } => match command {
            cli::RawCommand::Add { source } => records::raw_add(&app, source),
            cli::RawCommand::Cat { id } => records::raw_cat(&app, id),
        },
        cli::Command::Brief { set } => records::brief(&app, set.as_deref()),
        cli::Command::Idea { text } => records::idea(&app, text),
        cli::Command::Tell { text } => records::tell(&app, text),
        cli::Command::Wiki {
            slug,
            rebuild,
            stdin,
            sections,
            note,
            base,
        } => verbs::wiki(
            &app,
            slug.as_deref(),
            *stdin,
            *sections,
            note.as_deref(),
            *rebuild,
            base.as_deref(),
        ),
        cli::Command::Plan {
            slug,
            set_file,
            stdin,
            clear,
            tick,
            list,
        } => verbs::plan(
            &app,
            verbs::PlanArgs {
                slug: slug.as_deref(),
                set_file: set_file.as_deref(),
                stdin: *stdin,
                clear: *clear,
                tick: tick.as_deref(),
                list: *list,
            },
        ),
        cli::Command::Roadmap {
            set_file,
            stdin,
            clear,
            tick,
            untick,
            status,
        } => verbs::roadmap(
            &app,
            verbs::RoadmapArgs {
                set_file: set_file.as_deref(),
                stdin: *stdin,
                clear: *clear,
                tick: tick.as_deref(),
                untick: untick.as_deref(),
                status: status.as_ref().map(Option::as_deref),
            },
        ),
    }
}
