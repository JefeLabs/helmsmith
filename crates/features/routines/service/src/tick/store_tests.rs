//! The routine clock over a store, on tokio's paused clock: a routine on
//! New York's weekdays at 08:50, made on Monday 2027-01-11 at 08:00 local.
//! The store is opened before the clock is paused, and `freeze()` is held
//! for the whole test: SQLite answers from its own thread, and a paused
//! clock with nothing else to run would jump. Results are waited for by
//! yielding, never by a timed wait.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::agent::{Repo, SourceControl};
use helmsmith_protocol::ids::{RepoId, RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{
    ChangedBy, NewRoutine, RoutineRun, RunReason, RunState, SaveRoutine, StartedBy,
};
use helmsmith_repositories_service::rows::repos::RepoRows;
use serde_json::json;
use sqlx::SqliteConnection;
use tokio::sync::watch;

use super::*;
use crate::clock::{FakeTickClock, TickClock, TickKind};
use crate::rows::{insert_run_in, RoutineRows, StoredRoutine};
use crate::service::{RoutineService, RoutinesConfig};

/// Monday 2027-01-11, 08:00 in New York.
const MADE: &str = "2027-01-11T13:00:00Z";
/// How many yields a wait gives before it fails.
const YIELDS: usize = 200_000;

struct Frozen {
    _release: std::sync::mpsc::Sender<()>,
}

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

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

struct Fx {
    service: RoutineService,
    store: Store,
    bus: EventBus,
    clock: Arc<FakeTickClock>,
    repo: RepoId,
    routine: RoutineId,
    _frozen: Frozen,
}

fn weekdays(label: &str, repo: RepoId) -> NewRoutine {
    serde_json::from_value(json!({
        "label": label, "prompt": "Plan the day",
        "schedule": {"zone": "America/New_York", "times": ["50 8 * * 1-5"]},
        "repository": repo
    }))
    .unwrap_or_else(|e| panic!("{e}"))
}

async fn add_repo(store: &Store) -> RepoId {
    let repo = Repo {
        id: RepoId::new(),
        path: PathBuf::from("/repos/shop-web"),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: t(MADE),
    };
    store.insert_repo(&repo).await.unwrap();
    repo.id
}

impl Fx {
    async fn new() -> Fx {
        let store = Store::open_in_memory().await.unwrap();
        Fx::over(store).await
    }

    /// The service over `store`, opened before this pauses the clock.
    async fn over(store: Store) -> Fx {
        tokio::time::pause();
        let frozen = freeze();
        let clock = FakeTickClock::new(t(MADE));
        let repo = add_repo(&store).await;
        let bus = EventBus::new(1024);
        let service = service_over(&store, &bus, &clock).await;
        let made = service
            .create(SaveRoutine {
                routine: weekdays("Start of day", repo),
                by: ChangedBy::Api,
            })
            .await
            .unwrap();
        Fx {
            service,
            store,
            bus,
            clock,
            repo,
            routine: made.id,
            _frozen: frozen,
        }
    }

    fn clock_with(&self, due_runs: Arc<dyn DueRuns>) -> RoutineClock {
        RoutineClock::new(
            self.service.clone(),
            ClockParts {
                due_runs,
                starts: None,
            },
        )
    }

    fn clock(&self) -> RoutineClock {
        self.clock_with(Arc::new(NotBuiltYet))
    }

    async fn runs(&self) -> Vec<RoutineRun> {
        runs_of(&self.service, self.routine).await
    }

    async fn stored(&self) -> StoredRoutine {
        self.store.routine(self.routine).await.unwrap().unwrap()
    }

    fn now(&self) -> DateTime<Utc> {
        self.clock.wall()
    }

    /// The events published so far, by type.
    fn count(&self, type_name: &str) -> usize {
        self.bus
            .subscribe(Some(0))
            .unwrap()
            .backlog
            .iter()
            .filter(|e| e.kind.type_name() == type_name)
            .count()
    }
}

async fn service_over(store: &Store, bus: &EventBus, clock: &Arc<FakeTickClock>) -> RoutineService {
    RoutineService::open(RoutinesConfig {
        store: store.clone(),
        bus: bus.clone(),
        clock: clock.clone(),
    })
    .await
    .unwrap()
}

async fn runs_of(service: &RoutineService, id: RoutineId) -> Vec<RoutineRun> {
    let mut runs = service.runs(id, None, 200).await.unwrap().runs;
    runs.reverse();
    runs
}

/// Moves both clocks by `d`.
async fn advance(d: Duration) {
    tokio::time::advance(d).await;
}

/// Moves both clocks by `d` and a millisecond: tokio's timers round a
/// deadline up to the next millisecond, so a sleep of `d` begun between two
/// ends a little after `d`.
async fn advance_past(d: Duration) {
    tokio::time::advance(d + Duration::from_millis(1)).await;
}

/// Waits, by yielding, until the loop has ticked `n` times.
async fn ticked(ticks: &mut watch::Receiver<(u64, TickKind)>, n: u64) -> TickKind {
    for _ in 0..YIELDS {
        let (count, kind) = *ticks.borrow();
        if count >= n {
            return kind;
        }
        tokio::task::yield_now().await;
    }
    panic!(
        "the clock did not tick {n} times; it ticked {}",
        ticks.borrow().0
    )
}

/// Waits, by yielding, until `id` has `n` runs.
async fn until_runs(service: &RoutineService, id: RoutineId, n: usize) {
    for _ in 0..YIELDS / 100 {
        if runs_of(service, id).await.len() >= n {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("the routine did not get {n} runs");
}

fn reason_of(run: &RoutineRun) -> (RunState, Option<RunReason>, StartedBy) {
    (run.state, run.reason_code, run.started_by)
}

#[tokio::test]
async fn a_due_time_on_time_leaves_one_runs_not_built_row() {
    let fx = Fx::new().await;
    let before = (
        fx.count("routine_run_updated"),
        fx.count("routines_changed"),
    );
    advance(secs(50 * 60 + 20)).await;
    let mut clock = fx.clock();
    let report = clock.tick().await;
    assert_eq!(report.written.len(), 1);
    let runs = fx.runs().await;
    assert_eq!(runs.len(), 1);
    assert_eq!(
        reason_of(&runs[0]),
        (
            RunState::NotRun,
            Some(RunReason::RunsNotBuilt),
            StartedBy::Schedule
        )
    );
    assert_eq!(
        runs[0].reason.as_deref(),
        Some(RunReason::RunsNotBuilt.sentence())
    );
    assert!(runs[0].automatic);
    assert_eq!(runs[0].due_at, Some(t("2027-01-11T13:50:00Z")));
    let stored = fx.stored().await;
    assert_eq!(stored.considered_until, Some(fx.now()));
    assert_eq!(stored.next_due_at, Some(t("2027-01-12T13:50:00Z")));
    assert_eq!(fx.count("routine_run_updated"), before.0 + 1);
    assert_eq!(fx.count("routines_changed"), before.1 + 1);
    let again = clock.tick().await;
    assert!(again.written.is_empty());
    assert_eq!(fx.runs().await.len(), 1);
}

#[tokio::test]
async fn a_wake_waits_until_the_clocks_agree() {
    let fx = Fx::new().await;
    let mut clock = fx.clock();
    assert_eq!(clock.tick().await.kind, TickKind::First);
    fx.clock.sleep_for(secs(26 * 3600));
    let woke = clock.tick().await;
    assert_eq!(woke.kind, TickKind::Wake);
    assert!(woke.written.is_empty());
    for _ in 0..3 {
        advance(secs(5)).await;
        let settling = clock.tick().await;
        assert_eq!(settling.kind, TickKind::Wake);
        assert!(settling.written.is_empty());
    }
    advance(secs(5)).await;
    let after = clock.tick().await;
    assert_eq!(after.kind, TickKind::AfterWake);
    let runs = fx.runs().await;
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(
        reason_of(&runs[0]),
        (
            RunState::Missed,
            Some(RunReason::Asleep),
            StartedBy::Schedule
        )
    );
    assert_eq!(runs[0].first_missed, Some(t("2027-01-11T13:50:00Z")));
    assert_eq!(runs[0].due_at, Some(t("2027-01-12T13:50:00Z")));
    assert_eq!(runs[0].missed_count, 2);
    assert_eq!(
        reason_of(&runs[1]),
        (
            RunState::NotRun,
            Some(RunReason::RunsNotBuilt),
            StartedBy::CatchUp
        )
    );
    assert_eq!(runs[1].due_at, Some(t("2027-01-12T13:50:00Z")));
}

#[tokio::test]
async fn the_loop_fires_nothing_for_20_seconds_after_a_wake() {
    let fx = Fx::new().await;
    let cancel = tokio_util::sync::CancellationToken::new();
    let handle = fx.service.start_clock(
        ClockParts {
            due_runs: Arc::new(NotBuiltYet),
            starts: None,
        },
        cancel.clone(),
    );
    let mut ticks = handle.ticks();
    assert_eq!(ticked(&mut ticks, 1).await, TickKind::First);
    advance_past(secs(30)).await;
    assert_eq!(ticked(&mut ticks, 2).await, TickKind::Normal);
    fx.clock.sleep_for(secs(26 * 3600));
    advance_past(secs(30)).await;
    assert_eq!(ticked(&mut ticks, 3).await, TickKind::Wake);
    for second in 1..=21u64 {
        advance_past(secs(1)).await;
        if second % 5 == 0 {
            ticked(&mut ticks, 3 + second / 5).await;
        }
        let runs = fx.runs().await.len();
        if second < 20 {
            assert_eq!(runs, 0, "a run at {second} s");
        } else {
            until_runs(&fx.service, fx.routine, 2).await;
        }
    }
    assert_eq!(fx.runs().await.len(), 2);
    handle.shutdown().await;
}

#[tokio::test]
async fn a_start_after_hours_down_writes_not_running_and_a_catch_up() {
    let fx = Fx::new().await;
    advance(secs(2 * 3600)).await;
    let mut clock = fx.clock();
    let report = clock.tick().await;
    assert_eq!(report.kind, TickKind::First);
    let runs = fx.runs().await;
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(
        reason_of(&runs[0]),
        (
            RunState::Missed,
            Some(RunReason::NotRunning),
            StartedBy::Schedule
        )
    );
    assert_eq!(runs[0].missed_count, 1);
    assert_eq!(
        reason_of(&runs[1]),
        (
            RunState::NotRun,
            Some(RunReason::RunsNotBuilt),
            StartedBy::CatchUp
        )
    );
    assert_eq!(runs[1].due_at, Some(t("2027-01-11T13:50:00Z")));
}

#[tokio::test]
async fn a_paused_routine_is_not_ticked_and_resumes_from_now() {
    let fx = Fx::new().await;
    fx.service.set_enabled(fx.routine, false).await.unwrap();
    advance(secs(2 * 24 * 3600)).await;
    let mut clock = fx.clock();
    clock.tick().await;
    fx.service.set_enabled(fx.routine, true).await.unwrap();
    clock.tick().await;
    assert!(fx.runs().await.is_empty());
}

#[tokio::test]
async fn exactly_once_across_a_crash_after_the_commit() {
    let folder = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = folder.path().join("state.db");
    let first = Store::open(&path).await.unwrap();
    let second = Store::open(&path).await.unwrap();
    let fx = Fx::over(first).await;
    advance(secs(50 * 60 + 20)).await;
    fx.clock().tick().await;
    assert_eq!(fx.runs().await.len(), 1);
    let Fx {
        service,
        clock,
        bus,
        routine,
        ..
    } = fx;
    drop(service);
    let again = service_over(&second, &bus, &clock).await;
    again.settle_at_start().await.unwrap();
    let mut restarted = RoutineClock::new(
        again.clone(),
        ClockParts {
            due_runs: Arc::new(NotBuiltYet),
            starts: None,
        },
    );
    restarted.tick().await;
    assert_eq!(runs_of(&again, routine).await.len(), 1);
}

/// A `DueRuns` that fails where it is told to, the first time or always,
/// and counts its calls.
#[derive(Default)]
struct Failing {
    prepare_fails_once: AtomicBool,
    prepare_fails_always: bool,
    record_fails_once: AtomicBool,
    prepared: AtomicUsize,
}

fn failed() -> StoreError {
    StoreError::Conflict("a stand-in's failure".into())
}

#[async_trait]
impl DueRuns for Failing {
    async fn prepare(
        &self,
        routine: &StoredRoutine,
        due: DueStart,
    ) -> Result<Decision, StoreError> {
        self.prepared.fetch_add(1, Ordering::SeqCst);
        if self.prepare_fails_always || self.prepare_fails_once.swap(false, Ordering::SeqCst) {
            return Err(failed());
        }
        NotBuiltYet.prepare(routine, due).await
    }

    async fn record_in(
        &self,
        _conn: &mut SqliteConnection,
        _routine: &StoredRoutine,
        _run: &RoutineRun,
    ) -> Result<(), StoreError> {
        if self.record_fails_once.swap(false, Ordering::SeqCst) {
            return Err(failed());
        }
        Ok(())
    }
}

#[tokio::test]
async fn exactly_once_across_a_failure_before_the_commit() {
    let fx = Fx::new().await;
    let saved = fx.stored().await.considered_until;
    advance(secs(50 * 60 + 20)).await;
    let failing = Arc::new(Failing {
        record_fails_once: AtomicBool::new(true),
        ..Failing::default()
    });
    let mut clock = fx.clock_with(failing);
    let report = clock.tick().await;
    assert_eq!(report.failed, [fx.routine]);
    assert!(fx.runs().await.is_empty());
    assert_eq!(fx.stored().await.considered_until, saved);
    clock.tick().await;
    assert_eq!(fx.runs().await.len(), 1);
}

#[tokio::test]
async fn a_failed_prepare_writes_nothing() {
    let fx = Fx::new().await;
    let saved = fx.stored().await.considered_until;
    advance(secs(50 * 60 + 20)).await;
    let failing = Arc::new(Failing {
        prepare_fails_once: AtomicBool::new(true),
        ..Failing::default()
    });
    let mut clock = fx.clock_with(failing);
    assert_eq!(clock.tick().await.failed, [fx.routine]);
    assert!(fx.runs().await.is_empty());
    assert_eq!(fx.stored().await.considered_until, saved);
    clock.tick().await;
    assert_eq!(fx.runs().await.len(), 1);
}

/// A `DueRuns` whose first `prepare` changes the routine through the
/// service, as a person's save between the plan and the write would.
struct Edits {
    service: RoutineService,
    repo: RepoId,
    done: AtomicBool,
}

#[async_trait]
impl DueRuns for Edits {
    async fn prepare(
        &self,
        routine: &StoredRoutine,
        due: DueStart,
    ) -> Result<Decision, StoreError> {
        if !self.done.swap(true, Ordering::SeqCst) {
            self.service
                .update(
                    routine.id,
                    SaveRoutine {
                        routine: weekdays("Start of the day", self.repo),
                        by: ChangedBy::App,
                    },
                )
                .await
                .unwrap_or_else(|e| panic!("the edit: {e:?}"));
        }
        NotBuiltYet.prepare(routine, due).await
    }
}

#[tokio::test]
async fn an_edit_during_prepare_is_seen_before_the_commit() {
    let fx = Fx::new().await;
    advance(secs(50 * 60 + 20)).await;
    let mut clock = fx.clock_with(Arc::new(Edits {
        service: fx.service.clone(),
        repo: fx.repo,
        done: AtomicBool::new(false),
    }));
    let first = clock.tick().await;
    assert!(first.written.is_empty());
    assert!(fx.runs().await.is_empty());
    let edited = fx.stored().await;
    assert_eq!(edited.spec.label, "Start of the day");
    // The edit starts the routine from now: its next due time is Tuesday's.
    assert_eq!(edited.considered_until, Some(fx.now()));
    assert_eq!(edited.next_due_at, Some(t("2027-01-12T13:50:00Z")));
    let next = clock.tick().await;
    assert!(next.written.is_empty() && next.failed.is_empty());
    assert!(fx.runs().await.is_empty());
}

/// A `DueRuns` whose `prepare` reads through the store's pools.
struct Reads {
    service: RoutineService,
}

#[async_trait]
impl DueRuns for Reads {
    async fn prepare(
        &self,
        routine: &StoredRoutine,
        due: DueStart,
    ) -> Result<Decision, StoreError> {
        let listed = self.service.list().await.map_err(|_| failed())?;
        assert_eq!(listed.routines.len(), 1);
        NotBuiltYet.prepare(routine, due).await
    }
}

#[tokio::test]
async fn prepare_may_read_through_the_pools() {
    let fx = Fx::new().await;
    advance(secs(50 * 60 + 20)).await;
    let mut clock = fx.clock_with(Arc::new(Reads {
        service: fx.service.clone(),
    }));
    assert_eq!(clock.tick().await.written.len(), 1);
}

#[tokio::test]
async fn the_starts_lock_is_held_around_each_routine() {
    let fx = Fx::new().await;
    advance(secs(50 * 60 + 20)).await;
    let starts = Arc::new(tokio::sync::Mutex::new(()));
    let counting = Arc::new(Failing::default());
    let mut clock = RoutineClock::new(
        fx.service.clone(),
        ClockParts {
            due_runs: counting.clone(),
            starts: Some(starts.clone()),
        },
    );
    let held = starts.lock().await;
    let tick = tokio::spawn(async move { clock.tick().await });
    advance(secs(1)).await;
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(!tick.is_finished());
    assert_eq!(counting.prepared.load(Ordering::SeqCst), 0);
    drop(held);
    let report = tick.await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(report.written.len(), 1);
    assert_eq!(counting.prepared.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_clock_set_back_then_an_edit_records_nothing_twice() {
    let fx = Fx::new().await;
    advance(secs(50 * 60 + 20)).await;
    let mut clock = fx.clock();
    assert_eq!(clock.tick().await.written.len(), 1);
    let updates = fx.count("routine_run_updated");
    fx.clock.set_wall(fx.now() - TimeDelta::hours(1));
    let back = clock.tick().await;
    assert_eq!(back.kind, TickKind::Normal);
    assert!(back.written.is_empty());
    fx.service
        .update(
            fx.routine,
            SaveRoutine {
                routine: weekdays("Start of the day", fx.repo),
                by: ChangedBy::App,
            },
        )
        .await
        .unwrap();
    let edited = fx.stored().await;
    assert_eq!(edited.considered_until, Some(t("2027-01-11T12:50:20Z")));
    assert_eq!(edited.next_due_at, Some(t("2027-01-11T13:50:00Z")));
    advance(secs(3600)).await;
    let again = clock.tick().await;
    assert_eq!(again.kind, TickKind::Normal);
    assert!(again.written.is_empty());
    assert_eq!(fx.runs().await.len(), 1);
    assert_eq!(fx.count("routine_run_updated"), updates);
    assert_eq!(fx.stored().await.considered_until, Some(fx.now()));
}

#[tokio::test]
async fn a_routine_not_yet_due_opens_no_transaction() {
    let fx = Fx::new().await;
    let saved = fx.stored().await.considered_until;
    let mut clock = fx.clock();
    for _ in 0..2 {
        advance(secs(10 * 60)).await;
        let report = clock.tick().await;
        assert!(report.written.is_empty() && report.failed.is_empty());
        assert_eq!(fx.stored().await.considered_until, saved);
    }
    assert!(fx.runs().await.is_empty());
}

#[tokio::test]
async fn a_failing_routine_ticks_at_most_every_30_seconds() {
    let fx = Fx::new().await;
    advance(secs(50 * 60 + 20)).await;
    let (log, _capturing) = Log::capture();
    let failing = Arc::new(Failing {
        prepare_fails_always: true,
        ..Failing::default()
    });
    let cancel = tokio_util::sync::CancellationToken::new();
    let handle = fx.service.start_clock(
        ClockParts {
            due_runs: failing.clone(),
            starts: None,
        },
        cancel,
    );
    let mut ticks = handle.ticks();
    ticked(&mut ticks, 1).await;
    for _ in 0..90 {
        advance_past(secs(1)).await;
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }
    let count = ticks.borrow().0;
    assert!(count <= 4, "{count} ticks in 90 s");
    let warned = log.lines("could not be recorded");
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains(&fx.routine.to_string()));
    handle.shutdown().await;
}

async fn insert_held(
    fx: &Fx,
    routine: RoutineId,
    due: DateTime<Utc>,
    created: DateTime<Utc>,
) -> RoutineRunId {
    let run = RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine,
        label: "Start of day".into(),
        flow_type: helmsmith_protocol::intent::FlowTypeName::Solo,
        started_by: StartedBy::Schedule,
        automatic: true,
        state: RunState::Held,
        due_at: Some(due),
        started_at: None,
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
        reason: Some("Waiting for the 5-hour window.".into()),
        created_at: created,
        updated_at: created,
    };
    let mut tx = fx.store.begin_write().await.unwrap();
    assert!(insert_run_in(&mut tx, &run).await.unwrap());
    tx.commit().await.unwrap();
    run.id
}

#[tokio::test]
async fn held_rows_past_their_bound_are_settled() {
    let fx = Fx::new().await;
    let now = fx.now();
    let old = insert_held(&fx, fx.routine, now - TimeDelta::hours(13), now).await;
    let recent = insert_held(&fx, fx.routine, now - TimeDelta::hours(1), now).await;
    let settled = fx.service.settle_at_start().await.unwrap();
    assert_eq!(settled.len(), 1);
    let runs = fx.runs().await;
    let of = |id: RoutineRunId| runs.iter().find(|r| r.id == id).unwrap().clone();
    let ended = of(old);
    assert_eq!(ended.state, RunState::NotRun);
    assert_eq!(ended.reason_code, Some(RunReason::HeldTooLong));
    assert_eq!(
        ended.reason.as_deref(),
        Some("Waiting for the 5-hour window.")
    );
    assert_eq!(of(recent).state, RunState::Held);
}

#[tokio::test]
async fn a_deleted_routine_s_runs_go_after_30_days() {
    let fx = Fx::new().await;
    let now = fx.now();
    let gone = fx
        .service
        .create(SaveRoutine {
            routine: weekdays("Nightly deps", fx.repo),
            by: ChangedBy::Api,
        })
        .await
        .unwrap()
        .id;
    let old_run = insert_held(&fx, gone, now, now - TimeDelta::days(31)).await;
    let kept_run = insert_held(
        &fx,
        gone,
        now - TimeDelta::hours(1),
        now - TimeDelta::days(29),
    )
    .await;
    let live_run = insert_held(
        &fx,
        fx.routine,
        now - TimeDelta::hours(2),
        now - TimeDelta::days(31),
    )
    .await;
    for id in [old_run, kept_run, live_run] {
        sqlx::query("UPDATE routine_runs SET state = 'not_run' WHERE id = ?")
            .bind(id.to_string())
            .execute(fx.store.writer())
            .await
            .unwrap();
    }
    fx.service.delete(gone).await.unwrap();
    fx.service.settle_at_start().await.unwrap();
    let ids: Vec<RoutineRunId> = runs_of(&fx.service, gone)
        .await
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, [kept_run]);
    let live: Vec<RoutineRunId> = fx.runs().await.iter().map(|r| r.id).collect();
    assert_eq!(live, [live_run]);
}

#[tokio::test]
async fn the_clock_loop_ticks_within_30_seconds() {
    let store = Store::open_in_memory().await.unwrap();
    tokio::time::pause();
    let _frozen = freeze();
    let clock = FakeTickClock::new(t("2027-01-11T13:49:50Z"));
    let repo = add_repo(&store).await;
    let bus = EventBus::new(1024);
    let service = service_over(&store, &bus, &clock).await;
    let handle = service.start_clock(
        ClockParts {
            due_runs: Arc::new(NotBuiltYet),
            starts: None,
        },
        tokio_util::sync::CancellationToken::new(),
    );
    let mut ticks = handle.ticks();
    ticked(&mut ticks, 1).await;
    let made = service
        .create(SaveRoutine {
            routine: weekdays("Start of day", repo),
            by: ChangedBy::Api,
        })
        .await
        .unwrap();
    for _ in 0..40 {
        advance_past(secs(1)).await;
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
    }
    until_runs(&service, made.id, 1).await;
    handle.shutdown().await;
}

#[tokio::test]
async fn no_label_prompt_or_zone_in_the_clock_s_logs() {
    let fx = Fx::new().await;
    let (log, _capturing) = Log::capture();
    let mut marked = weekdays("Start of day POISON-L", fx.repo);
    marked.prompt = "Plan POISON-P".into();
    fx.service
        .update(
            fx.routine,
            SaveRoutine {
                routine: marked,
                by: ChangedBy::Api,
            },
        )
        .await
        .unwrap();
    // Down two hours past 08:50: a missed row and a catch-up.
    advance(secs(3 * 3600)).await;
    let mut clock = fx.clock();
    assert_eq!(clock.tick().await.written.len(), 2);
    // Tuesday 08:50:20: on time.
    advance(secs(21 * 3600 + 50 * 60 + 20)).await;
    assert_eq!(clock.tick().await.written.len(), 1);
    fx.service.settle_at_start().await.unwrap();
    let text = log.lines("").join("\n");
    assert!(text.contains(&fx.routine.to_string()), "{text}");
    for marker in ["POISON", "America/", "Plan the day"] {
        assert!(!text.contains(marker), "{text}");
    }
}
