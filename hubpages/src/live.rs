//! What runs a project, read only from its runner record and the runner
//! machine's device-agent report, and whether a project has stalled.
//!
//! `workflow go` records the machine that started a project's orchestrator
//! and the orchestrator's exact amx id as the project's runner. The hub has
//! no amx of its own: it trusts what that machine's agent last reported.

use serde::Deserialize;

use crate::host::{Command, Fleet};
use crate::page_home::ProjectSummary;

/// One agent of `amx ls --json`, as a device agent reports it. amx keys a
/// row by `id`; its `name` field is a display name and is usually null.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Agent {
    pub id: String,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub ended: Option<i64>,
    #[serde(default)]
    pub created: Option<i64>,
}

impl Agent {
    /// Whether the agent is still there. A killed pane reads `stopped` with
    /// `ended: 0`, so `ended` alone misses it; `done` with `ended: 0` was seen
    /// on an orchestrator that was alive and thinking, so the state word alone
    /// is not enough either.
    pub fn live(&self) -> bool {
        self.ended.unwrap_or(0) == 0 && !matches!(self.state.as_deref(), Some("stopped" | "failed"))
    }
}

/// A project's runner record, as `mem projects --json` carries it.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Runner {
    pub machine: String,
    pub id: String,
    #[serde(default)]
    pub since: Option<String>,
    /// The milestone a cloud run, or any run of a parallel project, was
    /// started on; another device runner names none.
    #[serde(default)]
    pub milestone: Option<String>,
    /// When a cloud run of this milestone first started, before any park
    /// and wake re-recorded it.
    #[serde(default)]
    pub first: Option<String>,
}

/// Where a cloud run stands. No agent reports a cloud session, so the hub
/// reads it off the roadmap and the handoff alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudState {
    Live,
    Parked,
    /// Parked on a task only a device can do, which `workflow go` there
    /// takes over from the run's branch.
    LocalOnly,
    Landed,
    Ended,
}

/// A project's cloud run: its claude.ai session id, the milestone it runs,
/// when it began, and where it stands.
#[derive(Debug, Clone, PartialEq)]
pub struct CloudRun {
    pub id: String,
    pub milestone: String,
    pub since: Option<String>,
    pub state: CloudState,
}

/// The milestone `workflow plan --cloud` records: a cloud plan names no
/// roadmap milestone, so it never reads as landed.
pub const PLAN: &str = "plan";

/// How long a cloud run that writes no handoff counts as live.
const CLOUD_LAPSE: jiff::SignedDuration = jiff::SignedDuration::from_hours(7);

/// The project's cloud run, or None when its runner is not one. Landed once
/// its milestone is no longer the open one, except a cloud plan's. Else a handoff written after it
/// began parks it, when the handoff says `parked:`, or ends it; `handoff`
/// reads that text and runs only then. Live or parked, it lasts seven hours
/// from its start. A run with no readable start is neither.
pub fn cloud_run(
    summary: &ProjectSummary,
    handoff: impl FnOnce() -> Option<String>,
    now: jiff::Timestamp,
) -> Option<CloudRun> {
    let runner = summary.runner.as_ref().filter(|r| r.machine == "cloud")?;
    let milestone = runner.milestone.clone()?;
    let since = runner
        .since
        .as_deref()
        .and_then(|since| since.parse::<jiff::Timestamp>().ok());
    let handoff_at = summary
        .handoff_at
        .as_deref()
        .and_then(|at| at.parse::<jiff::Timestamp>().ok());
    let fresh = since.is_some_and(|since| now.duration_since(since) < CLOUD_LAPSE);
    let state = if milestone != PLAN && summary.milestone.as_deref() != Some(milestone.as_str()) {
        CloudState::Landed
    } else if handoff_at.is_some_and(|at| since.is_none_or(|since| at > since)) {
        // The 6-hour stop parks with no question, so a park lapses too, or
        // it would hold its project back for ever.
        let text = handoff().unwrap_or_default();
        let text = text.trim_start();
        if text.starts_with("parked: local-only") {
            CloudState::LocalOnly
        } else if text.starts_with("parked:") && fresh {
            CloudState::Parked
        } else {
            CloudState::Ended
        }
    } else if fresh {
        CloudState::Live
    } else {
        CloudState::Ended
    };
    Some(CloudRun {
        id: runner.id.clone(),
        milestone,
        since: runner.since.clone(),
        state,
    })
}

