//! `GET /`: every project with its stage and progress, then the questions
//! waiting on the owner.
//!
//! The hub runs one `mem` at a time, so this page reads nothing per question
//! and nothing per project: `projects --json` carries each project's summary
//! and `questions --json` each question's whole body.

use serde_json::Value;

use crate::host::{Fleet, Kind, NoMachine, Saved};
use crate::html::{self, Banner, esc};
use crate::http::Response;
use crate::live::{self, CloudRun, CloudState, Run, Runner, Stand};
use crate::mem::{Mem, Outcome, Source};
use crate::model::{self, list_fault};
use crate::page_questions::{pending_block, question_row};
use crate::pages::{PageCtx, page_shell};

/// What keeps the page live: every 5 s it asks `/api/stamp` whether what
/// home shows has changed, and reloads only then, and only while no field
/// has focus or text, and no text is selected, so a reload never moves the
/// page from under an answer being written or a word being picked. `{stamp}`
/// is the stamp this page was drawn from.
fn reload_script(stamp: &str) -> String {
    format!(
        "<script>(function(){{var s=\"{stamp}\";setInterval(function(){{\
         fetch('/api/stamp').then(function(r){{return r.json();}}).then(function(d){{\
         if(d.stamp===s)return;\
         var a=document.activeElement;\
         if(a&&/^(TEXTAREA|INPUT|SELECT)$/.test(a.tagName))return;\
         if(String(window.getSelection())!=='')return;\
         var f=document.querySelectorAll('textarea,input:not([type=hidden])');\
         for(var i=0;i<f.length;i++){{if(f[i].value)return;}}\
         location.reload();}}).catch(function(){{}});}},5000);}})();</script>\n"
    )
}

/// A stamp of what home draws: its two reads and the route, hashed. The
/// ages on the page move with the clock, not with the reads, so they leave it
/// alone.
pub fn stamp(mem: &dyn Source, route: &Saved) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    route.hash(&mut hasher);
    for read in [mem.projects(), mem.questions()] {
        match &*read {
            Outcome::Json(doc) => doc.to_string().hash(&mut hasher),
            Outcome::Absent => "absent".hash(&mut hasher),
            Outcome::Broken(why) => why.hash(&mut hasher),
        }
    }
    format!("{:016x}", hasher.finish())
}

/// One project's row on the front page.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectSummary {
    pub name: String,
    pub stage: &'static str,
    pub roadmap_status: Option<String>,
    /// Whether this machine has a checkout of it, which `workflow go`
    /// needs.
    pub checked_out: bool,
    /// The open milestone's slug, while a roadmap has one.
    pub milestone: Option<String>,
    /// Milestones ticked on the roadmap, and in all.
    pub milestones: (u64, u64),
    /// The current plan's slug, which can be an earlier milestone's.
    pub plan_slug: Option<String>,
    /// Tasks ticked in the current plan, and in all.
    pub tasks: (u64, u64),
    /// RFC 3339, the newest item's time.
    pub last_activity: Option<String>,
    /// When and by whom the project was paused, while it is.
    pub paused: Option<String>,
    /// The machine whose local hub carries the project's milestones to the
    /// cloud (`mem project set cloud`).
    pub cloud: Option<String>,
    /// The machine and amx id `workflow go` last started it with.
    pub runner: Option<Runner>,
    /// RFC 3339, when the latest handoff was written.
    pub handoff_at: Option<String>,
    /// RFC 3339, when a cloud machine last wrote to the project.
    pub cloud_write_at: Option<String>,
    /// The first line of the running milestone's own latest handoff in a
    /// parallel project, empty when it has none. When one agent runs several
    /// and any of them is parked, each has that parked handoff: the agent
    /// waits, so they all do. None in any other project, whose one handoff mem
    /// is asked for.
    pub own_handoff: Option<String>,
    /// The milestones a parallel project runs while it runs several, each as
    /// the summary of a project that runs it alone. Empty otherwise: a
    /// milestone that runs alone is what the fields above describe.
    pub runs: Vec<ProjectSummary>,
}

impl ProjectSummary {
    /// Whether one agent runs both: the same id on the same machine.
    fn same_agent(&self, other: &ProjectSummary) -> bool {
        match (&self.runner, &other.runner) {
            (Some(a), Some(b)) => (&a.machine, &a.id) == (&b.machine, &b.id),
            _ => false,
        }
    }

