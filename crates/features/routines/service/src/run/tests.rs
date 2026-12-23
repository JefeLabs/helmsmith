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
use super::fakes::{refusal, FakeGate, FakeSolo};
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
    #[allow(dead_code)] // REMOVE-WHEN-WIRED
    pub bus: EventBus,
    pub clock: Arc<FakeTickClock>,
    pub gate: Arc<FakeGate>,
    pub solo: Arc<FakeSolo>,
    pub runs: Arc<RoutineRuns>,
    pub rc: Option<RoutineClock>,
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
    service.set_runs(RunParts {
        gate: gate.clone(),
        solo: solo.clone(),
        tasks: TaskScope::new(),
    });
    let runs = Arc::new(RoutineRuns::new(service.clone()));
    let mut rc = RoutineClock::new(
        service.clone(),
        ClockParts {
            due_runs: runs.clone(),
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
        runs,
        rc: Some(rc),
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
    let (last, _) = holding(&w, id, false, false).await;
    to_due(&mut w).await;
    assert_eq!(due_row(&w, id).await.state, RunState::Starting);
    assert_eq!(w.runs.take_freeing(id), Some(last));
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
    let row = rows_of(&w, id)
        .await
        .into_iter()
        .find(|r| r.due_at.is_some())
        .unwrap_or_else(|| panic!("a row"));
    assert_eq!(row.state, RunState::Starting);
    assert_eq!(w.runs.take_freeing(id), Some(theirs));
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