/// A cloud run as its own local hub tells it: a session that reports is
/// live, past the seven hours too, and one whose reports have stopped has
/// ended. A parked, landed or local-only run keeps its state, and so does
/// one whose session never reported, which the seven hours alone still end.
pub fn heard(mut run: CloudRun, agents: &dyn Fleet) -> CloudRun {
    if matches!(
        run.state,
        CloudState::Parked | CloudState::Landed | CloudState::LocalOnly
    ) {
        return run;
    }
    let reporter = agents.machines().into_iter().find(|machine| {
        agents
            .report(machine)
            .is_some_and(|report| report.cloud.as_deref() == Some(run.id.as_str()))
    });
    if let Some(machine) = reporter {
        run.state = if agents.online(&machine) {
            CloudState::Live
        } else {
            CloudState::Ended
        };
    }
    run
}

/// How long a live cloud run may write nothing to mem before it is quiet:
/// 99 in 100 gaps between a working run's writes were under 23.3 minutes,
/// measured over the store's runs of 2026-11-09 to 2026-11-15.
pub const QUIET_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins(30);

/// Since when a live cloud run has been quiet, once it has been for
/// `QUIET_AFTER`: its thread has written nothing to mem, nobody recorded the
/// run again and no answer came to a question it asked, and no question of
/// its own is open. `questions` are `mem questions --json` rows of its
/// project; the run's own are those a cloud machine asked since the run
/// first started. None for a run that is not live, or not quiet that long.
pub fn quiet_since(
    summary: &ProjectSummary,
    run: &CloudRun,
    questions: &[serde_json::Value],
    now: jiff::Timestamp,
) -> Option<jiff::Timestamp> {
    if run.state != CloudState::Live {
        return None;
    }
    let time = |at: &Option<String>| at.as_deref()?.parse::<jiff::Timestamp>().ok();
    let runner = summary.runner.as_ref()?;
    let since = time(&runner.since)?;
    let first = time(&runner.first).unwrap_or(since);
    let mut start = since.max(time(&summary.cloud_write_at).unwrap_or(since));
    for q in questions {
        let asked = q["id"].as_str().and_then(crate::model::ulid_millis);
        let cloud = q["machine"]
            .as_str()
            .and_then(|m| m.strip_prefix("cloud-"))
            .is_some_and(|rest| !rest.is_empty());
        if !cloud || asked.is_none_or(|ms| ms <= first.as_millisecond()) {
            continue;
        }
        if q["answered"] != true {
            return None;
        }
        let answered = q["answer_id"]
            .as_str()
            .and_then(crate::model::ulid_millis)
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok());
        if let Some(answered) = answered {
            start = start.max(answered);
        }
    }
    (now.duration_since(start) >= QUIET_AFTER).then_some(start)
}

/// What runs a project.
#[derive(Debug, Clone, PartialEq)]
pub enum Run {
    /// No runner: nothing runs it.
    Unrun,
    /// The runner's machine has not polled within the window.
    Away(String),
    /// The runner's machine lists its id live.
    Live(Agent),
    /// The runner's machine is online and lists its id dead, or not at all.
    Dead(Option<Agent>),
}

/// The run of `project`'s `milestone` with `runner`, from that machine's
/// last report. A runner that names this milestone runs it, whatever its id:
/// one agent can run several, and is named after the first. Any other is told
/// by its id: named for an earlier milestone it is that one's orchestrator,
/// which sits idle at its prompt once it hands over, so it never runs this
/// milestone, live or not.
pub fn run(
    runner: Option<&Runner>,
    project: &str,
    milestone: Option<&str>,
    agents: &dyn Fleet,
) -> Run {
    let Some(runner) = runner else {
        return Run::Unrun;
    };
    if !agents.online(&runner.machine) {
        return Run::Away(runner.machine.clone());
    }
    let listed = agents
        .report(&runner.machine)
        .and_then(|report| report.agents.into_iter().find(|a| a.id == runner.id));
    let current = milestone.is_none_or(|milestone| {
        runner.milestone.as_deref() == Some(milestone) || named_for(&runner.id, project, milestone)
    });
    match listed {
        Some(agent) if agent.live() && current => Run::Live(agent),
        listed => Run::Dead(listed),
    }
}

/// Where one of several running milestones stands, as its line says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stand {
    Running,
    /// Its machine is offline, or has a start waiting.
    Away(String),
    Parked,
    Stalled,
    /// A cloud run whose session is over.
    Ended,
    /// Nothing runs it, and nothing is wrong: its project is paused.
    Idle,
}