    /// Each run of the project: the several it has, or its one.
    pub fn each_run(&self) -> &[ProjectSummary] {
        match self.runs.is_empty() {
            true => std::slice::from_ref(self),
            false => &self.runs,
        }
    }

    /// The milestone this is the run of in a parallel project, which names
    /// it wherever others may run beside it.
    pub fn own_milestone(&self) -> Option<&str> {
        let parallel = self.own_handoff.is_some() && self.runner.is_some();
        self.milestone.as_deref().filter(|_| parallel)
    }

    /// The milestones mem lists as running in a parallel project.
    pub fn running_here(&self) -> impl Iterator<Item = &ProjectSummary> {
        self.each_run()
            .iter()
            .filter(|run| run.own_milestone().is_some())
    }
}

pub fn get(ctx: &PageCtx) -> Response {
    let site = ctx.site;
    let banner = Banner::from_query(&ctx.request.query);
    let now_ms = site.now.as_millisecond();
    Response::html(render(
        site.mem,
        site.host.fleet(),
        &site.host.route(),
        site.siblings,
        site.machine,
        now_ms,
        &banner,
        ctx.pair_notice().as_deref(),
        &site.tz,
        site.routes,
        site.poll,
    ))
}

/// Every project, from the one `projects --json` read.
pub fn project_summaries(mem: &dyn Source) -> Vec<ProjectSummary> {
    mem.projects()
        .rows("projects")
        .iter()
        .map(summary_of)
        .collect()
}

/// One `projects --json` row. A parallel project's milestones run side by
/// side, each with a runner, a checklist and a handoff of its own: one that
/// runs alone reads as a serial project's, and several are listed in `runs`.
pub fn summary_of(row: &Value) -> ProjectSummary {
    let mut project = plain_summary(row);
    if row["parallel"] != true {
        return project;
    }
    // The runner and the checklist it had before it was set parallel stay on
    // record, and neither is a milestone running now.
    project.runner = None;
    project.plan_slug = None;
    project.tasks = (0, 0);
    if project.stage == "dogfooding" {
        project.stage = "execution";
    }
    project.own_handoff = Some(String::new());
    let mut runs: Vec<ProjectSummary> = row["runners"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| one_run(&project, run))
        .collect();
    let parked: Vec<ProjectSummary> = runs
        .iter()
        .filter(|run| matches!(&run.own_handoff, Some(own) if live::parked(run, own)))
        .cloned()
        .collect();
    for run in &mut runs {
        if let Some(park) = parked.iter().find(|park| park.same_agent(run)) {
            run.own_handoff = park.own_handoff.clone();
            run.handoff_at = park.handoff_at.clone();
        }
    }
    match runs.len() {
        0 => project,
        1 => runs.remove(0),
        _ => ProjectSummary { runs, ..project },
    }
}

/// `project` as if the milestone of `run`, a row of its `runners`, were the
/// only one. None for a landed one, whose runner its machine has yet to
/// clear, and for a row that names no runner.
fn one_run(project: &ProjectSummary, run: &Value) -> Option<ProjectSummary> {
    if run["landed"] == true {
        return None;
    }
    let runner: Runner = serde_json::from_value(run.clone()).ok()?;
    let slug = runner.milestone.clone()?;
    let tasks = (count(run, "plan_ticked"), count(run, "plan_total"));
    Some(ProjectSummary {
        stage: match project.stage {
            "execution" if tasks.1 > 0 && tasks.0 == tasks.1 => "dogfooding",
            stage => stage,
        },
        milestone: Some(slug.clone()),
        plan_slug: Some(slug),
        tasks,
        runner: Some(runner),
        handoff_at: text(run, "handoff_at"),
        own_handoff: Some(text(run, "handoff").unwrap_or_default()),
        ..project.clone()
    })
}

fn plain_summary(row: &Value) -> ProjectSummary {
    ProjectSummary {
        name: text(row, "name").unwrap_or_default(),
        stage: lifecycle_stage(row),
        roadmap_status: text(row, "roadmap_status"),
        checked_out: row["checkouts"]
            .as_array()
            .is_some_and(|dirs| !dirs.is_empty()),
        milestone: text(row, "milestone"),
        plan_slug: text(row, "plan_slug"),
        milestones: (
            count(row, "milestones_done"),
            count(row, "milestones_total"),
        ),
        tasks: (count(row, "plan_ticked"), count(row, "plan_total")),
        last_activity: text(row, "last_activity"),
        paused: text(row, "paused"),
        cloud: text(row, "cloud"),
        runner: serde_json::from_value(row["runner"].clone()).ok(),
        handoff_at: text(row, "handoff_at"),
        cloud_write_at: text(row, "cloud_write_at"),
        own_handoff: None,
        runs: Vec::new(),
    }
}

