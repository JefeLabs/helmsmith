//! A routine's runs over an in-memory store, the fake gate and the fake Solo
//! runs, on tokio's paused clock with a fake tick clock at Monday 2027-01-11,
//! 08:00 in New York (13:00Z). A routine "Start of day" runs on weekdays at
//! 08:50 New York time on shop-web (with source control) or shop-docs (a
//! plain folder). The store is opened before the clock is paused, and
//! `freeze()` is held for the whole test.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent::{Repo, SourceControl};
use helmsmith_protocol::ids::{IntentId, RepoId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::{FlowTypeName, IntentState};
use helmsmith_protocol::routine::{
    ChangedBy, NewRoutine, RoutineRun, RunReason, RunState, SaveRoutine, StartedBy,
};
use helmsmith_repositories_service::rows::repos::RepoRows;
use serde_json::{json, Value};

use super::decide::{decide, RoutineRuns, Starter};
use super::fakes::{refusal, FakeGate, FakeSolo, FakeWork};
use super::ports::{FolderHolder, RunParts};
use crate::clock::{FakeTickClock, TickKind};
use crate::rows::{insert_run_in, RoutineRows};
use crate::service::{RoutineService, RoutinesConfig};
use crate::tick::{ClockParts, RoutineClock};

/// Monday 2027-01-11, 08:00 in New York.
const START: &str = "2027-01-11T13:00:00Z";

struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

/// Keeps the paused clock from jumping while SQLite answers from its own
/// thread.
fn freeze() -> Frozen {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    tokio::task::spawn_blocking(move || {
        let _ = rx.recv();
    });
    Frozen { _release: tx }
}

fn t(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

pub(super) struct World {
    pub service: RoutineService,
    pub store: Store,
    pub bus: EventBus,
    pub clock: Arc<FakeTickClock>,
    pub gate: Arc<FakeGate>,
    pub solo: Arc<FakeSolo>,
    pub work: Arc<FakeWork>,
    pub rc: Option<RoutineClock>,
    /// Where the carriers run.
    pub tasks: TaskScope,
    pub web: RepoId,
    pub docs: RepoId,
    _frozen: Frozen,
}

async fn add_repo(store: &Store, name: &str, git: bool) -> RepoId {
    let repo = Repo {
        id: RepoId::new(),
        path: PathBuf::from(format!("/repos/{name}")),
        source_control: git.then(|| SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: t(START),
    };
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("adds {name}: {e}"));
    repo.id
}

thread_local! {
    /// Whether this test's clock is paused already: a test may make several
    /// worlds, and tokio's clock is paused once.
    static PAUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The world, its clock's first tick made (nothing is due at 08:00). The
/// freeze is taken first, so a store opened on a paused clock does not jump.
pub(super) async fn world() -> World {
    let frozen = freeze();
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("opens: {e}"));
    if !PAUSED.with(std::cell::Cell::get) {
        tokio::time::pause();
        PAUSED.with(|p| p.set(true));
    }
    let clock = FakeTickClock::new(t(START));
    let web = add_repo(&store, "shop-web", true).await;
    let docs = add_repo(&store, "shop-docs", false).await;
    let bus = EventBus::new(4096);
    let service = RoutineService::open(RoutinesConfig {
        store: store.clone(),
        bus: bus.clone(),
        clock: clock.clone(),
    })
    .await
    .unwrap_or_else(|e| panic!("opens the service: {e}"));
    let gate = FakeGate::new();
    let solo = FakeSolo::new();
    solo.watch_starts(gate.starts_lock());
    gate.count_from(store.clone(), Arc::clone(&solo));
    let tasks = TaskScope::new();
    let work = FakeWork::new();
    service.set_runs(RunParts {
        gate: gate.clone(),
        solo: solo.clone(),
        work: work.clone(),
        tasks: tasks.clone(),
    });
    let mut rc = RoutineClock::new(
        service.clone(),
        ClockParts {
            due_runs: Arc::new(RoutineRuns::new(service.clone())),
            starts: Some(gate.starts_lock()),
        },
    );
    assert_eq!(rc.tick().await.kind, TickKind::First);
    World {
        service,
        store,
        bus,
        clock,
        gate,
        solo,
        work,
        rc: Some(rc),
        tasks,
        web,
        docs,
        _frozen: frozen,
    }
}

fn routine(value: Value) -> NewRoutine {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("a routine: {e}"))
}

/// "Start of day" (or `label`) on weekdays at 08:50 New York time on `repo`,
/// with `extra` keys.
pub(super) async fn make(w: &World, label: &str, repo: RepoId, extra: Value) -> RoutineId {
    let mut spec = json!({
        "label": label, "prompt": "Plan my day",
        "schedule": {"zone": "America/New_York", "times": ["50 8 * * 1-5"]},
        "repository": repo
    });
    if let (Some(spec), Some(extra)) = (spec.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            spec.insert(k.clone(), v.clone());
        }
    }
    w.service
        .create(SaveRoutine {
            routine: routine(spec),
            by: ChangedBy::App,
        })
        .await
        .unwrap_or_else(|e| panic!("makes the routine: {e:?}"))
        .id
}

/// The clock ticks once.
pub(super) async fn tick(w: &mut World) -> crate::tick::TickReport {
    let rc = w.rc.as_mut().unwrap_or_else(|| panic!("the clock is here"));
    rc.tick().await
}

/// Tokio's clock (both readings) moves to Monday 08:50:20 New York time, and
/// the clock ticks.
pub(super) async fn to_due(w: &mut World) -> crate::tick::TickReport {
    tokio::time::advance(Duration::from_secs(50 * 60 + 20)).await;
    tick(w).await
}

pub(super) async fn rows_of(w: &World, id: RoutineId) -> Vec<RoutineRun> {
    w.store
        .runs_of(id, None, 200)
        .await
        .unwrap_or_else(|e| panic!("reads the runs: {e}"))
        .map(|page| page.runs)
        .unwrap_or_default()
}

/// The newest row of `id` with a due time.
pub(super) async fn due_row(w: &World, id: RoutineId) -> RoutineRun {
    rows_of(w, id)
        .await
        .into_iter()
        .find(|r| r.due_at.is_some() && r.state != RunState::Missed)
        .unwrap_or_else(|| panic!("a due time's row"))
}

pub(super) fn run_row(routine: RoutineId, state: RunState, by: StartedBy) -> RoutineRun {
    let now = t(START);
    let automatic = by != StartedBy::Person;
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine,
        label: "Start of day".into(),
        flow_type: FlowTypeName::Solo,
        started_by: by,
        automatic,
        state,
        due_at: automatic.then(|| now - TimeDelta::days(3)),
        started_at: matches!(state, RunState::Starting | RunState::Started).then_some(now),
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: None,
        reason: None,
        created_at: now - TimeDelta::hours(1),
        updated_at: now - TimeDelta::hours(1),
    }
}

pub(super) async fn insert(w: &World, run: &RoutineRun) {
    let mut conn = w
        .store
        .writer()
        .acquire()
        .await
        .unwrap_or_else(|e| panic!("a connection: {e}"));
    let written = insert_run_in(&mut conn, run)
        .await
        .unwrap_or_else(|e| panic!("writes the run: {e}"));
    assert!(written, "the run was written");
}

/// A `started` run of `routine` (by hand) whose intent the fake keeps in
/// `state`, on `repo`, with an agent when `agent`.
pub(super) async fn started_run(
    w: &World,
    routine: RoutineId,
    repo: RepoId,
    state: IntentState,
    agent: bool,
) -> (
    RoutineRun,
    IntentId,
    Option<helmsmith_protocol::ids::AgentId>,
) {
    let (intent, agent) = w.solo.add_intent(Some(routine), repo, state, agent);
    let mut run = run_row(routine, RunState::Started, StartedBy::Person);
    run.intent_id = Some(intent);
    insert(w, &run).await;
    (run, intent, agent)
}

fn verdict_of(row: &RoutineRun) -> (RunState, Option<RunReason>, Option<String>) {
    (row.state, row.reason_code, row.reason.clone())
}

fn own(reason: RunReason) -> Option<String> {
    Some(reason.sentence().to_owned())
}

/// Nothing under the starts lock wrote an intent.
pub(super) fn no_lock_breach(w: &World) {
    assert_eq!(
        w.solo.lock_breaches(),
        0,
        "an intent was written under the starts lock"
    );
}

// ---------------------------------------------------------------------------
// The check order

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    RepositoryGone,
    FolderYours,
    Overlap,
    RoutineCap,
    Day,
    Program,
    Limits,
    Slot,
    FolderRoutine,
    Queue,
}

const STEPS: [Step; 10] = [
    Step::RepositoryGone,
    Step::FolderYours,
    Step::Overlap,
    Step::RoutineCap,
    Step::Day,
    Step::Program,
    Step::Limits,
    Step::Slot,
    Step::FolderRoutine,
    Step::Queue,
];

const HELD_SENTENCE: &str = "Claude Code is held on this runtime and is being tried again";
const MEMORY: &str = "this daemon's limits hold new agents now: the free memory is under the limit";
const AT_ONCE: &str =
    "3 automatic runs are already starting or working on this daemon, the most it runs at once";
const QUEUE: &str = "this daemon's queue starts other intents first";

fn expected(step: Step) -> (RunState, Option<RunReason>, Option<String>) {
    let (state, reason, sentence) = match step {
        Step::RepositoryGone => (RunState::NotRun, RunReason::RepositoryGone, None),
        Step::FolderYours => (RunState::NotRun, RunReason::FolderYours, None),
        Step::Overlap => (RunState::Skipped, RunReason::LastRunWorking, None),
        Step::RoutineCap => (
            RunState::NotRun,
            RunReason::RoutineCap,
            Some("this routine has run 1 times in the last 24 hours, its cap"),
        ),
        Step::Day => (RunState::NotRun, RunReason::DaemonCeiling, None),
        Step::Program => (RunState::Held, RunReason::ProgramHeld, Some(HELD_SENTENCE)),
        Step::Limits => (RunState::Held, RunReason::LimitsHold, Some(MEMORY)),
        Step::Slot => (RunState::Held, RunReason::AtOnce, Some(AT_ONCE)),
        Step::FolderRoutine => (RunState::Held, RunReason::FolderRoutine, None),
        Step::Queue => (RunState::Held, RunReason::QueueWaits, Some(QUEUE)),
    };
    (
        state,
        Some(reason),
        sentence.map_or_else(|| own(reason), |s| Some(s.to_owned())),
    )
}