impl Stand {
    /// The class and the word of its pill.
    pub fn pill(&self) -> (&'static str, &'static str) {
        match self {
            Stand::Running => ("pill", "running"),
            Stand::Away(_) => ("pill wait", "away"),
            Stand::Parked => ("pill wait", "parked"),
            Stand::Stalled => ("pill bad", "stalled"),
            Stand::Ended => ("pill mut", "ended"),
            Stand::Idle => ("pill mut", "idle"),
        }
    }
}

/// Where the run of `s`, one running milestone of a parallel project, stands.
pub fn stand(s: &ProjectSummary, agents: &dyn Fleet, now: jiff::Timestamp) -> Stand {
    let handoff = s.own_handoff.clone().unwrap_or_default();
    if let Some(cloud) = cloud_run(s, || Some(handoff.clone()), now).map(|r| heard(r, agents)) {
        return match cloud.state {
            CloudState::Live => Stand::Running,
            CloudState::Parked | CloudState::LocalOnly => Stand::Parked,
            CloudState::Landed | CloudState::Ended => Stand::Ended,
        };
    }
    let run = run(s.runner.as_ref(), &s.name, s.milestone.as_deref(), agents);
    match &run {
        Run::Live(_) => Stand::Running,
        Run::Away(machine) => Stand::Away(away(machine, &s.name, agents)),
        _ if parked(s, &handoff) => Stand::Parked,
        _ if stalled(s, &run, &handoff) => Stand::Stalled,
        _ => Stand::Idle,
    }
}

/// A name amx accepts, as `workflow go` makes it: lowercase letters, digits
/// and `-`.
fn amx_name(text: &str) -> String {
    let mapped: String = text
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c if c.is_ascii_lowercase() || c.is_ascii_digit() => c,
            _ => '-',
        })
        .collect();
    mapped.trim_matches('-').to_string()
}

/// Whether `id` is the name `workflow go` gives the orchestrator of this
/// milestone, with or without the suffix a taken name gets.
fn named_for(id: &str, project: &str, milestone: &str) -> bool {
    let base = amx_name(&format!("{project}-{milestone}"));
    match id.strip_prefix(&base) {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix('-')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
        None => false,
    }
}

/// What an away run reads: `waiting for <machine>` while a start or resume
/// of `project` waits for it, else `<machine> offline`. The sync every hub
/// write queues, and a notification, are no command of the project's.
pub fn away(machine: &str, project: &str, agents: &dyn Fleet) -> String {
    let waiting = agents.pending(machine).iter().any(|command| match command {
        Command::Start { project: p, .. }
        | Command::Resume { project: p, .. }
        | Command::FollowUp { project: p, .. } => p == project,
        Command::Sync | Command::Notify { .. } => false,
    });
    if waiting {
        format!("waiting for {machine}")
    } else {
        format!("{machine} offline")
    }
}

/// Approved work left, a runner whose machine is online and runs nothing
/// for it, no orchestrator that parked on purpose, and no pause. A parked
/// milestone has a question waiting, which has rung already, and a paused
/// project is meant to rest.
pub fn stalled(s: &ProjectSummary, run: &Run, handoff: &str) -> bool {
    idle(s, run) && matches!(run, Run::Dead(_)) && s.paused.is_none() && !parked(s, handoff)
}

/// Whether the run of `s`, whose latest handoff reads `handoff`, waits for an
/// answer. A run recorded again since it wrote that was resumed with it.
pub fn parked(s: &ProjectSummary, handoff: &str) -> bool {
    let time = |at: Option<&String>| at?.parse::<jiff::Timestamp>().ok();
    let since = s.runner.as_ref().and_then(|run| time(run.since.as_ref()));
    let resumed = time(s.handoff_at.as_ref())
        .zip(since)
        .is_some_and(|(at, since)| at <= since);
    handoff.trim_start().starts_with("parked") && !resumed
}

/// Approved work left and nothing running it, parked or not: when a Start
/// or Resume may show. An away runner is not idle, since its machine may
/// still be running it.
pub fn idle(s: &ProjectSummary, run: &Run) -> bool {
    let (done, total) = s.milestones;
    s.roadmap_status.as_deref() == Some("approved")
        && done < total
        && matches!(run, Run::Dead(_) | Run::Unrun)
}