/// The lifecycle stage of one `projects --json` row. mem stores no stage, so
/// the hub works it out from what the summary holds. A roadmap with every
/// milestone ticked is done whatever status it stores, so a finished one
/// never reads as a milestone still being built.
pub fn lifecycle_stage(row: &Value) -> &'static str {
    let total = count(row, "milestones_total");
    if total > 0 && count(row, "milestones_done") == total {
        return "done";
    }
    match row["roadmap_status"].as_str() {
        Some("draft") => "planning",
        Some("approved") => {
            // The current plan is the open milestone's and every task in it
            // is ticked: the milestone is built and waiting on its walk.
            let open = row["milestone"].as_str();
            let total = count(row, "plan_total");
            if open.is_some()
                && open == row["plan_slug"].as_str()
                && total > 0
                && count(row, "plan_ticked") == total
            {
                "dogfooding"
            } else {
                "execution"
            }
        }
        // Statuses an older roadmap may still store.
        Some("maintenance" | "done") => "done",
        _ => {
            let has = |key: &str| row[key].as_bool().unwrap_or(false);
            if has("has_spec") {
                "spec"
            } else if has("has_research_summary") {
                "grilling"
            } else if has("has_research") {
                "research"
            } else {
                "brief"
            }
        }
    }
}

/// The whole page.
// Each argument is one thing the page draws; a struct around them would only
// move the list.
#[allow(clippy::too_many_arguments)]
pub fn render(
    mem: &dyn Source,
    agents: &dyn Fleet,
    route: &Saved,
    siblings: &[String],
    machine: &str,
    now_ms: i64,
    banner: &Banner,
    pair_notice: Option<&str>,
    tz: &jiff::tz::TimeZone,
    routes: &[Kind],
    poll: bool,
) -> String {
    let projects = project_summaries(mem);
    let questions = mem.questions();
    let mut questions_rows = questions.rows("questions");
    questions_rows.sort_by(|a, b| b["id"].as_str().cmp(&a["id"].as_str()));

    let mut body = if poll {
        reload_script(&stamp(mem, route))
    } else {
        String::new()
    };
    body.push_str("<nav class=\"pages\">\n");
    for sibling in siblings {
        if html::safe_link(sibling).is_some() {
            body.push_str(&html::outside_link(sibling, &esc(&html::label(sibling))));
            body.push('\n');
        }
    }
    body.push_str("<a href=\"/wiki\">wiki</a>\n</nav>\n");
    body.push_str(&route_header(route, routes, pair_notice));

    body.push_str(&banner_line(banner));
    // The cache answers this second read, so it spawns nothing.
    if let Some(why) =
        list_fault(&mem.projects(), "projects").or(list_fault(&questions, "questions"))
    {
        body.push_str(&html::degraded_banner(&why));
    }

    // Each project's run, from its runner and that machine's report.
    let run_of =
        |p: &ProjectSummary| live::run(p.runner.as_ref(), &p.name, p.milestone.as_deref(), agents);
    // A cloud run, which no agent reports, from its runner and handoff.
    let now = jiff::Timestamp::from_millisecond(now_ms).unwrap_or_default();
    let cloud_of = |p: &ProjectSummary| {
        live::cloud_run(p, || handoff_of(mem, p), now).map(|run| live::heard(run, agents))
    };
    let showing = |run: &Run, cloud: &Option<CloudRun>| {
        matches!(run, Run::Live(_))
            || cloud
                .as_ref()
                .is_some_and(|c| matches!(c.state, CloudState::Live | CloudState::Parked))
    };
    body.push_str("<h2>Running</h2>\n");
    let mut running = Vec::new();
    // What is not listed as running, and so gets a card.
    let mut resting: Vec<(&ProjectSummary, Run)> = Vec::new();
    for project in &projects {
        for one in project.each_run() {
            let (run, cloud) = (run_of(one), cloud_of(one));
            if showing(&run, &cloud) {
                let several = !project.runs.is_empty();
                running.push(running_line(one, cloud.as_ref(), several, tz));
            } else if project.runs.is_empty() {
                resting.push((project, run));
            }
        }
        // Several runs stand in as many states, so their card lists them all.
        if !project.runs.is_empty() {
            resting.push((project, Run::Unrun));
        }
    }
    if running.is_empty() {
        body.push_str("<p class=\"empty\">Nothing running.</p>\n");
    } else {
        body.push_str(&format!("<ul>\n{}</ul>\n", running.concat()));
    }

    body.push_str("<h2>Waiting on you</h2>\n");
    // A read that failed says so in the banner above; "Nothing waiting" then
    // could be false.
    if questions_rows.is_empty() && list_fault(&questions, "questions").is_none() {
        body.push_str("<p class=\"empty\">Nothing waiting.</p>\n");
    }
    for question in &questions_rows {
        body.push_str(&question_block(question, now_ms, pair_notice));
    }

    let waiting = |name: &str| {
        questions_rows
            .iter()
            .filter(|q| q["project"].as_str() == Some(name))
            .count()
    };
    // A project whose one run is live is listed under Running only.
    let waits = resting.iter().filter(|(p, _)| waiting(&p.name) > 0).count();
    body.push_str("<h2>Projects");
    if waits > 0 {
        body.push_str(&format!(
            " <span class=\"pill wait\">{waits} {} on you</span>",
            if waits == 1 { "waits" } else { "wait" }
        ));
    }
    body.push_str("</h2>\n");
    if resting.is_empty() {
        body.push_str("<p class=\"empty\">No projects registered.</p>\n");
    } else {
        body.push_str("<div class=\"cards\">\n");
        for (project, run) in &resting {
            // No agent ever polls as the cloud, so a cloud runner is never
            // offline.
            let away = match run {
                Run::Away(machine) if machine != "cloud" => {
                    Some(live::away(machine, &project.name, agents))
                }
                _ => None,
            };
            body.push_str(&project_card(
                project,
                waiting(&project.name),
                away.as_deref(),
                &run_list(project, agents, now),
                now_ms,
            ));
        }
        body.push_str("</div>\n");
    }

    page_shell(machine, None, &body)
}