/// Makes `step` refuse for `routine` on `repo`.
async fn arm(w: &World, step: Step, routine: RoutineId, repo: RepoId) {
    match step {
        Step::RepositoryGone => {
            sqlx::query("DELETE FROM repos WHERE id = ?")
                .bind(repo.to_string())
                .execute(w.store.writer())
                .await
                .unwrap_or_else(|e| panic!("removes the repository: {e}"));
        }
        Step::FolderYours => w.solo.set_holder(repo, Some(FolderHolder::Person)),
        Step::Overlap => {
            let (_, _, agent) = started_run(w, routine, repo, IntentState::Sent, true).await;
            w.solo
                .set_turn(agent.unwrap_or_else(|| panic!("an agent")), true);
        }
        Step::RoutineCap => {
            // A run by hand earlier this morning, with no intent: not overlap.
            let mut earlier = run_row(routine, RunState::Started, StartedBy::Person);
            earlier.created_at -= TimeDelta::hours(1);
            insert(w, &earlier).await;
        }
        Step::Day => w.gate.set(
            &w.gate.day,
            Some(refusal("automatic_ceiling", "operations' ceiling", true)),
        ),
        Step::Program => w.gate.set(
            &w.gate.program,
            Some(refusal("program_held", HELD_SENTENCE, false)),
        ),
        Step::Limits => w
            .gate
            .set(&w.gate.limits, Some(refusal("limits_hold", MEMORY, true))),
        Step::Slot => w.gate.set(
            &w.gate.slot,
            Some(refusal("automatic_at_once", AT_ONCE, true)),
        ),
        Step::FolderRoutine => {
            let other = RoutineId::new();
            let (intent, agent) = w
                .solo
                .add_intent(Some(other), repo, IntentState::Sent, true);
            let agent = agent.unwrap_or_else(|| panic!("an agent"));
            w.solo.set_turn(agent, true);
            w.solo.set_holder(
                repo,
                Some(FolderHolder::Routine {
                    routine: other,
                    intent,
                    agent: Some(agent),
                }),
            );
        }
        Step::Queue => {
            *w.solo.queue.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(refusal("queue_waits", QUEUE, true));
        }
    }
}

#[tokio::test]
async fn the_first_refusal_wins() {
    for step in STEPS {
        for with_later in [false, true] {
            let mut w = world().await;
            let plain = matches!(step, Step::FolderYours | Step::FolderRoutine);
            let repo = if plain { w.docs } else { w.web };
            let id = make(
                &w,
                "Start of day",
                repo,
                json!({"runs_a_day": {"limit": 1}}),
            )
            .await;
            arm(&w, step, id, repo).await;
            if with_later {
                for later in STEPS.into_iter().filter(|s| *s > step) {
                    // One holder per folder: the person's own stays.
                    if step == Step::FolderYours && later == Step::FolderRoutine {
                        continue;
                    }
                    arm(&w, later, id, repo).await;
                }
            }
            to_due(&mut w).await;
            assert_eq!(
                verdict_of(&due_row(&w, id).await),
                expected(step),
                "{step:?}, every later step refusing too: {with_later}"
            );
            no_lock_breach(&w);
        }
    }
}

#[tokio::test]
async fn a_due_time_that_passes_starts() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let report = to_due(&mut w).await;
    assert_eq!(report.written.len(), 1);
    let row = due_row(&w, id).await;
    assert_eq!(
        (row.state, row.started_at, row.reason_code),
        (RunState::Starting, Some(t("2027-01-11T13:50:20Z")), None)
    );
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_catch_up_is_held_to_be_released() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    // Asleep from Monday 08:00 to Tuesday 10:00: both 08:50s are missed.
    w.clock.sleep_for(Duration::from_secs(26 * 3600));
    assert_eq!(tick(&mut w).await.kind, TickKind::Wake);
    let mut kind = TickKind::Wake;
    for _ in 0..10 {
        tokio::time::advance(Duration::from_secs(5)).await;
        kind = tick(&mut w).await.kind;
        if kind != TickKind::Wake {
            break;
        }
    }
    assert_eq!(kind, TickKind::AfterWake);
    let rows = rows_of(&w, id).await;
    let missed = rows
        .iter()
        .find(|r| r.state == RunState::Missed)
        .unwrap_or_else(|| panic!("a missed row"));
    assert_eq!(missed.missed_count, 2);
    let catch_up = rows
        .iter()
        .find(|r| r.started_by == StartedBy::CatchUp)
        .unwrap_or_else(|| panic!("a catch-up"));
    assert_eq!(
        verdict_of(catch_up),
        (
            RunState::Held,
            Some(RunReason::CatchingUp),
            own(RunReason::CatchingUp)
        )
    );
    assert_eq!(w.solo.made(), 0, "no carrier ran");
}

#[tokio::test]
async fn the_routine_s_cap_counts_runs_by_hand() {
    let mut w = world().await;
    let id = make(
        &w,
        "Start of day",
        w.web,
        json!({"runs_a_day": {"limit": 2}}),
    )
    .await;
    for _ in 0..2 {
        insert(&w, &run_row(id, RunState::Started, StartedBy::Person)).await;
    }
    to_due(&mut w).await;
    assert_eq!(
        verdict_of(&due_row(&w, id).await),
        (
            RunState::NotRun,
            Some(RunReason::RoutineCap),
            Some("this routine has run 2 times in the last 24 hours, its cap".into())
        )
    );
}

/// A plain folder held by `routine`'s run, its agent mid-turn or waiting
/// when asked: the run, its intent and its agent.
async fn holding(
    w: &World,
    routine: RoutineId,
    turn: bool,
    waits: bool,
) -> (IntentId, helmsmith_protocol::ids::AgentId) {
    let (_, intent, agent) = started_run(w, routine, w.docs, IntentState::Sent, true).await;
    let agent = agent.unwrap_or_else(|| panic!("an agent"));
    w.solo.set_turn(agent, turn);
    w.solo.set_waiting(agent, waits);
    w.solo.set_holder(
        w.docs,
        Some(FolderHolder::Routine {
            routine,
            intent,
            agent: Some(agent),
        }),
    );
    (intent, agent)
}

#[tokio::test]
async fn plain_folder_runs() {
    // The last run's agent mid-turn.
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    holding(&w, id, true, false).await;
    to_due(&mut w).await;
    assert_eq!(
        verdict_of(&due_row(&w, id).await),
        (
            RunState::Skipped,
            Some(RunReason::LastRunWorking),
            own(RunReason::LastRunWorking)
        )
    );
    // Waiting for the person.
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    holding(&w, id, false, true).await;
    to_due(&mut w).await;
    assert_eq!(
        verdict_of(&due_row(&w, id).await),
        (
            RunState::Skipped,
            Some(RunReason::LastRunWaiting),
            own(RunReason::LastRunWaiting)
        )
    );
    // Idle and sent: it starts, and frees the last run's intent first.
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    let (last, agent) = holding(&w, id, false, false).await;
    to_due(&mut w).await;
    assert_eq!(carried(&w, id).await.state, RunState::Started);
    assert_eq!(closed(&w), vec![last], "the last run is freed first");
    assert!(w.solo.is_closed(agent));
    // The person's own intent there: not run at once, never held.
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    w.solo.set_holder(w.docs, Some(FolderHolder::Person));
    to_due(&mut w).await;
    assert_eq!(
        verdict_of(&due_row(&w, id).await),
        (
            RunState::NotRun,
            Some(RunReason::FolderYours),
            own(RunReason::FolderYours)
        )
    );
    // Another routine's run there mid-turn: held, never "your own".
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    let other = make(&w, "Nightly deps", w.web, json!({})).await;
    let (_, agent) = holding(&w, other, true, false).await;
    to_due(&mut w).await;
    let row = rows_of(&w, id)
        .await
        .into_iter()
        .find(|r| r.due_at.is_some())
        .unwrap_or_else(|| panic!("a row"));
    assert_eq!(
        verdict_of(&row),
        (
            RunState::Held,
            Some(RunReason::FolderRoutine),
            Some("another routine's run is using this folder".into())
        )
    );
    // Idle: it starts, freeing that run's intent.
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    let other = make(&w, "Nightly deps", w.web, json!({})).await;
    let (theirs, _) = holding(&w, other, false, false).await;
    to_due(&mut w).await;
    assert_eq!(carried(&w, id).await.state, RunState::Started);
    assert_eq!(
        closed(&w),
        vec![theirs],
        "the other routine's idle run is freed"
    );
    let _ = agent;
}

#[tokio::test]
async fn run_now_frees_the_folder_s_idle_last_run() {
    let w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    let (last, _) = holding(&w, id, false, false).await;
    let routine = w
        .store
        .routine(id)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .unwrap_or_else(|| panic!("the routine"));
    let parts = w.service.run_parts().unwrap_or_else(|| panic!("wired"));
    let verdict = decide(&w.service, parts, &routine, Starter::Person, t(START), None)
        .await
        .unwrap_or_else(|e| panic!("decides: {e}"));
    assert_eq!(
        (verdict.decision.state, verdict.freeing),
        (RunState::Starting, Some(last))
    );
}

// The last run's agent idle at the decision, then opened by a person in CLI before the
// carrier frees the folder: the folder is not freed, and the run waits as for a turn.
#[tokio::test]
async fn a_folder_held_by_a_person_is_not_freed() {
    let w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    let (last, agent) = holding(&w, id, false, false).await;
    let routine = w
        .store
        .routine(id)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .unwrap_or_else(|| panic!("the routine"));
    let parts = w.service.run_parts().unwrap_or_else(|| panic!("wired"));
    let verdict = decide(&w.service, parts, &routine, Starter::Person, t(START), None)
        .await
        .unwrap_or_else(|e| panic!("decides: {e}"));
    assert_eq!(verdict.freeing, Some(last));
    w.solo.set_waiting(agent, true);
    let mut row = run_row(id, RunState::Starting, StartedBy::Person);
    row.started_at = Some(t(START));
    insert(&w, &row).await;
    let carried = super::carry::carry_watched(&w.service, parts, row, verdict.freeing).await;
    assert_eq!(
        (carried.state, carried.reason_code),
        (RunState::Skipped, Some(RunReason::LastRunWorking))
    );
    assert!(closed(&w).is_empty(), "the last run was resolved");
    assert!(!w.solo.is_closed(agent));
}

// A run due on a plain folder while the last run's agent waits for its person (in CLI, for
// one) is skipped as waiting.
#[tokio::test]
async fn an_overlap_with_a_person_s_agent_skips_as_waiting() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    holding(&w, id, false, true).await;
    to_due(&mut w).await;
    assert_eq!(
        verdict_of(&due_row(&w, id).await),
        (
            RunState::Skipped,
            Some(RunReason::LastRunWaiting),
            own(RunReason::LastRunWaiting)
        )
    );
}

#[tokio::test]
async fn the_last_run_queued_is_said_so() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    started_run(&w, id, w.web, IntentState::Queued, false).await;
    to_due(&mut w).await;
    assert_eq!(
        verdict_of(&due_row(&w, id).await),
        (
            RunState::Skipped,
            Some(RunReason::LastRunQueued),
            Some("the last run is waiting to start".into())
        )
    );
}

#[tokio::test]
async fn a_held_run_is_not_overlap_for_its_own_release() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let held = run_row(id, RunState::Held, StartedBy::Schedule);
    insert(&w, &held).await;
    let routine = w
        .store
        .routine(id)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .unwrap_or_else(|| panic!("the routine"));
    let parts = w.service.run_parts().unwrap_or_else(|| panic!("wired"));
    let own_release = decide(
        &w.service,
        parts,
        &routine,
        Starter::Release,
        t(START),
        Some(held.id),
    )
    .await
    .unwrap_or_else(|e| panic!("decides: {e}"));
    assert_eq!(own_release.decision.state, RunState::Starting);
    let fresh = decide(
        &w.service,
        parts,
        &routine,
        Starter::Schedule,
        t(START),
        None,
    )
    .await
    .unwrap_or_else(|e| panic!("decides: {e}"));
    assert_eq!(
        (fresh.decision.state, fresh.decision.reason),
        (RunState::Skipped, Some(RunReason::LastRunWorking))
    );
}