/// The machines a Start or Resume may queue for: the runner's machine once
/// its run is dead, or with no runner each online machine that reports a
/// checkout of the project. `workflow go` refuses a paused project unless
/// its run parked, so a paused one gets a machine only when `parked`.
pub fn start_machines(
    s: &ProjectSummary,
    run: &Run,
    parked: bool,
    agents: &dyn Fleet,
) -> Vec<String> {
    if !idle(s, run) || (s.paused.is_some() && !parked) {
        return Vec::new();
    }
    match (run, &s.runner) {
        (Run::Dead(_), Some(runner)) => vec![runner.machine.clone()],
        (Run::Unrun, _) => agents
            .machines()
            .into_iter()
            .filter(|machine| {
                agents.online(machine)
                    && agents
                        .report(machine)
                        .is_some_and(|report| report.checkouts.contains(&s.name))
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(done: u64, total: u64) -> ProjectSummary {
        ProjectSummary {
            name: "workflow".to_string(),
            stage: "execution",
            roadmap_status: Some("approved".to_string()),
            checked_out: false,
            milestone: Some("h3-hub-live".to_string()),
            milestones: (done, total),
            plan_slug: None,
            tasks: (0, 0),
            last_activity: None,
            paused: None,
            cloud: None,
            runner: None,
            handoff_at: None,
            cloud_write_at: None,
            own_handoff: None,
            runs: Vec::new(),
        }
    }

    /// gamma building m2, run in the cloud for `milestone` since 09:00.
    fn cloud(milestone: &str, handoff_at: Option<&str>) -> ProjectSummary {
        ProjectSummary {
            name: "gamma".to_string(),
            milestone: Some("m2".to_string()),
            runner: Some(Runner {
                machine: "cloud".to_string(),
                id: "session_01Abc".to_string(),
                since: Some("2026-10-15T09:00:00Z".to_string()),
                milestone: Some(milestone.to_string()),
                first: None,
            }),
            handoff_at: handoff_at.map(str::to_string),
            ..summary(1, 3)
        }
    }

    fn at(time: &str) -> jiff::Timestamp {
        time.parse().unwrap()
    }

    fn unread() -> Option<String> {
        panic!("read the handoff though none was written since the run began")
    }

    fn state(run: Option<CloudRun>) -> CloudState {
        run.expect("a cloud run").state
    }

    #[test]
    fn a_cloud_run_with_no_handoff_since_is_live_for_seven_hours() {
        let run = cloud_run(
            &cloud("m2", Some("2026-10-15T08:00:00Z")),
            unread,
            at("2026-10-15T15:59:00Z"),
        );
        assert_eq!(
            run,
            Some(CloudRun {
                id: "session_01Abc".to_string(),
                milestone: "m2".to_string(),
                since: Some("2026-10-15T09:00:00Z".to_string()),
                state: CloudState::Live,
            })
        );
        let lapsed = cloud_run(&cloud("m2", None), unread, at("2026-10-15T16:00:00Z"));
        assert_eq!(state(lapsed), CloudState::Ended);
    }

    #[test]
    fn a_handoff_after_the_run_began_parks_or_ends_it() {
        let parked = cloud_run(
            &cloud("m2", Some("2026-10-15T09:30:00Z")),
            || Some("\nparked: t2 is local-only".to_string()),
            at("2026-10-15T09:40:00Z"),
        );
        assert_eq!(state(parked), CloudState::Parked);
        let ended = cloud_run(
            &cloud("m2", Some("2026-10-15T09:30:00Z")),
            || Some("m2-t3 done, picking up t4".to_string()),
            at("2026-10-15T09:40:00Z"),
        );
        assert_eq!(state(ended), CloudState::Ended);
    }

    #[test]
    fn a_parked_cloud_run_ends_seven_hours_after_it_began() {
        let parked = |now| {
            cloud_run(
                &cloud("m2", Some("2026-10-15T15:00:00Z")),
                || Some("parked: 6-hour stop, m2-t4 half done".to_string()),
                at(now),
            )
        };
        assert_eq!(state(parked("2026-10-15T15:59:00Z")), CloudState::Parked);
        assert_eq!(state(parked("2026-10-15T16:00:00Z")), CloudState::Ended);
    }

    #[test]
    fn a_cloud_run_whose_milestone_was_ticked_landed() {
        let run = cloud_run(
            &cloud("m1", Some("2026-10-15T09:30:00Z")),
            unread,
            at("2026-10-15T09:40:00Z"),
        );
        assert_eq!(state(run), CloudState::Landed);
    }

    #[test]
    fn a_cloud_plan_is_live_until_its_handoff_never_landed() {
        let planning = cloud_run(
            &cloud("plan", Some("2026-10-15T08:00:00Z")),
            unread,
            at("2026-10-15T09:40:00Z"),
        );
        assert_eq!(state(planning), CloudState::Live);
        let done = cloud_run(
            &cloud("plan", Some("2026-10-15T09:30:00Z")),
            || Some("Next: workflow go gamma --cloud".to_string()),
            at("2026-10-15T09:40:00Z"),
        );
        assert_eq!(state(done), CloudState::Ended);
    }

    #[test]
    fn a_device_runner_is_no_cloud_run() {
        let mut device = cloud("m2", None);
        device.runner = Some(Runner {
            machine: "mini".to_string(),
            id: "gamma-m2".to_string(),
            since: None,
            milestone: None,
            first: None,
        });
        assert_eq!(cloud_run(&device, unread, at("2026-10-15T09:40:00Z")), None);
        assert_eq!(
            cloud_run(&summary(1, 3), unread, at("2026-10-15T09:40:00Z")),
            None
        );
    }

    #[test]
    fn a_killed_pane_is_dead_though_amx_says_it_never_ended() {
        let killed = Agent {
            id: "x".to_string(),
            state: Some("stopped".to_string()),
            ended: Some(0),
            created: None,
        };
        assert!(!killed.live());
        let done_but_thinking = Agent {
            state: Some("done".to_string()),
            ..killed
        };
        assert!(done_but_thinking.live());
    }

    #[test]
    fn a_parked_milestone_is_not_stalled() {
        let dead = Run::Dead(None);
        assert!(stalled(&summary(2, 3), &dead, "h2 landed at b5e1ad1"));
        assert!(!stalled(
            &summary(2, 3),
            &dead,
            "\nparked: waiting on a question"
        ));
        assert!(
            idle(&summary(2, 3), &dead),
            "a parked one can still be resumed"
        );
    }

    /// An answer resumes the session, which records its run again; the park
    /// it woke from stays the milestone's latest handoff until the next one.
    #[test]
    fn a_park_from_before_the_run_was_resumed_holds_no_stall_back() {
        let dead = Run::Dead(None);
        let mut s = summary(2, 3);
        s.handoff_at = Some("2026-12-23T15:42:56.5Z".to_string());
        let mut since = |at: &str| {
            s.runner = Some(Runner {
                machine: "nuc".to_string(),
                id: "workflow-h3-hub-live".to_string(),
                since: Some(at.to_string()),
                milestone: None,
                first: None,
            });
            stalled(&s, &dead, "parked: question #Q1")
        };
        assert!(!since("2026-12-23T15:40:10Z"), "still parked");
        assert!(since("2026-12-23T15:43:48Z"), "resumed since");
    }

    #[test]
    fn only_approved_unfinished_work_whose_runner_is_dead_stalls() {
        let dead = Run::Dead(None);
        assert!(!stalled(&summary(3, 3), &dead, ""), "finished");
        assert!(!stalled(&summary(2, 3), &Run::Unrun, ""), "no runner");
        assert!(idle(&summary(2, 3), &Run::Unrun), "no runner can start");
        let away = Run::Away("mini".to_string());
        assert!(!stalled(&summary(2, 3), &away, ""), "machine offline");
        assert!(!idle(&summary(2, 3), &away), "no Start while away");
        let live = Run::Live(Agent {
            id: "workflow-h3".to_string(),
            state: Some("working".to_string()),
            ended: Some(0),
            created: None,
        });
        assert!(!stalled(&summary(2, 3), &live, ""), "running");
        let mut draft = summary(2, 3);
        draft.roadmap_status = Some("draft".to_string());
        assert!(!stalled(&draft, &dead, ""), "not approved");
    }

    /// Machines by name: (name, online, the cloud session it is).
    struct Clouds(Vec<(&'static str, bool, Option<&'static str>)>);

    impl Fleet for Clouds {
        fn online(&self, machine: &str) -> bool {
            self.0.iter().any(|m| m.0 == machine && m.1)
        }
        fn report(&self, machine: &str) -> Option<crate::host::Polled> {
            let m = self.0.iter().find(|m| m.0 == machine)?;
            Some(crate::host::Polled {
                cloud: m.2.map(str::to_string),
                ..Default::default()
            })
        }
        fn machines(&self) -> Vec<String> {
            self.0.iter().map(|m| m.0.to_string()).collect()
        }
        fn pending(&self, _machine: &str) -> Vec<crate::host::Command> {
            Vec::new()
        }
    }

    /// The mini, listing one live agent by this id.
    struct Mini(&'static str);

    impl Fleet for Mini {
        fn online(&self, machine: &str) -> bool {
            machine == "mini"
        }
        fn report(&self, _machine: &str) -> Option<crate::host::Polled> {
            Some(crate::host::Polled {
                agents: vec![working(self.0)],
                ..Default::default()
            })
        }
        fn machines(&self) -> Vec<String> {
            vec!["mini".to_string()]
        }
        fn pending(&self, _machine: &str) -> Vec<crate::host::Command> {
            Vec::new()
        }
    }

    fn working(id: &str) -> Agent {
        Agent {
            id: id.to_string(),
            state: Some("working".to_string()),
            ended: Some(0),
            created: None,
        }
    }

    /// An agent of several milestones is named after the first. A runner that
    /// names no milestone, or another one, has only the agent's name to go by.
    #[test]
    fn a_runner_that_names_the_milestone_runs_it_whatever_its_agent_is_called() {
        let fleet = Mini("shop-m1-a");
        let on = |milestone: Option<&str>| {
            let runner = Runner {
                machine: "mini".to_string(),
                id: "shop-m1-a".to_string(),
                since: None,
                milestone: milestone.map(str::to_string),
                first: None,
            };
            run(Some(&runner), "shop", Some("m2-b"), &fleet)
        };
        let agent = working("shop-m1-a");
        assert_eq!(on(Some("m2-b")), Run::Live(agent.clone()));
        assert_eq!(on(None), Run::Dead(Some(agent.clone())));
        assert_eq!(on(Some("m1-a")), Run::Dead(Some(agent)));
    }

    fn run_in(state: CloudState) -> CloudRun {
        CloudRun {
            id: "session_01ABC".to_string(),
            milestone: "m2".to_string(),
            since: Some("2026-10-15T08:00:00Z".to_string()),
            state,
        }
    }

    #[test]
    fn a_cloud_session_that_reports_is_live_past_the_seven_hours() {
        let fleet = Clouds(vec![
            ("mini", true, None),
            ("cloud-01abc", true, Some("session_01ABC")),
        ]);
        assert_eq!(
            heard(run_in(CloudState::Ended), &fleet).state,
            CloudState::Live
        );
        assert_eq!(
            heard(run_in(CloudState::Live), &fleet).state,
            CloudState::Live
        );
    }

    /// Parked for a device, a run waits for one whether or not its session
    /// still reports.
    #[test]
    fn a_run_parked_for_a_device_stays_so_while_its_session_reports() {
        let fleet = Clouds(vec![("cloud-01abc", true, Some("session_01ABC"))]);
        assert_eq!(
            heard(run_in(CloudState::LocalOnly), &fleet).state,
            CloudState::LocalOnly
        );
    }

    #[test]
    fn a_cloud_session_that_stopped_reporting_has_ended() {
        let fleet = Clouds(vec![("cloud-01abc", false, Some("session_01ABC"))]);
        assert_eq!(
            heard(run_in(CloudState::Live), &fleet).state,
            CloudState::Ended
        );
    }

    #[test]
    fn a_parked_or_landed_cloud_run_or_one_never_heard_keeps_its_state() {
        let quiet = Clouds(vec![("cloud-01abc", false, Some("session_01ABC"))]);
        assert_eq!(
            heard(run_in(CloudState::Parked), &quiet).state,
            CloudState::Parked
        );
        assert_eq!(
            heard(run_in(CloudState::Landed), &quiet).state,
            CloudState::Landed
        );
        let other = Clouds(vec![
            ("cloud-9", true, Some("session_OTHER")),
            ("mini", true, None),
        ]);
        assert_eq!(
            heard(run_in(CloudState::Live), &other).state,
            CloudState::Live
        );
        assert_eq!(
            heard(run_in(CloudState::Ended), &other).state,
            CloudState::Ended
        );
    }

    /// gamma's live cloud run, first started at 09:00, its thread's newest
    /// write at `wrote`.
    fn quiet_run(wrote: Option<&str>) -> (ProjectSummary, CloudRun) {
        let mut s = cloud("m2", None);
        s.cloud_write_at = wrote.map(str::to_string);
        if let Some(r) = s.runner.as_mut() {
            r.first = Some("2026-10-15T09:00:00Z".to_string());
        }
        let run = cloud_run(&s, unread, at("2026-10-15T10:00:00Z")).unwrap();
        (s, run)
    }

    /// A ULID made at `time`, as mem's ids are.
    fn ulid(time: &str) -> String {
        const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
        let mut ms = at(time).as_millisecond();
        let mut head = [b'0'; 10];
        for slot in head.iter_mut().rev() {
            *slot = CROCKFORD[(ms % 32) as usize];
            ms /= 32;
        }
        format!(
            "{}0000000000000000",
            String::from_utf8(head.to_vec()).unwrap()
        )
    }

    fn asked(time: &str, machine: &str, answered: Option<&str>) -> serde_json::Value {
        serde_json::json!({"id": ulid(time), "machine": machine,
            "answered": answered.is_some(), "answer_id": answered.map(ulid)})
    }

    #[test]
    fn a_live_cloud_run_is_quiet_once_its_thread_has_written_nothing_for_30_minutes() {
        let (s, run) = quiet_run(Some("2026-10-15T10:00:00Z"));
        assert_eq!(quiet_since(&s, &run, &[], at("2026-10-15T10:29:59Z")), None);
        assert_eq!(
            quiet_since(&s, &run, &[], at("2026-10-15T10:30:00Z")),
            Some(at("2026-10-15T10:00:00Z"))
        );
        // A run that has not written yet is quiet from its record.
        let (s, run) = quiet_run(None);
        assert_eq!(
            quiet_since(&s, &run, &[], at("2026-10-15T09:30:00Z")),
            Some(at("2026-10-15T09:00:00Z"))
        );
    }

    #[test]
    fn a_question_of_its_own_open_keeps_a_run_from_being_quiet() {
        let (s, run) = quiet_run(Some("2026-10-15T10:00:00Z"));
        let now = at("2026-10-15T12:00:00Z");
        let open = asked("2026-10-15T10:00:00Z", "cloud-runner-abc", None);
        assert_eq!(quiet_since(&s, &run, &[open], now), None);
        // A device's own question, or one from before the run, is not its.
        let device = asked("2026-10-15T10:00:00Z", "nuc", None);
        let earlier = asked("2026-10-15T08:00:00Z", "cloud-runner-old", None);
        assert_eq!(
            quiet_since(&s, &run, &[device, earlier], now),
            Some(at("2026-10-15T10:00:00Z"))
        );
    }

    #[test]
    fn the_quiet_clock_starts_again_at_an_answer_or_a_new_record() {
        let (s, run) = quiet_run(Some("2026-10-15T10:00:00Z"));
        // Two hours in wait-answer, then his answer: quiet only 30 minutes on.
        let waited = asked(
            "2026-10-15T10:00:00Z",
            "cloud-runner-abc",
            Some("2026-10-15T12:00:00Z"),
        );
        let rows = [waited];
        assert_eq!(
            quiet_since(&s, &run, &rows, at("2026-10-15T12:29:00Z")),
            None
        );
        assert_eq!(
            quiet_since(&s, &run, &rows, at("2026-10-15T12:30:00Z")),
            Some(at("2026-10-15T12:00:00Z"))
        );
        // Woken after a park: the new record restarts it.
        let (mut s, _) = quiet_run(Some("2026-10-15T10:00:00Z"));
        s.runner.as_mut().unwrap().since = Some("2026-10-15T11:00:00Z".to_string());
        let run = cloud_run(&s, unread, at("2026-10-15T11:10:00Z")).unwrap();
        assert_eq!(quiet_since(&s, &run, &[], at("2026-10-15T11:29:00Z")), None);
    }

    #[test]
    fn a_parked_landed_or_ended_run_is_never_quiet() {
        let (s, run) = quiet_run(Some("2026-10-15T10:00:00Z"));
        let now = at("2026-10-15T12:00:00Z");
        for state in [
            CloudState::Parked,
            CloudState::Landed,
            CloudState::Ended,
            CloudState::LocalOnly,
        ] {
            let run = CloudRun {
                state,
                ..run.clone()
            };
            assert_eq!(quiet_since(&s, &run, &[], now), None, "{state:?}");
        }
    }
}