/// `Route: Phone`, or `Route: Device (<machine>)`, then a
/// button for each route on offer posting to `/route`, the current one
/// pressed. An unpaired browser gets the pairing line in place of the buttons.
fn route_header(saved: &Saved, routes: &[Kind], pair_notice: Option<&str>) -> String {
    let name = match (saved.route, &saved.machine) {
        (Kind::Device, Some(machine)) => format!("Device ({})", esc(machine)),
        _ => "Phone".to_string(),
    };
    // The current route's button is the filled one, the other the alternative.
    let button = |value: &str, label: &str, on: bool| {
        let alt = if on { "" } else { " class=\"alt\"" };
        format!(
            "<button type=\"submit\" name=\"route\" value=\"{value}\" aria-pressed=\"{on}\"{alt}>{label}</button>\n"
        )
    };
    let controls = match pair_notice {
        Some(notice) => notice.to_string(),
        None => format!(
            "<form class=\"opt\" method=\"post\" action=\"/route\">\n{}</form>\n",
            routes
                .iter()
                .map(|kind| match kind {
                    Kind::Phone => button("phone", "Phone", saved.route == Kind::Phone),
                    Kind::Device => button("device", "Device", saved.route == Kind::Device),
                })
                .collect::<String>(),
        ),
    };
    format!("<p class=\"route\">Route: {name}</p>\n{controls}")
}

/// `POST /route`, home's two buttons. Device keeps the machine that last
/// took it; with none ever taken the route stays as it is and the banner
/// says where to take Device first.
pub fn route_post(ctx: &PageCtx) -> Response {
    let form = ctx.request.form();
    let kind = match form.get("route").unwrap_or("") {
        "phone" => Kind::Phone,
        "device" => Kind::Device,
        _ => return Response::text(400, "unknown route"),
    };
    if !ctx.site.routes.contains(&kind) {
        return Response::text(400, "unknown route");
    }
    match ctx.site.host.set_route(kind) {
        Ok(()) => Response::see_other("/"),
        Err(NoMachine) => Response::see_other(&format!("/{}", Banner::NoMachine.query())),
    }
}