#[tokio::test]
async fn a_routine_leaves_the_last_slot_to_a_waiting_alert() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    w.gate
        .alert_waits
        .store(true, std::sync::atomic::Ordering::SeqCst);
    w.gate
        .operations
        .store(2, std::sync::atomic::Ordering::SeqCst);
    to_due(&mut w).await;
    let row = due_row(&w, id).await;
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::Held, Some(RunReason::AlertWaits))
    );
    // With no alert waiting, it may take that slot.
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    w.gate
        .operations
        .store(2, std::sync::atomic::Ordering::SeqCst);
    to_due(&mut w).await;
    assert_eq!(due_row(&w, id).await.state, RunState::Starting);
}

#[tokio::test]
async fn the_starts_lock_is_held_across_decide_and_claim() {
    let mut w = world().await;
    make(&w, "Start of day", w.web, json!({})).await;
    tokio::time::advance(Duration::from_secs(50 * 60 + 20)).await;
    let starts = w.gate.starts_lock();
    let held = starts.lock().await;
    let before = w.gate.calls();
    let mut rc = w.rc.take().unwrap_or_else(|| panic!("the clock"));
    let ticking = tokio::spawn(async move {
        rc.tick().await;
        rc
    });
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        w.gate.calls(),
        before,
        "the gate was asked with the lock held"
    );
    drop(held);
    let rc = ticking
        .await
        .unwrap_or_else(|e| panic!("the tick ran: {e}"));
    w.rc = Some(rc);
    assert!(
        w.gate.calls() > before,
        "the gate was asked once the lock was free"
    );
}

// ---------------------------------------------------------------------------
// The carrier

use super::compose::{compose_message, run_slug, run_title};
use super::fakes::{SendAnswer, SoloCall};
use crate::schedule::due::Schedule;
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::routine::{MissedRuns, RoutineSchedule};

fn new_york() -> Schedule {
    Schedule::parse(&RoutineSchedule {
        zone: "America/New_York".into(),
        times: vec!["50 8 * * 1-5".into()],
        missed: MissedRuns::Once,
    })
    .unwrap_or_else(|e| panic!("the schedule reads: {e:?}"))
}

/// Yields until `id`'s due row is no longer `starting` and every carrier has
/// ended.
pub(super) async fn carried(w: &World, id: RoutineId) -> RoutineRun {
    for _ in 0..10_000 {
        let row = due_row(w, id).await;
        if row.state != RunState::Starting && w.tasks.active_count() == 0 {
            return row;
        }
        tokio::task::yield_now().await;
    }
    panic!("the run's carrier did not end");
}

/// An intent stored in the world's store (and kept by the fake Solo runs) of
/// `routine`'s run `run`, on `repo`, in `state`, with an open agent when
/// `agent`.
pub(super) async fn stored_intent(
    w: &World,
    routine: RoutineId,
    run: Option<RoutineRunId>,
    repo: RepoId,
    state: IntentState,
    agent: bool,
) -> (IntentId, Option<helmsmith_protocol::ids::AgentId>) {
    use helmsmith_agents_service::fixtures::{agent_with_no_set, intent_in};
    use helmsmith_agents_service::rows::agents::AgentRows;
    use helmsmith_intents_service::rows::intents::IntentRows;
    use helmsmith_protocol::intent::{
        IntentOrigin, IntentVersion, RoutineRunOrigin, VersionAuthor,
    };
    let read = w
        .store
        .get_repo(repo)
        .await
        .unwrap_or_else(|e| panic!("reads: {e}"))
        .unwrap_or_else(|| panic!("the repository"));
    let mut intent = intent_in(repo, &format!("old-{}", IntentId::new()), state, false);
    intent.origin = Some(IntentOrigin::Routine(RoutineRunOrigin {
        run_id: run.unwrap_or_default(),
        routine_id: routine,
        label: "Start of day".into(),
        automatic: true,
        records: vec![],
        record_count: 0,
        model: None,
        effort: None,
    }));
    if agent {
        let mut row = agent_with_no_set(&read, PathBuf::from("/wt/old"));
        row.intent_id = Some(intent.id);
        w.store
            .insert_agent(&row)
            .await
            .unwrap_or_else(|e| panic!("writes the agent: {e}"));
        intent.agent_id = Some(row.id);
    }
    let version = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: intent.content.clone(),
        at: intent.created_at,
    };
    w.store
        .insert_intent(&intent, &version)
        .await
        .unwrap_or_else(|e| panic!("writes the intent: {e}"));
    w.solo.adopt(intent.clone());
    (intent.id, intent.agent_id)
}

/// A `started` run of `routine`, `hours` before the start, with a stored
/// intent in `state` (an open agent when `agent`).
async fn old_run(
    w: &World,
    routine: RoutineId,
    repo: RepoId,
    hours: i64,
    state: IntentState,
    agent: bool,
) -> (
    RoutineRun,
    IntentId,
    Option<helmsmith_protocol::ids::AgentId>,
) {
    let mut run = run_row(routine, RunState::Started, StartedBy::Schedule);
    run.due_at = Some(t(START) - TimeDelta::hours(hours));
    run.started_at = Some(t(START) - TimeDelta::hours(hours));
    run.created_at = t(START) - TimeDelta::hours(hours);
    let (intent, agent) = stored_intent(w, routine, Some(run.id), repo, state, agent).await;
    run.intent_id = Some(intent);
    insert(w, &run).await;
    (run, intent, agent)
}

fn closed(w: &World) -> Vec<IntentId> {
    w.solo
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            SoloCall::ResolveAndClose(intent, _) => Some(intent),
            _ => None,
        })
        .collect()
}

#[test]
fn compose_fills_now_and_last_run_only() {
    let ny = new_york();
    let prompt = r#"At {now}, since {last_run}: {name} {"a":1}"#;
    assert_eq!(
        compose_message(
            prompt,
            t("2027-01-11T13:50:00Z"),
            Some(t("2027-01-08T13:50:00Z")),
            Some(&ny)
        ),
        r#"At 2027-01-11 08:50 America/New_York, since 2027-01-08 08:50 America/New_York: {name} {"a":1}"#
    );
    assert_eq!(
        compose_message("{last_run}", t("2027-01-11T13:50:00Z"), None, Some(&ny)),
        "never"
    );
    assert_eq!(
        compose_message("{now}", t("2027-01-11T13:50:00Z"), None, None),
        "2027-01-11 13:50 UTC"
    );
}

#[test]
fn a_run_s_title_is_its_label_and_date() {
    assert_eq!(
        run_title("Start of day", t("2027-01-11T13:50:00Z"), Some(&new_york())),
        "Start of day · Jan 11"
    );
    // Late on the 11th in New York is the 12th in UTC.
    assert_eq!(
        run_title("Start of day", t("2027-01-12T03:00:00Z"), Some(&new_york())),
        "Start of day · Jan 11"
    );
}

#[test]
fn a_run_s_slug_is_free_at_once() {
    let run = RoutineRunId::new();
    let hex: String = run
        .to_string()
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(6)
        .collect();
    let slug = run_slug(t("2027-01-11T13:50:00Z"), Some(&new_york()), run);
    assert_eq!(slug, format!("routine-20270111-{hex}"));
    assert_eq!(slug.len(), 23);
    for label in ["x".repeat(200), "朝の計画".to_owned()] {
        let title = run_title(&label, t("2027-01-11T13:50:00Z"), None);
        assert!(title.starts_with(&label));
        assert!(!slug.contains(&label));
    }
}