/// One live project under Running: `<project> · <machine> · <milestone> ·
/// since <HH:MM>`, the time in the hub's own zone, linking to its page. A
/// cloud run names the milestone it runs, and ends ` · parked` once parked.
/// One of `several` in its project says its ticks too.
fn running_line(
    project: &ProjectSummary,
    cloud: Option<&CloudRun>,
    several: bool,
    tz: &jiff::tz::TimeZone,
) -> String {
    let mut parts = vec![project.name.clone()];
    if let Some(runner) = &project.runner {
        parts.push(runner.machine.clone());
    }
    match cloud {
        Some(cloud) => parts.push(cloud.milestone.clone()),
        None => parts.extend(project.milestone.clone()),
    }
    if several {
        parts.extend(ticks(project));
    }
    let since = project
        .runner
        .as_ref()
        .and_then(|runner| runner.since.as_deref())
        .and_then(|since| since.parse::<jiff::Timestamp>().ok());
    if let Some(since) = since {
        let zoned = since.to_zoned(tz.clone());
        parts.push(format!("since {}", zoned.strftime("%H:%M")));
    }
    if cloud.is_some_and(|cloud| cloud.state == CloudState::Parked) {
        parts.push("parked".to_string());
    }
    format!(
        "<li><a href=\"{}\">{}</a></li>\n",
        esc(&html::project_url(&project.name)),
        esc(&parts.join(" · "))
    )
}

/// `3 of 7 tasks`, once the run has a checklist.
fn ticks(run: &ProjectSummary) -> Option<String> {
    let (ticked, total) = run.tasks;
    (total > 0).then(|| format!("{ticked} of {total} tasks"))
}

/// The runs of a project that has several, a line each: its state, its
/// milestone, its machine, its agent when that runs others of them too, and
/// its ticks. Empty for any other project.
pub fn run_list(project: &ProjectSummary, agents: &dyn Fleet, now: jiff::Timestamp) -> String {
    if project.runs.is_empty() {
        return String::new();
    }
    let mut out = String::from("<ul class=\"runs\">\n");
    for run in &project.runs {
        let stand = live::stand(run, agents, now);
        let machine = match &stand {
            Stand::Away(why) => Some(why.clone()),
            _ => run.runner.as_ref().map(|r| r.machine.clone()),
        };
        let shared = project.runs.iter().filter(|r| r.same_agent(run)).count() > 1;
        let agent = run.runner.as_ref().filter(|_| shared).map(|r| r.id.clone());
        let meta: Vec<String> = machine.into_iter().chain(agent).chain(ticks(run)).collect();
        let (class, word) = stand.pill();
        out.push_str(&format!(
            "<li class=\"row\"><span class=\"{class}\">{word}</span> <b>{}</b> \
             <span class=\"meta\">{}</span></li>\n",
            esc(run.milestone.as_deref().unwrap_or_default()),
            esc(&meta.join(" · "))
        ));
    }
    out.push_str("</ul>\n");
    out
}

/// Where the roadmap stands: the open milestone's place, the last one once
/// every milestone is ticked. Several open at once have no one place, so
/// the landed ones are counted.
pub fn place(project: &ProjectSummary) -> Option<String> {
    let (done, total) = project.milestones;
    match (total, project.runs.is_empty()) {
        (0, _) => None,
        (_, true) => Some(format!("milestone {} of {total}", (done + 1).min(total))),
        (_, false) => Some(format!("{done} of {total} milestones landed")),
    }
}

/// One project as a card: its name, its stage, whatever waits on the owner
/// and an away runner as pills, the open milestone, then a bar filled by
/// the plan's ticks, or the roadmap's when there is no plan. `runs` lists
/// the milestones it runs when it runs several.
fn project_card(
    project: &ProjectSummary,
    waiting: usize,
    away: Option<&str>,
    runs: &str,
    now_ms: i64,
) -> String {
    let mut pills = format!(
        "<span class=\"{}\">{}</span>",
        stage_pill(project.stage),
        project.stage
    );
    if waiting > 0 {
        let s = if waiting == 1 { "" } else { "s" };
        pills.push_str(&format!(
            "<span class=\"pill wait\">{waiting} question{s}</span>"
        ));
    }
    if let Some(away) = away {
        pills.push_str(&format!("<span class=\"pill wait\">{}</span>", esc(away)));
    }
    let mut parts = Vec::new();
    if let Some(milestone) = project.milestone.as_ref().filter(|_| runs.is_empty()) {
        parts.push(esc(milestone));
    }
    let (done, total) = project.milestones;
    parts.extend(place(project));
    let (ticked, tasks) = project.tasks;
    if tasks > 0 {
        parts.push(format!("tasks {ticked} of {tasks}"));
    }
    let meta = if parts.is_empty() {
        String::new()
    } else {
        format!("<div class=\"meta\">{}</div>\n", parts.join(" · "))
    };
    let bar = match (tasks, total) {
        (0, 0) => String::new(),
        (0, total) => bar(done, total),
        (tasks, _) => bar(ticked, tasks),
    };
    let age = project
        .last_activity
        .as_deref()
        .and_then(|at| at.parse::<jiff::Timestamp>().ok())
        .map(|at| model::age(Some(at.as_millisecond()), now_ms))
        .map(|age| format!("<span class=\"meta\">{}</span>", esc(&age)))
        .unwrap_or_default();
    format!(
        "<article class=\"card\">\n\
         <div class=\"row\"><h3><a href=\"{href}\">{name}</a></h3>{pills}\
         <span class=\"sp\"></span>{age}</div>\n\
         {meta}{bar}{runs}</article>\n",
        href = esc(&html::project_url(&project.name)),
        name = esc(&project.name),
    )
}

/// The pill's class for a stage: the accent while a milestone is being built
/// or walked, amber while a roadmap waits on approval, green once shipped,
/// grey before there is a roadmap.
pub fn stage_pill(stage: &str) -> &'static str {
    match stage {
        "execution" | "dogfooding" => "pill",
        "planning" => "pill wait",
        "done" => "pill ok",
        _ => "pill mut",
    }
}

/// A progress bar filled to `done` of `total`, which is never zero here.
pub fn bar(done: u64, total: u64) -> String {
    format!(
        "<div class=\"bar\"><i style=\"width:{}%\"></i></div>\n",
        done.min(total) * 100 / total
    )
}

/// One waiting question, under its project, age and short id, with the
/// questions page's own option buttons and text box.
fn question_block(row: &Value, now_ms: i64, pair_notice: Option<&str>) -> String {
    let id = text(row, "id").unwrap_or_default();
    let mut meta = Vec::new();
    if let Some(project) = text(row, "project") {
        meta.push(esc(&project));
    }
    meta.push(esc(&model::age(model::ulid_millis(&id), now_ms)));
    meta.push(format!(
        "#{}",
        esc(&text(row, "short_id").unwrap_or_default())
    ));
    // No project in the form, so the answer lands back on `/`.
    pending_block(
        &question_row(row),
        None,
        &format!("<div class=\"meta\">{}</div>\n", meta.join(" · ")),
        pair_notice,
    )
}

/// What the last `POST /answer` did. The text is chosen here from the code
/// in the query, so nothing from the query string reaches the page.
fn banner_line(banner: &Banner) -> String {
    let (kind, text) = match banner {
        Banner::None => return String::new(),
        Banner::Answered(id) => ("ok", format!("Answered #{}.", esc(id))),
        Banner::Unknown => (
            "warn",
            "That id is not in the pending queue. It may already be answered.".to_string(),
        ),
        Banner::Empty => ("warn", "Type an answer first.".to_string()),
        Banner::Failed => (
            "warn",
            "mem could not record that answer. Nothing was written.".to_string(),
        ),
        Banner::NoMachine => (
            "warn",
            "No machine has taken Device yet. Take Device from a machine's qshell panel first."
                .to_string(),
        ),
    };
    format!("<p class=\"banner {kind}\">{text}</p>\n")
}

fn text(row: &Value, key: &str) -> Option<String> {
    row[key].as_str().map(str::to_string)
}

fn count(row: &Value, key: &str) -> u64 {
    row[key].as_u64().unwrap_or(0)
}

/// The latest handoff of what `s` runs: a running milestone's own in a
/// parallel project, else the project's.
pub fn handoff_of(mem: &dyn Source, s: &ProjectSummary) -> Option<String> {
    match &s.own_handoff {
        Some(own) => Some(own.clone()),
        None => handoff_body(mem, &s.name),
    }
}

/// The text of `project`'s latest handoff, when mem gave it.
fn handoff_body(mem: &dyn Source, project: &str) -> Option<String> {
    match &*mem.handoff(project) {
        Outcome::Json(doc) => text(doc, "body"),
        _ => None,
    }
}