#[tokio::test]
async fn a_started_run_has_its_intent() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    to_due(&mut w).await;
    let row = carried(&w, id).await;
    assert_eq!(row.state, RunState::Started);
    let calls = w.solo.calls();
    assert_eq!(calls.len(), 1);
    let SoloCall::MakeAndSend {
        origin,
        title,
        slug,
        message,
        repo,
    } = &calls[0]
    else {
        panic!("a make-and-send: {calls:?}");
    };
    assert_eq!(
        (origin.run_id, origin.routine_id, origin.label.as_str()),
        (row.id, id, "Start of day")
    );
    assert!(origin.automatic && origin.records.is_empty() && origin.record_count == 0);
    assert_eq!(
        (title.as_str(), message.as_str(), *repo),
        ("Start of day · Jan 11", "Plan my day", w.web)
    );
    assert!(slug.starts_with("routine-20270111-"));
    let intent = row
        .intent_id
        .unwrap_or_else(|| panic!("the run names its intent"));
    assert_eq!(
        w.solo.intent(intent).map(|i| i.state),
        Some(IntentState::Sent)
    );
    let states: Vec<RunState> = w
        .bus
        .subscribe(Some(0))
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .backlog
        .into_iter()
        .filter_map(|e| match e.kind {
            EventKind::RoutineRunUpdated(run) if run.id == row.id => Some(run.state),
            _ => None,
        })
        .collect();
    assert_eq!(states, [RunState::Starting, RunState::Started]);
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_queued_answer_is_a_started_run_that_counts_as_going() {
    let mut w = world().await;
    *w.solo.answer.lock().unwrap_or_else(|e| e.into_inner()) = SendAnswer::Queued;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    to_due(&mut w).await;
    let row = carried(&w, id).await;
    assert_eq!(row.state, RunState::Started);
    assert!(row.intent_id.is_some());
    // Tuesday's due time: the last run is going, waiting to start.
    tokio::time::advance(Duration::from_secs(24 * 3600)).await;
    tick(&mut w).await;
    let next = due_row(&w, id).await;
    assert_eq!(
        (next.state, next.reason_code),
        (RunState::Skipped, Some(RunReason::LastRunQueued))
    );
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_refused_send_resolves_the_intent_and_fails_the_run() {
    let mut w = world().await;
    *w.solo.answer.lock().unwrap_or_else(|e| e.into_inner()) = SendAnswer::Refused;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    to_due(&mut w).await;
    let row = carried(&w, id).await;
    assert_eq!(
        verdict_of(&row),
        (
            RunState::Failed,
            Some(RunReason::SendRefused),
            own(RunReason::SendRefused)
        )
    );
    let intent = row
        .intent_id
        .unwrap_or_else(|| panic!("the run names its intent"));
    assert!(w.solo.calls().contains(&SoloCall::ResolveMade(intent)));
    assert!(!row.reason.unwrap_or_default().contains("POISON"));
    no_lock_breach(&w);
}

#[tokio::test]
async fn an_intent_not_made_fails_the_run() {
    let mut w = world().await;
    *w.solo.answer.lock().unwrap_or_else(|e| e.into_inner()) = SendAnswer::NotMade;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    to_due(&mut w).await;
    assert_eq!(
        verdict_of(&carried(&w, id).await),
        (
            RunState::Failed,
            Some(RunReason::IntentNotMade),
            own(RunReason::IntentNotMade)
        )
    );
}

#[tokio::test]
async fn old_runs_past_keep_runs_are_tidied_when_idle() {
    let mut w = world().await;
    w.solo.write_to(w.store.clone());
    let id = make(&w, "Start of day", w.web, json!({"keep_runs": 2})).await;
    let mut old = Vec::new();
    for hours in [5, 4, 3, 2, 1] {
        old.push(old_run(&w, id, w.web, hours, IntentState::Sent, true).await);
    }
    // R3 (the third oldest) mid-turn, R4 waiting for the person.
    w.solo.set_turn(old[2].2.unwrap_or_default(), true);
    w.solo.set_waiting(old[3].2.unwrap_or_default(), true);
    to_due(&mut w).await;
    assert_eq!(carried(&w, id).await.state, RunState::Started);
    assert_eq!(
        closed(&w),
        vec![old[1].1, old[0].1],
        "the two oldest, newest first"
    );
    no_lock_breach(&w);

    // A refusal is logged by its code and the run's id.
    let mut w = world().await;
    w.solo.write_to(w.store.clone());
    *w.solo
        .close_refusal
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some("work_undelivered");
    let id = make(&w, "Start of day", w.web, json!({"keep_runs": 0})).await;
    let (refused, _, _) = old_run(&w, id, w.web, 2, IntentState::Sent, true).await;
    let (log, _capturing) = Log::capture();
    to_due(&mut w).await;
    assert_eq!(carried(&w, id).await.state, RunState::Started);
    let lines = log.lines("work_undelivered");
    assert!(
        lines.iter().any(|l| l.contains(&refused.id.to_string())),
        "{lines:?}"
    );
}

#[tokio::test]
async fn the_carrier_never_runs_under_the_clock() {
    let mut w = world().await;
    let made = w.solo.hold_make();
    let id = make(&w, "Start of day", w.web, json!({})).await;
    to_due(&mut w).await;
    // The carrier reaches its make-and-send before time moves: a carrier
    // still waiting for a store connection when a minute passes would meet
    // the pool's timeout, a store error that ends its run.
    for _ in 0..10_000 {
        if w.solo.made() == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(w.solo.made(), 1, "the run's intent is being made");
    tokio::time::advance(Duration::from_secs(60)).await;
    tick(&mut w).await;
    assert_eq!(due_row(&w, id).await.state, RunState::Starting);
    made.add_permits(1);
    assert_eq!(carried(&w, id).await.state, RunState::Started);
}

#[tokio::test]
async fn a_made_but_unsent_intent_is_resolved_at_start() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let (unsent, unsent_intent, _) = old_run(&w, id, w.web, 3, IntentState::Complete, false).await;
    let (queued, _, _) = old_run(&w, id, w.web, 2, IntentState::Queued, false).await;
    let (sent, _, _) = old_run(&w, id, w.web, 1, IntentState::Sent, true).await;
    let changed = w
        .service
        .settle_runs_at_start()
        .await
        .unwrap_or_else(|e| panic!("settles: {e:?}"));
    assert_eq!(changed.len(), 1);
    assert_eq!(
        (changed[0].id, changed[0].state, changed[0].reason_code),
        (
            unsent.id,
            RunState::Failed,
            Some(RunReason::StoppedWhileStarting)
        )
    );
    assert!(w
        .solo
        .calls()
        .contains(&SoloCall::ResolveMade(unsent_intent)));
    let rows = rows_of(&w, id).await;
    for left in [queued.id, sent.id] {
        assert_eq!(
            rows.iter().find(|r| r.id == left).map(|r| r.state),
            Some(RunState::Started)
        );
    }
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_crash_after_a_claim_is_settled() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let released = run_row(id, RunState::Starting, StartedBy::Schedule);
    insert(&w, &released).await;
    let by_hand = run_row(id, RunState::Starting, StartedBy::Person);
    insert(&w, &by_hand).await;
    let mut made = run_row(id, RunState::Starting, StartedBy::Person);
    made.created_at -= TimeDelta::minutes(5);
    let (intent, _) =
        stored_intent(&w, id, Some(made.id), w.web, IntentState::Complete, false).await;
    insert(&w, &made).await;
    w.service
        .settle_at_start()
        .await
        .unwrap_or_else(|e| panic!("1a settles: {e:?}"));
    w.service
        .settle_runs_at_start()
        .await
        .unwrap_or_else(|e| panic!("settles: {e:?}"));
    let rows = rows_of(&w, id).await;
    for run in [released.id, by_hand.id, made.id] {
        let row = rows
            .iter()
            .find(|r| r.id == run)
            .unwrap_or_else(|| panic!("the row"));
        assert_eq!(
            (row.state, row.reason_code),
            (RunState::Failed, Some(RunReason::StoppedWhileStarting))
        );
    }
    assert!(w.solo.calls().contains(&SoloCall::ResolveMade(intent)));
}

#[tokio::test]
async fn keep_runs_zero_keeps_the_run_just_started() {
    let mut w = world().await;
    w.solo.write_to(w.store.clone());
    let id = make(&w, "Start of day", w.web, json!({"keep_runs": 0})).await;
    let (_, older, _) = old_run(&w, id, w.web, 2, IntentState::Sent, true).await;
    to_due(&mut w).await;
    let row = carried(&w, id).await;
    assert_eq!(row.state, RunState::Started);
    assert_eq!(
        closed(&w),
        vec![older],
        "the older is tidied, the new one is not"
    );
}

#[tokio::test]
async fn the_carrier_frees_only_the_decided_intent() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    // Its last run was on the plain folder, before its repository changed.
    let (_, intent, agent) = old_run(&w, id, w.docs, 2, IntentState::Sent, true).await;
    w.solo.set_holder(
        w.docs,
        Some(FolderHolder::Routine {
            routine: id,
            intent,
            agent,
        }),
    );
    to_due(&mut w).await;
    assert_eq!(carried(&w, id).await.state, RunState::Started);
    assert!(closed(&w).is_empty(), "the old run is left alone");
}

#[tokio::test]
async fn no_prompt_label_or_message_in_the_carrier_s_logs() {
    let (log, _capturing) = Log::capture();
    for answer in [SendAnswer::Sent, SendAnswer::Refused] {
        let mut w = world().await;
        *w.solo.answer.lock().unwrap_or_else(|e| e.into_inner()) = answer;
        let id = make(
            &w,
            "Start of day POISON-L",
            w.web,
            json!({"prompt": "Plan POISON-P at {now}"}),
        )
        .await;
        to_due(&mut w).await;
        carried(&w, id).await;
    }
    assert!(log.lines("POISON").is_empty(), "{:?}", log.lines("POISON"));
    assert!(!log.lines("a routine's run changed").is_empty());
}

// ---------------------------------------------------------------------------
// Held runs

use super::fakes::WithdrawAnswer;
use crate::error::RoutineError;
use helmsmith_protocol::agent::AgentProgram;
use tokio_util::sync::CancellationToken;

/// A held row of `routine` due `minutes` before the start, started by
/// `by`, held for `reason` with `sentence` (else the reason's own).
async fn held_row(
    w: &World,
    routine: RoutineId,
    minutes: i64,
    by: StartedBy,
    reason: RunReason,
    sentence: Option<&str>,
) -> RoutineRun {
    let mut run = run_row(routine, RunState::Held, by);
    run.due_at = Some(t(START) - TimeDelta::minutes(minutes));
    run.created_at = t(START) - TimeDelta::minutes(minutes);
    run.reason_code = Some(reason);
    run.reason = sentence.map_or_else(|| own(reason), |s| Some(s.to_owned()));
    insert(w, &run).await;
    run
}

async fn row(w: &World, routine: RoutineId, id: RoutineRunId) -> RoutineRun {
    rows_of(w, routine)
        .await
        .into_iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("the row {id}"))
}

/// Lets the spawned carriers run.
async fn settle_tasks(w: &World) {
    for _ in 0..10_000 {
        if w.tasks.active_count() == 0 {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("the carriers did not end");
}

fn updates_of(w: &World, id: RoutineRunId) -> usize {
    w.bus
        .subscribe(Some(0))
        .unwrap_or_else(|e| panic!("subscribes: {e:?}"))
        .backlog
        .into_iter()
        .filter(|e| matches!(&e.kind, EventKind::RoutineRunUpdated(run) if run.id == id))
        .count()
}

#[tokio::test]
async fn a_held_run_ends_at_the_next_due_time() {
    let mut w = world().await;
    let id = make(
        &w,
        "Start of day",
        w.web,
        json!({"schedule": {"zone": "America/New_York", "times": ["0 */4 * * *"]}}),
    )
    .await;
    let held = held_row(
        &w,
        id,
        0,
        StartedBy::Schedule,
        RunReason::AtOnce,
        Some(AT_ONCE),
    )
    .await;
    w.gate.set(
        &w.gate.slot,
        Some(refusal("automatic_at_once", AT_ONCE, true)),
    );
    // 12:00:20 New York time: the 08:00 row's bound, and the next due time.
    tokio::time::advance(Duration::from_secs(4 * 3600 + 20)).await;
    tick(&mut w).await;
    assert_eq!(
        verdict_of(&row(&w, id, held.id).await),
        (
            RunState::NotRun,
            Some(RunReason::HeldTooLong),
            Some(AT_ONCE.into())
        ),
        "it keeps the hold's sentence"
    );
    let rows = rows_of(&w, id).await;
    let held_now: Vec<_> = rows.iter().filter(|r| r.state == RunState::Held).collect();
    assert_eq!(held_now.len(), 1, "one held row per routine");
    assert_eq!(held_now[0].due_at, Some(t("2027-01-11T17:00:00Z")));
}

#[tokio::test]
async fn a_night_asleep_releases_catch_ups_one_at_a_time() {
    let mut w = world().await;
    w.solo
        .new_turns
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let mut held = Vec::new();
    for (n, label) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
        let id = make(&w, label, w.web, json!({})).await;
        let minutes = 10 - i64::try_from(n).unwrap_or_default();
        held.push((
            id,
            held_row(
                &w,
                id,
                minutes,
                StartedBy::CatchUp,
                RunReason::CatchingUp,
                None,
            )
            .await,
        ));
    }
    let mut started = Vec::new();
    for _ in 0..18 {
        tick(&mut w).await;
        settle_tasks(&w).await;
        let mut going = 0;
        for (id, run) in &held {
            let read = row(&w, *id, run.id).await;
            if matches!(read.state, RunState::Starting | RunState::Started) {
                going += 1;
                if !started.iter().any(|(r, _)| *r == run.id) {
                    started.push((run.id, read.started_at.unwrap_or_default()));
                }
            }
        }
        assert!(going <= 3, "{going} going at once");
        tokio::time::advance(Duration::from_secs(10)).await;
    }
    let order: Vec<_> = started.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        order,
        held.iter().take(3).map(|(_, r)| r.id).collect::<Vec<_>>(),
        "the three oldest, in due-time order"
    );
    for pair in started.windows(2) {
        assert!(
            pair[1].1 - pair[0].1 >= TimeDelta::seconds(30),
            "{started:?}"
        );
    }
    no_lock_breach(&w);
}

#[tokio::test]
async fn five_routines_held_by_a_window_start_three_when_it_lifts() {
    let w = world().await;
    w.solo
        .new_turns
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let plan = "this daemon's limits hold new agents now: Claude Code's plan limit is reached";
    w.gate
        .set(&w.gate.limits, Some(refusal("limits_hold", plan, false)));
    let mut ids = Vec::new();
    for label in ["A", "B", "C", "D", "E"] {
        ids.push(make(&w, label, w.web, json!({})).await);
    }
    let runs = Arc::new(RoutineRuns::new(w.service.clone()));
    let handle = w.service.start_clock(
        ClockParts {
            due_runs: runs.clone(),
            starts: Some(w.gate.starts_lock()),
        },
        CancellationToken::new(),
    );
    let mut ticks = handle.ticks();
    // To 08:50:20: five due times, each held by the plan's window.
    for _ in 0..200 {
        tokio::time::advance(Duration::from_secs(30)).await;
        settle_tasks(&w).await;
        let held = rows_of_all(&w, &ids, RunState::Held).await;
        if held == 5 {
            break;
        }
    }
    assert_eq!(rows_of_all(&w, &ids, RunState::Held).await, 5);
    let seen = ticks.borrow_and_update().0;
    // The window lifts: the update wakes the clock at once.
    w.gate.set(&w.gate.limits, None);
    w.bus.publish(EventKind::ProgramsUpdated {});
    // Yields only (no time passes); the tick's reads answer from SQLite's
    // own thread, so the bound is generous.
    for _ in 0..20_000 {
        if ticks.borrow().0 > seen {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(
        ticks.borrow().0 > seen,
        "the update woke the clock with no time passing"
    );
    settle_tasks(&w).await;
    assert_eq!(rows_of_all(&w, &ids, RunState::Started).await, 1);
    // The loop stops; the same runs are ticked by hand, so time moves only
    // between ticks.
    handle.shutdown().await;
    let mut rc = RoutineClock::new(
        w.service.clone(),
        ClockParts {
            due_runs: runs,
            starts: Some(w.gate.starts_lock()),
        },
    );
    // Over two minutes, at most three work, 30 s apart.
    for _ in 0..12 {
        tokio::time::advance(Duration::from_secs(10)).await;
        rc.tick().await;
        settle_tasks(&w).await;
        assert!(rows_of_all(&w, &ids, RunState::Started).await <= 3);
    }
    let mut times = Vec::new();
    for id in &ids {
        for r in rows_of(&w, *id).await {
            if r.state == RunState::Started {
                times.push(r.started_at.unwrap_or_default());
            }
        }
    }
    times.sort();
    assert_eq!(times.len(), 3);
    for pair in times.windows(2) {
        assert!(pair[1] - pair[0] >= TimeDelta::seconds(30), "{times:?}");
    }
}

async fn rows_of_all(w: &World, ids: &[RoutineId], state: RunState) -> usize {
    let mut n = 0;
    for id in ids {
        n += rows_of(w, *id)
            .await
            .iter()
            .filter(|r| r.state == state)
            .count();
    }
    n
}

#[tokio::test]
async fn the_clock_wakes_for_the_next_release() {
    let mut w = world().await;
    w.solo
        .new_turns
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let a = make(&w, "A", w.web, json!({})).await;
    let b = make(&w, "B", w.web, json!({})).await;
    held_row(&w, a, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    let second = held_row(&w, b, 9, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    tick(&mut w).await; // the first release, at 0 s
    settle_tasks(&w).await;
    tokio::time::advance(Duration::from_secs(10)).await;
    let rc = w.rc.as_ref().unwrap_or_else(|| panic!("the clock"));
    assert_eq!(
        rc.sleep_after(TickKind::Normal).await,
        Duration::from_secs(20),
        "until the next release, not the next due time"
    );
    // The second is held by a limit for ten minutes: a release already due
    // never makes the clock spin.
    w.gate
        .set(&w.gate.limits, Some(refusal("limits_hold", MEMORY, false)));
    tokio::time::advance(Duration::from_secs(20)).await;
    tick(&mut w).await;
    assert_eq!(row(&w, b, second.id).await.state, RunState::Held);
    tokio::time::advance(Duration::from_secs(5)).await;
    let rc = w.rc.as_ref().unwrap_or_else(|| panic!("the clock"));
    assert_eq!(
        rc.sleep_after(TickKind::Normal).await,
        Duration::from_secs(30)
    );
}

#[tokio::test]
async fn an_update_wakes_the_clock_only_with_a_held_row() {
    let w = world().await;
    make(&w, "Start of day", w.web, json!({})).await;
    let handle = w.service.start_clock(
        ClockParts {
            due_runs: Arc::new(RoutineRuns::new(w.service.clone())),
            starts: Some(w.gate.starts_lock()),
        },
        CancellationToken::new(),
    );
    let mut ticks = handle.ticks();
    for _ in 0..2000 {
        if ticks.borrow_and_update().0 > 0 {
            break;
        }
        tokio::task::yield_now().await;
    }
    let seen = ticks.borrow().0;
    w.bus.publish(EventKind::ProgramsUpdated {});
    for _ in 0..2000 {
        tokio::task::yield_now().await;
    }
    assert_eq!(ticks.borrow().0, seen, "no held row: no tick");
    handle.shutdown().await;
}

#[tokio::test]
async fn a_release_comes_before_a_fresh_due_time() {
    let mut w = world().await;
    // A runs at noon: its catch-up's bound is past this tick.
    let a = make(
        &w,
        "A",
        w.web,
        json!({"schedule": {"zone": "America/New_York", "times": ["0 12 * * *"]}}),
    )
    .await;
    let b = make(&w, "B", w.web, json!({})).await;
    let caught = held_row(&w, a, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    w.solo
        .new_turns
        .store(true, std::sync::atomic::Ordering::SeqCst);
    w.gate
        .operations
        .store(2, std::sync::atomic::Ordering::SeqCst);
    to_due(&mut w).await;
    assert_ne!(
        row(&w, a, caught.id).await.state,
        RunState::Held,
        "released"
    );
    let fresh = due_row(&w, b).await;
    assert_eq!(
        (fresh.state, fresh.reason_code),
        (RunState::Held, Some(RunReason::AtOnce))
    );
}

#[tokio::test]
async fn a_held_run_s_program_becomes_probing() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let held = held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    let probing = "Claude Code is held on this runtime and is being tried again";
    w.gate.set(
        &w.gate.program,
        Some(refusal("program_held", probing, false)),
    );
    tick(&mut w).await;
    assert_eq!(
        verdict_of(&row(&w, id, held.id).await),
        (
            RunState::Held,
            Some(RunReason::ProgramHeld),
            Some(probing.into())
        )
    );
    settle_tasks(&w).await;
    assert_eq!(w.solo.made(), 0);
}

#[tokio::test]
async fn a_run_held_by_its_own_cause_does_not_block_the_others() {
    let mut w = world().await;
    let a = make(&w, "A", w.web, json!({"program": "codex"})).await;
    let b = make(&w, "B", w.web, json!({})).await;
    let codex = "Codex is held on this runtime";
    let first = held_row(
        &w,
        a,
        10,
        StartedBy::CatchUp,
        RunReason::ProgramHeld,
        Some(codex),
    )
    .await;
    let second = held_row(&w, b, 9, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    *w.gate
        .program_only
        .lock()
        .unwrap_or_else(|e| e.into_inner()) =
        Some((AgentProgram::Codex, refusal("program_held", codex, false)));
    tick(&mut w).await;
    settle_tasks(&w).await;
    assert_eq!(row(&w, a, first.id).await.state, RunState::Held);
    assert_eq!(updates_of(&w, first.id), 0, "not republished");
    assert_eq!(row(&w, b, second.id).await.state, RunState::Started);
}

#[tokio::test]
async fn a_slot_refusal_stops_the_walk() {
    let mut w = world().await;
    let a = make(&w, "A", w.web, json!({})).await;
    let b = make(&w, "B", w.web, json!({})).await;
    let first = held_row(&w, a, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    let second = held_row(&w, b, 9, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    w.gate.set(
        &w.gate.slot,
        Some(refusal("automatic_at_once", AT_ONCE, true)),
    );
    tick(&mut w).await;
    assert_eq!(
        row(&w, a, first.id).await.reason_code,
        Some(RunReason::AtOnce)
    );
    assert_eq!(
        row(&w, b, second.id).await.reason_code,
        Some(RunReason::CatchingUp),
        "the younger was not decided"
    );
}

#[tokio::test]
async fn the_day_s_fifty_stops_the_walk() {
    let mut w = world().await;
    let a = make(&w, "A", w.web, json!({})).await;
    let b = make(&w, "B", w.web, json!({})).await;
    let first = held_row(&w, a, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    let second = held_row(&w, b, 9, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    w.gate.set(
        &w.gate.day,
        Some(refusal("automatic_ceiling", "operations' ceiling", true)),
    );
    tick(&mut w).await;
    assert_eq!(
        verdict_of(&row(&w, a, first.id).await),
        (
            RunState::NotRun,
            Some(RunReason::DaemonCeiling),
            own(RunReason::DaemonCeiling)
        )
    );
    assert_eq!(row(&w, b, second.id).await.state, RunState::Held);
    assert_eq!(
        row(&w, b, second.id).await.reason_code,
        Some(RunReason::CatchingUp)
    );
}

#[tokio::test]
async fn a_paused_routine_s_held_run_never_starts() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let held = held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    w.service
        .set_enabled(id, false)
        .await
        .unwrap_or_else(|e| panic!("pauses: {e:?}"));
    // A routine gone between its delete and the tick.
    let gone = RoutineId::new();
    let orphan = held_row(&w, gone, 9, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    tick(&mut w).await;
    settle_tasks(&w).await;
    assert_eq!(
        verdict_of(&row(&w, id, held.id).await),
        (
            RunState::NotRun,
            Some(RunReason::RoutinePaused),
            own(RunReason::RoutinePaused)
        )
    );
    assert_eq!(
        row(&w, gone, orphan.id).await.reason_code,
        Some(RunReason::RoutineDeleted)
    );
    assert_eq!(w.solo.made(), 0, "no carrier ran");
}

#[tokio::test]
async fn a_pause_between_the_bounds_and_the_claim_starts_nothing() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let held = held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    w.solo
        .on_next_queue_check(w.store.clone(), "UPDATE routines SET enabled = 0");
    tick(&mut w).await;
    settle_tasks(&w).await;
    assert_eq!(w.solo.made(), 0, "no carrier ran");
    assert_eq!(row(&w, id, held.id).await.state, RunState::Held);
}

/// An automatic run `started` 13 hours ago, its stored intent in `state`.
async fn queued_past_bound(
    w: &World,
    routine: RoutineId,
    state: IntentState,
) -> (RoutineRun, IntentId) {
    let mut run = run_row(routine, RunState::Started, StartedBy::Schedule);
    run.due_at = Some(t(START) - TimeDelta::hours(13));
    run.started_at = run.due_at;
    let (intent, _) = stored_intent(w, routine, Some(run.id), w.web, state, false).await;
    run.intent_id = Some(intent);
    insert(w, &run).await;
    (run, intent)
}

#[tokio::test]
async fn a_queued_run_is_withdrawn_at_its_bound() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let (run, intent) = queued_past_bound(&w, id, IntentState::Queued).await;
    tick(&mut w).await;
    assert!(w
        .solo
        .calls()
        .contains(&SoloCall::WithdrawAndResolve(intent)));
    assert_eq!(
        verdict_of(&row(&w, id, run.id).await),
        (
            RunState::NotRun,
            Some(RunReason::QueuedTooLong),
            own(RunReason::QueuedTooLong)
        )
    );
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_queued_run_that_starts_at_its_bound_is_left_started() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let (run, _) = queued_past_bound(&w, id, IntentState::Queued).await;
    *w.solo
        .withdraw_answer
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(WithdrawAnswer::NotWaiting);
    tick(&mut w).await;
    assert_eq!(row(&w, id, run.id).await.state, RunState::Started);
    assert!(!w
        .solo
        .calls()
        .iter()
        .any(|c| matches!(c, SoloCall::ResolveMade(_))));
}

#[tokio::test]
async fn the_bounds_hold_no_starts_lock_while_they_withdraw() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let (_, intent) = queued_past_bound(&w, id, IntentState::Queued).await;
    let withdraw = w.solo.hold_withdraw();
    let mut rc = w.rc.take().unwrap_or_else(|| panic!("the clock"));
    let ticking = tokio::spawn(async move {
        rc.tick().await;
        rc
    });
    for _ in 0..10_000 {
        if w.solo
            .calls()
            .contains(&SoloCall::WithdrawAndResolve(intent))
        {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(w
        .solo
        .calls()
        .contains(&SoloCall::WithdrawAndResolve(intent)));
    let starts = w.gate.starts_lock();
    assert!(
        starts.try_lock().is_ok(),
        "the starts lock is free while the withdraw waits"
    );
    withdraw.add_permits(1);
    w.rc = Some(
        ticking
            .await
            .unwrap_or_else(|e| panic!("the tick ran: {e}")),
    );
}

#[tokio::test]
async fn a_queued_intent_the_person_resolved_cancels_its_run() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let mut run = run_row(id, RunState::Started, StartedBy::Schedule);
    let (intent, _) =
        stored_intent(&w, id, Some(run.id), w.web, IntentState::Resolved, false).await;
    run.intent_id = Some(intent);
    insert(&w, &run).await;
    tick(&mut w).await;
    assert_eq!(
        verdict_of(&row(&w, id, run.id).await),
        (
            RunState::NotRun,
            Some(RunReason::Cancelled),
            own(RunReason::Cancelled)
        )
    );
}

#[tokio::test]
async fn cancel_ends_a_run_waiting_to_start() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    // A held run.
    let held = held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    let cancelled = w
        .service
        .cancel_run(id, held.id)
        .await
        .unwrap_or_else(|e| panic!("cancels: {e:?}"));
    assert_eq!(
        verdict_of(&cancelled),
        (
            RunState::NotRun,
            Some(RunReason::Cancelled),
            own(RunReason::Cancelled)
        )
    );
    assert_eq!(updates_of(&w, held.id), 1);
    // A Run now whose intent waits in the queue.
    let (queued, intent, _) = started_run(&w, id, w.web, IntentState::Queued, false).await;
    let cancelled = w
        .service
        .cancel_run(id, queued.id)
        .await
        .unwrap_or_else(|e| panic!("cancels: {e:?}"));
    assert_eq!(cancelled.reason_code, Some(RunReason::Cancelled));
    assert!(w
        .solo
        .calls()
        .contains(&SoloCall::WithdrawAndResolve(intent)));
    // The same, its intent started first.
    let (raced, _, _) = started_run(&w, id, w.web, IntentState::Queued, false).await;
    *w.solo
        .withdraw_answer
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(WithdrawAnswer::NotWaiting);
    assert!(matches!(
        w.service.cancel_run(id, raced.id).await,
        Err(RoutineError::RunNotHeld)
    ));
    assert_eq!(row(&w, id, raced.id).await.state, RunState::Started);
    // A run whose agent works.
    let (working, _, _) = started_run(&w, id, w.web, IntentState::Sent, true).await;
    assert!(matches!(
        w.service.cancel_run(id, working.id).await,
        Err(RoutineError::RunNotHeld)
    ));
}

#[tokio::test]
async fn a_release_that_loses_its_row_starts_nothing() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    w.solo.on_next_queue_check(
        w.store.clone(),
        "DELETE FROM routine_runs WHERE state = 'held'",
    );
    tick(&mut w).await;
    settle_tasks(&w).await;
    assert_eq!(w.solo.made(), 0, "no carrier ran");
}

#[tokio::test]
async fn a_release_has_one_carrier() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    w.service.recount().await;
    let before = w.service.keeping_up();
    tick(&mut w).await;
    assert_eq!(
        w.service.keeping_up(),
        before - 1,
        "the held row is no longer kept"
    );
    for _ in 0..3 {
        settle_tasks(&w).await;
        tokio::time::advance(Duration::from_secs(30)).await;
        tick(&mut w).await;
    }
    settle_tasks(&w).await;
    assert_eq!(w.solo.made(), 1, "one carrier");
}

#[tokio::test]
async fn a_wake_tick_releases_nothing() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let caught = held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    let other = make(&w, "Nightly deps", w.web, json!({})).await;
    let past = held_row(
        &w,
        other,
        13 * 60,
        StartedBy::Schedule,
        RunReason::AtOnce,
        None,
    )
    .await;
    w.clock.sleep_for(Duration::from_secs(600));
    for _ in 0..3 {
        assert_eq!(tick(&mut w).await.kind, TickKind::Wake);
        settle_tasks(&w).await;
        assert_eq!(row(&w, id, caught.id).await.state, RunState::Held);
        assert_eq!(
            row(&w, other, past.id).await.state,
            RunState::Held,
            "no bound pass"
        );
        tokio::time::advance(Duration::from_secs(5)).await;
    }
    assert_eq!(w.solo.made(), 0);
}

// ---------------------------------------------------------------------------
// Run now

fn working_of<T: std::fmt::Debug>(answer: Result<T, RoutineError>) -> String {
    match answer {
        Err(RoutineError::Working(sentence)) => sentence,
        other => panic!("expected routine_working, got {other:?}"),
    }
}

fn cap_of<T: std::fmt::Debug>(answer: Result<T, RoutineError>) -> (String, bool) {
    match answer {
        Err(RoutineError::Cap { message, own }) => (message, own),
        other => panic!("expected routine_cap, got {other:?}"),
    }
}

#[tokio::test]
async fn run_now_is_refused_at_the_routine_s_cap_and_the_day_s_50() {
    let w = world().await;
    let id = make(
        &w,
        "Start of day",
        w.web,
        json!({"runs_a_day": {"limit": 1}}),
    )
    .await;
    let mut earlier = run_row(id, RunState::Started, StartedBy::Person);
    earlier.created_at -= TimeDelta::hours(1);
    insert(&w, &earlier).await;
    assert_eq!(
        cap_of(w.service.run_now(id).await),
        (
            "Start of day has run 1 times today, its cap.".to_owned(),
            true
        )
    );
    let other = make(&w, "Nightly deps", w.web, json!({})).await;
    w.gate.set(
        &w.gate.day,
        Some(refusal("automatic_ceiling", "operations' ceiling", true)),
    );
    assert_eq!(
        cap_of(w.service.run_now(other).await),
        (
            "This daemon has started 50 routine runs and automatic operations in the last 24 \
             hours, its ceiling."
                .to_owned(),
            false
        )
    );
    assert_eq!(rows_of(&w, other).await.len(), 0, "no row written");
}

#[tokio::test]
async fn run_now_while_held_is_routine_working() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    held_row(&w, id, 10, StartedBy::CatchUp, RunReason::CatchingUp, None).await;
    assert_eq!(
        working_of(w.service.run_now(id).await),
        "A run is waiting to start. Cancel it, or wait."
    );
}

#[tokio::test]
async fn run_now_while_the_last_run_is_queued_says_so() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    started_run(&w, id, w.web, IntentState::Queued, false).await;
    assert_eq!(
        working_of(w.service.run_now(id).await),
        "The last run is waiting to start. Cancel it, or wait."
    );
}

#[tokio::test]
async fn run_now_while_another_routine_works_on_the_folder_is_refused() {
    let w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    let other = make(&w, "Nightly deps", w.web, json!({})).await;
    holding(&w, other, true, false).await;
    let before = rows_of(&w, id).await.len();
    assert_eq!(
        working_of(w.service.run_now(id).await),
        "Another routine's run is using this folder."
    );
    assert_eq!(rows_of(&w, id).await.len(), before, "no row written");
}

#[tokio::test]
async fn run_now_never_counts_in_the_slot() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    w.gate.set(
        &w.gate.slot,
        Some(refusal("automatic_at_once", AT_ONCE, true)),
    );
    let run = w
        .service
        .run_now(id)
        .await
        .unwrap_or_else(|e| panic!("runs: {e:?}"));
    assert_eq!(
        (run.state, run.started_by, run.automatic),
        (RunState::Started, StartedBy::Person, false)
    );
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_hundred_routines_run_by_hand_stop_at_fifty() {
    let w = world().await;
    let mut ids = Vec::new();
    for n in 0..100 {
        let spec = routine(json!({
            "label": format!("Routine {n}"), "prompt": "Plan my day",
            "repository": w.web, "runs_a_day": "no_limit"
        }));
        let made = w
            .service
            .create(SaveRoutine {
                routine: spec,
                by: ChangedBy::App,
            })
            .await
            .unwrap_or_else(|e| panic!("makes routine {n}: {e:?}"));
        ids.push(made.id);
    }
    let (mut started, mut refused) = (0, 0);
    for id in ids {
        match w.service.run_now(id).await {
            Ok(_) => started += 1,
            Err(RoutineError::Cap { own: false, .. }) => refused += 1,
            Err(e) => panic!("unexpected: {e:?}"),
        }
    }
    assert_eq!((started, refused), (50, 50));
}

#[tokio::test]
async fn run_now_on_a_paused_routine_runs() {
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    w.service
        .set_enabled(id, false)
        .await
        .unwrap_or_else(|e| panic!("pauses: {e:?}"));
    let run = w
        .service
        .run_now(id)
        .await
        .unwrap_or_else(|e| panic!("runs: {e:?}"));
    assert_eq!(run.state, RunState::Started);
}

#[tokio::test]
async fn run_now_holds_no_lock_while_it_starts() {
    let mut w = world().await;
    let made = w.solo.hold_make();
    let id = make(&w, "Start of day", w.web, json!({})).await;
    make(&w, "Nightly deps", w.web, json!({})).await;
    let service = w.service.clone();
    let running = tokio::spawn(async move { service.run_now(id).await });
    for _ in 0..10_000 {
        if w.solo.made() == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(w.solo.made(), 1, "the run's intent is being made");
    // The clock's tick for the other routine takes the starts lock and ends.
    let report = to_due(&mut w).await;
    assert!(!report.written.is_empty());
    made.add_permits(10);
    let run = running
        .await
        .unwrap_or_else(|e| panic!("the run ended: {e}"))
        .unwrap_or_else(|e| panic!("it ran: {e:?}"));
    assert_eq!(run.state, RunState::Started);
}

#[tokio::test]
async fn the_preview_writes_nothing() {
    let w = world().await;
    let id = make(
        &w,
        "Start of day",
        w.web,
        json!({"prompt": "Plan my day; last {last_run}"}),
    )
    .await;
    let seq = w.bus.latest_seq();
    let preview = w
        .service
        .preview_run(id)
        .await
        .unwrap_or_else(|e| panic!("previews: {e:?}"));
    assert_eq!(preview.message, "Plan my day; last never");
    assert_eq!(
        (
            preview.repository,
            preview.records,
            preview.left_out,
            preview.place
        ),
        (w.web, 0, 0, helmsmith_protocol::agent::Isolation::Worktree)
    );
    assert!(rows_of(&w, id).await.is_empty());
    assert!(w.solo.calls().is_empty());
    assert_eq!(w.bus.latest_seq(), seq, "nothing published");
}

#[tokio::test]
async fn run_now_resolves_the_folder_s_idle_last_run_first() {
    let w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    let (last, _) = holding(&w, id, false, false).await;
    w.service
        .run_now(id)
        .await
        .unwrap_or_else(|e| panic!("runs: {e:?}"));
    let calls = w.solo.calls();
    let freed = calls
        .iter()
        .position(|c| {
            *c == SoloCall::ResolveAndClose(last, w.solo.intent(last).and_then(|i| i.agent_id))
        })
        .unwrap_or_else(|| panic!("the last run was freed: {calls:?}"));
    let made = calls
        .iter()
        .position(|c| matches!(c, SoloCall::MakeAndSend { .. }))
        .unwrap_or_else(|| panic!("the intent was made"));
    assert!(freed < made, "freed before the new intent was made");
}

// ---------------------------------------------------------------------------
// A carrier that fails

use super::carry::{CARRIER_FAILED, CARRIER_STOPPED, STILL_STARTING};
use super::ports::RunGate;

/// The fake gate's slot for a routine, with two operations of its own
/// starting: free when no routine's run holds the third.
async fn third_slot(w: &World) -> Option<&'static str> {
    w.gate
        .operations
        .store(2, std::sync::atomic::Ordering::SeqCst);
    let now = w.service.now();
    let refused = w
        .gate
        .slot_refusal(now)
        .await
        .unwrap_or_else(|e| panic!("checks the slot: {e}"));
    w.gate
        .operations
        .store(0, std::sync::atomic::Ordering::SeqCst);
    refused.map(|r| r.code)
}

#[tokio::test]
async fn a_carrier_that_errs_frees_its_slot_at_once() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.docs, json!({})).await;
    // Another routine's idle run holds the plain folder: the carrier reads
    // the folder again before it frees it, and that read fails.
    let other = RoutineId::new();
    let (intent, agent) = w
        .solo
        .add_intent(Some(other), w.docs, IntentState::Sent, true);
    w.solo.set_holder(
        w.docs,
        Some(FolderHolder::Routine {
            routine: other,
            intent,
            agent,
        }),
    );
    w.solo
        .fail_holder_off_lock
        .store(true, std::sync::atomic::Ordering::SeqCst);
    to_due(&mut w).await;
    let row = carried(&w, id).await;
    assert_eq!(
        (row.state, row.reason_code, row.reason.as_deref()),
        (
            RunState::NotRun,
            Some(RunReason::CouldNotStart),
            Some(CARRIER_FAILED)
        )
    );
    assert_eq!(w.solo.made(), 0);
    assert_eq!(third_slot(&w).await, None, "the slot is free again");
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_carrier_that_panics_frees_its_slot_at_once() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    w.solo
        .panic_make
        .store(true, std::sync::atomic::Ordering::SeqCst);
    to_due(&mut w).await;
    let row = carried(&w, id).await;
    assert_eq!(
        (row.state, row.reason_code, row.reason.as_deref()),
        (
            RunState::NotRun,
            Some(RunReason::CouldNotStart),
            Some(CARRIER_STOPPED)
        )
    );
    assert_eq!(third_slot(&w).await, None, "the slot is free again");
    // Run now's carrier is watched alike: its run ends, and Run now answers
    // with that row.
    let w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    w.solo
        .panic_make
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let row = w
        .service
        .run_now(id)
        .await
        .unwrap_or_else(|e| panic!("runs: {e:?}"));
    assert_eq!(
        (row.state, row.reason.as_deref()),
        (RunState::NotRun, Some(CARRIER_STOPPED))
    );
    assert_eq!(rows_of(&w, id).await[0].state, RunState::NotRun);
}

#[tokio::test]
async fn a_run_still_starting_after_ten_minutes_is_ended_by_the_watchdog() {
    let mut w = world().await;
    let made = w.solo.hold_make();
    let id = make(&w, "Start of day", w.web, json!({})).await;
    to_due(&mut w).await;
    for _ in 0..10_000 {
        if w.solo.made() == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    // Nine minutes on, the carrier still waits in its make-and-send.
    tokio::time::advance(Duration::from_secs(9 * 60)).await;
    tick(&mut w).await;
    assert_eq!(due_row(&w, id).await.state, RunState::Starting);
    assert_eq!(third_slot(&w).await, Some("automatic_at_once"));
    // Past ten minutes, the next tick ends it, and its slot is free.
    tokio::time::advance(Duration::from_secs(61)).await;
    tick(&mut w).await;
    let row = due_row(&w, id).await;
    assert_eq!(
        (row.state, row.reason_code, row.reason.as_deref()),
        (
            RunState::NotRun,
            Some(RunReason::CouldNotStart),
            Some(STILL_STARTING)
        )
    );
    assert_eq!(third_slot(&w).await, None, "the slot is free again");
    // A carrier that still sends its intent after that says so: the run
    // started, late.
    made.add_permits(1);
    settle_tasks(&w).await;
    let row = due_row(&w, id).await;
    assert_eq!(row.state, RunState::Started);
    assert!(row.intent_id.is_some());
    no_lock_breach(&w);
}

/// The watchdog found the run's intent made and wrote the run `started`
/// with it; the carrier's Send then refused it. The run ends `failed`, not
/// left `started` over a resolved intent.
#[tokio::test]
async fn a_late_refusal_ends_a_run_the_watchdog_marked_started() {
    let mut w = world().await;
    let made = w.solo.hold_make();
    *w.solo.answer.lock().unwrap_or_else(|e| e.into_inner()) = SendAnswer::Refused;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    to_due(&mut w).await;
    for _ in 0..10_000 {
        if w.solo.made() == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    let run = due_row(&w, id).await;
    assert_eq!(run.state, RunState::Starting);
    let intent = helmsmith_protocol::ids::IntentId::new();
    w.solo.make_as(intent);
    super::fakes::write_made_intent(&w.store, intent, w.web, id, run.id).await;
    tokio::time::advance(Duration::from_secs(10 * 60 + 1)).await;
    tick(&mut w).await;
    let row = due_row(&w, id).await;
    assert_eq!(
        (row.state, row.intent_id),
        (RunState::Started, Some(intent))
    );
    made.add_permits(1);
    settle_tasks(&w).await;
    let row = due_row(&w, id).await;
    assert_eq!(
        (row.state, row.reason_code, row.intent_id),
        (RunState::Failed, Some(RunReason::SendRefused), Some(intent))
    );
    no_lock_breach(&w);
}

/// A routine saved with a document kind before the save refused it: its
/// run fails at once, makes no intent and holds no slot.
#[tokio::test]
async fn a_saved_document_kind_routine_fails_its_run_cleanly() {
    let w = world().await;
    let id = make(&w, "Design it", w.web, json!({})).await;
    sqlx::query(
        "UPDATE routines SET spec_json = json_set(spec_json, '$.kind', 'design') WHERE id = ?",
    )
    .bind(id.to_string())
    .execute(w.store.writer())
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let row = w
        .service
        .run_now(id)
        .await
        .unwrap_or_else(|e| panic!("Run now: {e:?}"));
    let row = if row.state == RunState::Starting {
        settle_tasks(&w).await;
        rows_of(&w, id).await.remove(0)
    } else {
        row
    };
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::Failed, Some(RunReason::IntentNotMade))
    );
    assert_eq!(w.solo.made(), 0, "no intent is made");
    assert_eq!(third_slot(&w).await, None, "it holds no slot");
}

#[tokio::test]
async fn the_watchdog_ends_a_run_by_hand_too() {
    let w = world().await;
    let made = w.solo.hold_make();
    let id = make(&w, "Start of day", w.web, json!({})).await;
    let service = w.service.clone();
    let running = tokio::spawn(async move { service.run_now(id).await });
    for _ in 0..10_000 {
        if w.solo.made() == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(w.solo.made(), 1, "the run's intent is being made");
    assert_eq!(rows_of(&w, id).await[0].state, RunState::Starting);
    tokio::time::advance(Duration::from_secs(10 * 60 + 1)).await;
    let runs = RoutineRuns::new(w.service.clone());
    runs.bounds(w.service.now()).await;
    let row = rows_of(&w, id).await.remove(0);
    assert_eq!(
        (row.state, row.reason.as_deref()),
        (RunState::NotRun, Some(STILL_STARTING))
    );
    // Its carrier then makes nothing that is not said: the late intent is
    // the run's, started.
    made.add_permits(1);
    let answered = running
        .await
        .unwrap_or_else(|e| panic!("Run now ended: {e}"))
        .unwrap_or_else(|e| panic!("runs: {e:?}"));
    assert_eq!(answered.state, RunState::Started);
}

// ---------------------------------------------------------------------------
// One plain folder, one routine's run at a time

/// The newest rows of `a` and `b` with a due time: exactly one started, and
/// the other held by the folder.
async fn one_started_one_held(w: &World, a: RoutineId, b: RoutineId) {
    let rows = [due_row(w, a).await, due_row(w, b).await];
    let started = rows.iter().filter(|r| r.state == RunState::Started).count();
    let held: Vec<_> = rows
        .iter()
        .filter(|r| r.state == RunState::Held)
        .map(verdict_of)
        .collect();
    assert_eq!(started, 1, "{rows:?}");
    assert_eq!(
        held,
        [(
            RunState::Held,
            Some(RunReason::FolderRoutine),
            Some("another routine's run is using this folder".to_owned())
        )]
    );
    assert_eq!(w.solo.made(), 1, "one intent made");
}

#[tokio::test]
async fn two_routines_due_on_one_plain_folder_in_one_tick_start_one() {
    let mut w = world().await;
    let a = make(&w, "Start of day", w.docs, json!({})).await;
    let b = make(&w, "Nightly deps", w.docs, json!({})).await;
    to_due(&mut w).await;
    settle_tasks(&w).await;
    one_started_one_held(&w, a, b).await;
    no_lock_breach(&w);
}

#[tokio::test]
async fn a_routine_due_during_another_s_carrier_on_its_folder_is_held() {
    let mut w = world().await;
    let made = w.solo.hold_make();
    let a = make(&w, "Start of day", w.docs, json!({})).await;
    let b = make(
        &w,
        "Nightly deps",
        w.docs,
        json!({"schedule": {"zone": "America/New_York", "times": ["55 8 * * 1-5"]}}),
    )
    .await;
    to_due(&mut w).await;
    for _ in 0..10_000 {
        if w.solo.made() == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(due_row(&w, a).await.state, RunState::Starting);
    // B's due time, while A's carrier still makes A's intent.
    tokio::time::advance(Duration::from_secs(5 * 60)).await;
    tick(&mut w).await;
    made.add_permits(1);
    settle_tasks(&w).await;
    one_started_one_held(&w, a, b).await;
    no_lock_breach(&w);
}

#[tokio::test]
async fn another_routine_s_queued_run_holds_its_plain_folder() {
    let mut w = world().await;
    let a = make(&w, "Nightly deps", w.docs, json!({})).await;
    started_run(&w, a, w.docs, IntentState::Queued, false).await;
    let b = make(&w, "Start of day", w.docs, json!({})).await;
    // Run now is refused, and writes nothing.
    assert_eq!(
        working_of(w.service.run_now(b).await),
        "Another routine's run is using this folder."
    );
    assert!(rows_of(&w, b).await.is_empty());
    // Its due time is held by the folder, a cause of its own.
    to_due(&mut w).await;
    let row = due_row(&w, b).await;
    assert_eq!(
        verdict_of(&row),
        (
            RunState::Held,
            Some(RunReason::FolderRoutine),
            own(RunReason::FolderRoutine)
        )
    );
    assert_eq!(w.solo.made(), 0);
}

#[tokio::test]
async fn a_tidy_that_fails_leaves_the_run_started() {
    let w = world().await;
    w.solo.write_to(w.store.clone());
    let id = make(&w, "Start of day", w.web, json!({"keep_runs": 0})).await;
    old_run(&w, id, w.web, 2, IntentState::Sent, true).await;
    w.solo
        .fail_intent_of_off_lock
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (log, _capturing) = Log::capture();
    let row = w
        .service
        .run_now(id)
        .await
        .unwrap_or_else(|e| panic!("runs: {e:?}"));
    assert_eq!(
        row.state,
        RunState::Started,
        "Run now answers the run started"
    );
    assert!(row.intent_id.is_some());
    let lines = log.lines("tidied");
    assert!(
        lines.iter().any(|l| l.contains(&row.id.to_string())),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_routine_that_is_not_solo_never_runs() {
    let mut w = world().await;
    let id = make(&w, "Start of day", w.web, json!({})).await;
    // Only a later build's database could hold one: saving it is refused.
    sqlx::query(
        "UPDATE routines SET spec_json = json_set(spec_json, '$.flow_type', \
         json('{\"type\":\"crew\",\"as\":\"goal\"}')) WHERE id = ?",
    )
    .bind(id.to_string())
    .execute(w.store.writer())
    .await
    .unwrap_or_else(|e| panic!("makes it Crew: {e}"));
    match w.service.run_now(id).await {
        Err(RoutineError::Bad { field, message }) => assert_eq!(
            (field, message.as_str()),
            (
                helmsmith_protocol::routine::RoutineField::FlowType,
                "This runtime runs routines Solo for now."
            )
        ),
        other => panic!("expected a refusal on its flow type, got {other:?}"),
    }
    to_due(&mut w).await;
    let row = due_row(&w, id).await;
    assert_eq!(
        (row.state, row.reason_code),
        (RunState::NotRun, Some(RunReason::RoutineChanged))
    );
    assert_eq!(w.solo.made(), 0);
}

mod work {
    use super::*;
    use crate::run::WorkSeen;
    use helmsmith_protocol::ids::AgentId;
    use helmsmith_protocol::intent::IntentState;
    use helmsmith_protocol::routine::WORK_RUNS_MAX;

    /// A started run of `routine` made `minutes` after 08:00, whose intent has
    /// an open agent; that agent.
    async fn started(
        w: &World,
        routine: RoutineId,
        repo: RepoId,
        minutes: i64,
    ) -> (RoutineRunId, AgentId) {
        let (intent, agent) = w
            .solo
            .add_intent(Some(routine), repo, IntentState::Sent, true);
        let mut run = run_row(routine, RunState::Started, StartedBy::Schedule);
        run.intent_id = Some(intent);
        run.created_at = t(START) + chrono::TimeDelta::minutes(minutes);
        run.updated_at = run.created_at;
        run.due_at = Some(run.created_at);
        let id = run.id;
        let mut tx = w
            .store
            .begin_write()
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(crate::rows::insert_run_in(&mut tx, &run)
            .await
            .unwrap_or_else(|e| panic!("{e}")));
        tx.commit().await.unwrap_or_else(|e| panic!("{e}"));
        (id, agent.unwrap_or_else(|| panic!("an agent")))
    }

    #[tokio::test]
    async fn work_counts_runs_with_work_not_pushed_or_merged() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        let (older, clean) = started(&w, id, w.web, 1).await;
        let (newer, waiting) = started(&w, id, w.web, 2).await;
        w.work.set(waiting, WorkSeen::Waiting);
        w.work.set(clean, WorkSeen::Clean);
        let work = w.service.work(id).await.unwrap_or_else(|e| panic!("{e}"));
        let waiting_runs: Vec<_> = work.waiting.iter().map(|r| r.run).collect();
        assert_eq!(waiting_runs, [newer]);
        assert!(work.unread.is_empty());
        assert_eq!((work.looked_at, work.more), (2, false));
        assert_eq!(work.waiting[0].agent, waiting);
        assert!(work.waiting[0].agent_open);
        let _ = older;
    }

    #[tokio::test]
    async fn plain_folder_runs_are_not_looked_at() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        let (_, plain) = started(&w, id, w.web, 1).await;
        w.work.set(plain, WorkSeen::LeftOut);
        let work = w.service.work(id).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(work.looked_at, 0);
        assert!(work.waiting.is_empty() && work.unread.is_empty());
    }

    #[tokio::test]
    async fn a_working_run_is_not_looked_at() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        let (_, working) = started(&w, id, w.web, 1).await;
        w.work.set(working, WorkSeen::Waiting);
        w.solo.set_turn(working, true);
        let work = w.service.work(id).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(work.looked_at, 0, "its work is not waiting yet");
        assert_eq!(w.work.calls(), 0);
    }

    #[tokio::test]
    async fn a_delivered_container_run_is_clean_and_an_undelivered_one_unread() {
        // The agents' port answers a container agent so (`work_of`); the
        // routine counts what it answers.
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        let (_, delivered) = started(&w, id, w.web, 1).await;
        let (undelivered_run, undelivered) = started(&w, id, w.web, 2).await;
        w.work.set(delivered, WorkSeen::Clean);
        w.work.set(undelivered, WorkSeen::Unread);
        let work = w.service.work(id).await.unwrap_or_else(|e| panic!("{e}"));
        assert!(work.waiting.is_empty());
        assert_eq!(
            work.unread.iter().map(|r| r.run).collect::<Vec<_>>(),
            [undelivered_run]
        );
        assert_eq!(work.looked_at, 2);
    }

    #[tokio::test]
    async fn an_unreadable_copy_is_counted_unread() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        let (run, agent) = started(&w, id, w.web, 1).await;
        w.work.set(agent, WorkSeen::Unread);
        let work = w.service.work(id).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(work.unread.iter().map(|r| r.run).collect::<Vec<_>>(), [run]);
    }

    #[tokio::test]
    async fn fifty_are_taken_after_the_left_out_are_dropped() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        for n in 0..60 {
            let (_, agent) = started(&w, id, w.web, n).await;
            if n % 4 == 0 {
                w.work.set(agent, WorkSeen::LeftOut);
            }
        }
        let work = w.service.work(id).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            (work.looked_at, work.more),
            (45, false),
            "60 runs, 15 plain folders"
        );

        let many = make(&w, "Nightly deps", w.web, json!({})).await;
        for n in 0..70 {
            started(&w, many, w.web, n).await;
        }
        let work = w.service.work(many).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            (work.looked_at, work.more),
            (u32::try_from(WORK_RUNS_MAX).unwrap_or(0), true)
        );
    }

    #[tokio::test]
    async fn a_slow_copy_is_counted_unread_by_the_deadline() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        let (slow_run, slow) = started(&w, id, w.web, 2).await;
        let (_, fine) = started(&w, id, w.web, 1).await;
        w.work.hold(slow);
        w.work.set(fine, WorkSeen::Waiting);
        let service = w.service.clone();
        let read = tokio::spawn(async move { service.work(id).await });
        // The paused clock is moved by hand, a step at a time, while the
        // store answers from its own thread: not answered at 9.5 s ...
        let step = |n: u32| async move {
            for _ in 0..n {
                std::thread::sleep(std::time::Duration::from_millis(5));
                tokio::task::yield_now().await;
                tokio::time::advance(std::time::Duration::from_millis(500)).await;
            }
        };
        step(19).await;
        assert!(!read.is_finished(), "nothing answers before the deadline");
        // ... answered once the 10 s are up.
        step(21).await;
        let work = read
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            work.unread.iter().map(|r| r.run).collect::<Vec<_>>(),
            [slow_run]
        );
        assert_eq!(work.waiting.len(), 1, "the other was read in time");
    }

    /// Steps the paused clock past the work read's deadline, letting the
    /// store's thread answer between steps.
    async fn past_the_deadline() {
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            tokio::task::yield_now().await;
            tokio::time::advance(std::time::Duration::from_millis(500)).await;
        }
    }

    /// Lets the read run, the store's thread answering, until `n` agents
    /// were read (or a bounded wait passes).
    async fn until_reads(w: &World, n: usize) {
        for _ in 0..2_000 {
            if w.work.calls() >= n {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            tokio::task::yield_now().await;
        }
    }

    /// The review's I2: a deadline before any run is known answers an
    /// error, never an empty "nothing waiting".
    #[tokio::test]
    async fn a_deadline_before_any_run_is_known_is_an_error() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        for n in 0..80 {
            started(&w, id, w.web, n).await;
        }
        *w.solo
            .intent_of_delay
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(std::time::Duration::from_secs(1));
        let service = w.service.clone();
        let read = tokio::spawn(async move { service.work(id).await });
        for _ in 0..30 {
            past_the_deadline().await;
        }
        let answer = read.await.unwrap_or_else(|e| panic!("{e}"));
        assert!(
            matches!(answer, Err(crate::error::RoutineError::WorkTooLong)),
            "{answer:?}"
        );
    }

    /// The review's I2: the runs are read in pages, newest first, and stop
    /// once the newest 50 are known: an old routine's runs are not all read.
    #[tokio::test]
    async fn the_candidates_are_read_in_pages() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        for n in 0..300 {
            started(&w, id, w.web, n).await;
        }
        let work = w.service.work(id).await.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((work.looked_at, work.more), (50, true));
        let reads = w
            .solo
            .intent_reads
            .load(std::sync::atomic::Ordering::SeqCst);
        assert!(reads <= 128, "{reads} intents read for 50 runs");
    }

    /// The review's I1: a caller dropped mid-read leaves no stale shared read
    /// behind; the read ends by its deadline on its own, and the next caller
    /// gets a fresh one.
    #[tokio::test]
    async fn a_dropped_caller_leaves_no_stale_read() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        let (slow_run, slow) = started(&w, id, w.web, 1).await;
        w.work.hold(slow);
        let service = w.service.clone();
        let caller = tokio::spawn(async move { service.work(id).await });
        until_reads(&w, 1).await;
        assert_eq!(w.work.calls(), 1, "the read is out");
        caller.abort();
        let _ = caller.await;
        past_the_deadline().await;
        assert_eq!(w.service.work_reads_waiting(), 0, "the read ended and left");
        let service = w.service.clone();
        let again = tokio::spawn(async move { service.work(id).await });
        until_reads(&w, 2).await;
        assert_eq!(w.work.calls(), 2, "a fresh read, not the stale one");
        past_the_deadline().await;
        let work = again
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            work.unread.iter().map(|r| r.run).collect::<Vec<_>>(),
            [slow_run]
        );
    }

    #[tokio::test]
    async fn two_callers_share_one_read() {
        let w = world().await;
        let id = make(&w, "Start of day", w.web, json!({})).await;
        for n in 0..3 {
            started(&w, id, w.web, n).await;
        }
        let (a, b) = tokio::join!(w.service.work(id), w.service.work(id));
        assert_eq!(a.unwrap_or_else(|e| panic!("{e}")).looked_at, 3);
        assert_eq!(b.unwrap_or_else(|e| panic!("{e}")).looked_at, 3);
        assert_eq!(w.work.calls(), 3, "one read per agent for two callers");
    }
}
