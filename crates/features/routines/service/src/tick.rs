//! The routine clock: its rules, with no store (which due times a tick
//! finds on time, which it found missed, whether it makes a catch-up, and
//! how long a held run may wait), and the clock itself, which records each
//! routine's due times once, in one store transaction per routine.
//!
//! A tick reads the routines through the pools and takes each that is due.
//! For each, what to make of a due time is decided before the write
//! ([`DueRuns::prepare`], which may read through the pools and never
//! writes); then one transaction reads the routine again, refuses to write
//! if it changed since the plan, inserts its rows (a due time already
//! recorded is skipped by the store's unique index), lets
//! [`DueRuns::record_in`] write with them, and advances
//! `considered_until`. A failure rolls the routine back and the tick goes
//! on to the next.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::store::{ts, StoreError};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::{
    MissedRuns, RoutineRun, RunReason, RunState, StartedBy, CATCH_UP_CLEAR_HOURS,
    CATCH_UP_WITHIN_HOURS, DELETED_RUNS_KEPT_DAYS, HELD_BOUND_HOURS, ON_TIME_GRACE_SECONDS,
};
use sqlx::SqliteConnection;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::clock::{Steps, TickKind, TICK_MAX, TICK_MIN, WAKE_TICK};
use crate::error::RoutineError;
use crate::rows::{
    advance_in, insert_run_in, read_routine_in, runs_in_state_in, RoutineRows, StoredRoutine,
};
use crate::schedule::due::{years_before, Schedule};
use crate::service::RoutineService;

/// The due times a tick found missed: one row, with their count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissedSpan {
    pub first: DateTime<Utc>,
    pub last: DateTime<Utc>,
    pub count: u32,
    pub reason: RunReason,
}

/// What one routine's tick writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickPlan {
    /// Due times found no more than the grace after them.
    pub on_time: Vec<DateTime<Utc>>,
    pub missed: Option<MissedSpan>,
    /// The last missed due time, when a catch-up is made for it.
    pub catch_up: Option<DateTime<Utc>>,
    pub considered_until: DateTime<Utc>,
    pub next_due_at: Option<DateTime<Utc>>,
}

/// One routine's tick at `now`, from its `considered_until`: the due times
/// in (`considered_until`, `now`], each on time or missed (missed `why`),
/// and the catch-up. A clock that went back finds nothing, and moves
/// nothing back. A missed span is walked over the last `NEVER_RUNS_YEARS`
/// only.
pub fn plan_tick(
    schedule: &Schedule,
    considered_until: DateTime<Utc>,
    now: DateTime<Utc>,
    missed: MissedRuns,
    why: RunReason,
) -> TickPlan {
    if now <= considered_until {
        return TickPlan {
            on_time: Vec::new(),
            missed: None,
            catch_up: None,
            considered_until,
            next_due_at: schedule.next_after(considered_until),
        };
    }
    let from = years_before(now).map_or(considered_until, |bound| bound.max(considered_until));
    let grace = TimeDelta::seconds(ON_TIME_GRACE_SECONDS);
    let mut on_time = Vec::new();
    let mut span: Option<MissedSpan> = None;
    for due in schedule.due_between(from, now) {
        if now - due <= grace {
            on_time.push(due);
            continue;
        }
        match span.as_mut() {
            Some(span) => {
                span.last = due;
                span.count = span.count.saturating_add(1);
            }
            None => {
                span = Some(MissedSpan {
                    first: due,
                    last: due,
                    count: 1,
                    reason: why,
                });
            }
        }
    }
    let next_due_at = schedule.next_after(now);
    let catch_up = span.and_then(|span| {
        let recent = now - span.last < TimeDelta::hours(CATCH_UP_WITHIN_HOURS);
        let clear =
            next_due_at.is_none_or(|next| next >= now + TimeDelta::hours(CATCH_UP_CLEAR_HOURS));
        (missed == MissedRuns::Once && on_time.is_empty() && recent && clear).then_some(span.last)
    });
    TickPlan {
        on_time,
        missed: span,
        catch_up,
        considered_until: now,
        next_due_at,
    }
}

/// How long a run held at `due` may wait: 12 hours, or until the routine's
/// next due time, whichever is first. A deleted or newer routine's (no
/// schedule) waits 12 hours.
pub fn held_bound(schedule: Option<&Schedule>, due: DateTime<Utc>) -> DateTime<Utc> {
    let twelve = due + TimeDelta::hours(HELD_BOUND_HOURS);
    schedule
        .and_then(|s| s.next_after(due))
        .map_or(twelve, |next| next.min(twelve))
}

/// A due time a tick decides about: when, why, and the tick's now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DueStart {
    pub due_at: DateTime<Utc>,
    /// `Schedule` for a due time on time, `CatchUp` for the catch-up.
    pub started_by: StartedBy,
    pub now: DateTime<Utc>,
}

/// What a due time's row is: its state, its reason, and its sentence when
/// it is not the reason's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub state: RunState,
    pub reason: Option<RunReason>,
    pub sentence: Option<String>,
}

/// What the clock makes of a due time, in three phases, all under
/// [`ClockParts::starts`] when it is set.
#[async_trait]
pub trait DueRuns: Send + Sync + 'static {
    /// Before the write transaction: may read through the store's pools,
    /// never writes.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] ends this routine's turn with nothing written.
    async fn prepare(&self, routine: &StoredRoutine, due: DueStart)
        -> Result<Decision, StoreError>;

    /// Inside the transaction, for each row inserted: writes that must
    /// commit with it, through `conn` only.
    ///
    /// # Errors
    ///
    /// A [`StoreError`] rolls the routine's turn back.
    async fn record_in(
        &self,
        _conn: &mut SqliteConnection,
        _routine: &StoredRoutine,
        _run: &RoutineRun,
    ) -> Result<(), StoreError> {
        Ok(())
    }

    /// After the commit, with the rows inserted.
    async fn committed(&self, _runs: &[RoutineRun]) {}

    /// First on every tick that is not a wake: the held runs' bounds and the
    /// queued runs' bounds. It publishes its own rows and counts again: none
    /// reaches the tick's report.
    async fn before_turns(&self, _now: DateTime<Utc>) {}

    /// Then, still before the routines' turns: at most one release, its rows
    /// published and counted as `before_turns`' are.
    async fn release(&self, _now: DateTime<Utc>, _mono: std::time::Duration) {}

    /// When the clock may next have a release to make (monotonic time), while
    /// a held row is left; none otherwise.
    fn next_release(&self) -> Option<std::time::Duration> {
        None
    }
}

/// No runs: every due time is recorded, not run (a service given no run
/// parts, and the clock's own tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct NotBuiltYet;

#[async_trait]
impl DueRuns for NotBuiltYet {
    async fn prepare(
        &self,
        _routine: &StoredRoutine,
        _due: DueStart,
    ) -> Result<Decision, StoreError> {
        Ok(Decision {
            state: RunState::NotRun,
            reason: Some(RunReason::RunsNotBuilt),
            sentence: None,
        })
    }
}

/// What the clock is given.
#[derive(Clone)]
pub struct ClockParts {
    pub due_runs: Arc<dyn DueRuns>,
    /// Held from a routine's decisions through its commit, when set, so
    /// nothing else claims a start in between.
    pub starts: Option<Arc<tokio::sync::Mutex<()>>>,
}

/// What one tick did.
#[derive(Debug, Clone, PartialEq)]
pub struct TickReport {
    pub kind: TickKind,
    /// The rows inserted.
    pub written: Vec<RoutineRun>,
    /// The routines whose turn failed and was rolled back.
    pub failed: Vec<RoutineId>,
}

/// The routine clock.
pub struct RoutineClock {
    service: RoutineService,
    parts: ClockParts,
    steps: Steps,
    /// The routines failing now: each warned once as it starts failing, and
    /// left out of the loop's sleep.
    failing: HashSet<RoutineId>,
}

impl RoutineClock {
    pub fn new(service: RoutineService, parts: ClockParts) -> RoutineClock {
        RoutineClock {
            service,
            parts,
            steps: Steps::new(),
            failing: HashSet::new(),
        }
    }

    /// One tick: reads the clocks, and unless this is a wake, records each
    /// due routine's due times.
    pub async fn tick(&mut self) -> TickReport {
        let clock = self.service.clock();
        let (now, mono) = (clock.wall(), clock.monotonic());
        let kind = self.steps.step(now, mono);
        let mut report = TickReport {
            kind,
            written: Vec::new(),
            failed: Vec::new(),
        };
        let why = match kind {
            TickKind::Wake => return report,
            TickKind::First => RunReason::NotRunning,
            TickKind::AfterWake => RunReason::Asleep,
            TickKind::Normal => RunReason::Late,
        };
        // Held runs before fresh due times: a release comes before this
        // tick's due times, which then see it in the slot.
        self.parts.due_runs.before_turns(now).await;
        self.parts.due_runs.release(now, mono).await;
        let mut routines = match self.service.store().routines().await {
            Ok(routines) => routines,
            Err(e) => {
                tracing::warn!(
                    class = e.class(),
                    "the routines could not be read for a tick"
                );
                return report;
            }
        };
        routines.sort_by_key(|r| r.id.to_string());
        for routine in routines.iter().filter(|r| is_due(r, now)) {
            match self.turn(routine, now, why).await {
                Ok(rows) => {
                    self.failing.remove(&routine.id);
                    report.written.extend(rows);
                }
                Err(e) => {
                    if self.failing.insert(routine.id) {
                        tracing::warn!(
                            routine = %routine.id,
                            class = e.class(),
                            "a routine's due times could not be recorded"
                        );
                    }
                    report.failed.push(routine.id);
                }
            }
        }
        self.announce(&report.written).await;
        report
    }

    /// After a tick's commits: a log line and an event for each row, one
    /// `routines_changed`, the count again, then `committed`.
    async fn announce(&self, written: &[RoutineRun]) {
        for run in written {
            tracing::info!(
                routine = %run.routine_id,
                run = %run.id,
                flow_type = ?run.flow_type,
                state = ?run.state,
                reason = run.reason_code.map_or("none", RunReason::as_str),
                missed = run.missed_count,
                "a routine's due time was recorded"
            );
            self.service
                .bus()
                .publish(EventKind::RoutineRunUpdated(Box::new(run.clone())));
        }
        if !written.is_empty() {
            self.service.bus().publish(EventKind::RoutinesChanged {});
        }
        self.service.recount().await;
        // After the rows are published: a run's `starting` event always comes
        // before its carrier's `started`.
        self.parts.due_runs.committed(written).await;
    }

    /// One routine's turn: its plan, its decisions, then one transaction.
    async fn turn(
        &self,
        routine: &StoredRoutine,
        now: DateTime<Utc>,
        why: RunReason,
    ) -> Result<Vec<RoutineRun>, StoreError> {
        let _starts = match &self.parts.starts {
            Some(starts) => Some(starts.lock().await),
            None => None,
        };
        let Some(schedule) = routine.schedule() else {
            return Ok(Vec::new());
        };
        let missed = routine
            .spec
            .schedule
            .as_ref()
            .map_or(MissedRuns::Once, |s| s.missed);
        let from = routine.considered_until.unwrap_or(routine.created_at);
        let plan = plan_tick(&schedule, from, now, missed, why);
        let decided = self.decide(routine, &plan, now).await?;
        self.write(routine, &plan, decided, now).await
    }

    /// Each on-time due time's decision and the catch-up's, before any
    /// write.
    async fn decide(
        &self,
        routine: &StoredRoutine,
        plan: &TickPlan,
        now: DateTime<Utc>,
    ) -> Result<Decided, StoreError> {
        let due_runs = &self.parts.due_runs;
        let mut on_time = Vec::with_capacity(plan.on_time.len());
        for due_at in &plan.on_time {
            let due = DueStart {
                due_at: *due_at,
                started_by: StartedBy::Schedule,
                now,
            };
            on_time.push((*due_at, due_runs.prepare(routine, due).await?));
        }
        let mut catch_up = None;
        if let Some(due_at) = plan.catch_up {
            let due = DueStart {
                due_at,
                started_by: StartedBy::CatchUp,
                now,
            };
            catch_up = Some((due_at, due_runs.prepare(routine, due).await?));
        }
        Ok(Decided { on_time, catch_up })
    }

    /// The turn's one transaction: the routine read again (nothing is
    /// written if it changed since the plan), its rows, and its
    /// `considered_until` advanced.
    async fn write(
        &self,
        routine: &StoredRoutine,
        plan: &TickPlan,
        decided: Decided,
        now: DateTime<Utc>,
    ) -> Result<Vec<RoutineRun>, StoreError> {
        let mut tx = self.service.store().begin_write().await?;
        let unchanged = read_routine_in(&mut tx, routine.id)
            .await?
            .is_some_and(|row| {
                row.enabled
                    && !row.newer
                    && row.considered_until == routine.considered_until
                    && row.updated_at == routine.updated_at
            });
        if !unchanged {
            return Ok(Vec::new());
        }
        let mut written = Vec::new();
        for (due_at, decision) in decided.on_time {
            let run = row(routine, now, StartedBy::Schedule, Some(due_at), &decision);
            self.insert(&mut tx, routine, run, &mut written).await?;
        }
        let mut missed_written = false;
        if let Some(span) = plan.missed {
            missed_written = self
                .insert(
                    &mut tx,
                    routine,
                    missed_row(routine, now, &span),
                    &mut written,
                )
                .await?;
        }
        // A catch-up is for a miss this turn recorded, never for one an
        // earlier turn already did.
        if let Some((due_at, decision)) = decided.catch_up.filter(|_| missed_written) {
            let run = row(routine, now, StartedBy::CatchUp, Some(due_at), &decision);
            self.insert(&mut tx, routine, run, &mut written).await?;
        }
        advance_in(&mut tx, routine.id, plan.considered_until, plan.next_due_at).await?;
        tx.commit().await?;
        Ok(written)
    }

    /// Inserts `run` unless its due time is recorded already, and lets
    /// `record_in` write with it; true when it was inserted.
    async fn insert(
        &self,
        conn: &mut SqliteConnection,
        routine: &StoredRoutine,
        run: RoutineRun,
        written: &mut Vec<RoutineRun>,
    ) -> Result<bool, StoreError> {
        if !insert_run_in(conn, &run).await? {
            return Ok(false);
        }
        self.parts.due_runs.record_in(conn, routine, &run).await?;
        written.push(run);
        Ok(true)
    }

    /// How long the loop sleeps after a tick of `kind`: while a wake
    /// settles, `WAKE_TICK`; otherwise until the earliest due routine that
    /// is not failing or the next release, between `TICK_MIN` and
    /// `TICK_MAX`.
    pub(crate) async fn sleep_after(&self, kind: TickKind) -> std::time::Duration {
        if kind == TickKind::Wake {
            return WAKE_TICK;
        }
        let Ok(routines) = self.service.store().routines().await else {
            return TICK_MAX;
        };
        let now = self.service.now();
        let due = routines
            .iter()
            .filter(|r| r.is_kept_by_the_clock() && !self.failing.contains(&r.id))
            .filter_map(|r| r.next_due_at)
            .min()
            .map_or(TICK_MAX, |next| {
                (next - now)
                    .to_std()
                    .unwrap_or_default()
                    .clamp(TICK_MIN, TICK_MAX)
            });
        // Only a release still to come shortens the sleep: one already due
        // (a row held for hours by a limit) never makes the clock spin.
        let mono = self.service.clock().monotonic();
        match self.parts.due_runs.next_release() {
            Some(at) if at > mono => due.min((at - mono).max(TICK_MIN)),
            _ => due,
        }
    }
}

/// Returns when the limits or the programs change while a held row is
/// left: a held run may start now. Never returns with no updates to hear.
async fn held_may_start(
    updates: &mut Option<tokio::sync::broadcast::Receiver<helmsmith_protocol::event::Event>>,
    service: &RoutineService,
) {
    let Some(updates) = updates.as_mut() else {
        return std::future::pending().await;
    };
    loop {
        match updates.recv().await {
            Ok(event) => {
                let wakes = matches!(
                    event.kind,
                    EventKind::LimitsUpdated(_) | EventKind::ProgramsUpdated {}
                );
                if wakes && service.store().held_count().await.unwrap_or(0) > 0 {
                    return;
                }
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                return std::future::pending().await;
            }
        }
    }
}

/// A turn's decisions, made before its transaction.
struct Decided {
    on_time: Vec<(DateTime<Utc>, Decision)>,
    catch_up: Option<(DateTime<Utc>, Decision)>,
}

/// The one row of a span of missed due times.
fn missed_row(routine: &StoredRoutine, now: DateTime<Utc>, span: &MissedSpan) -> RoutineRun {
    let decision = Decision {
        state: RunState::Missed,
        reason: Some(span.reason),
        sentence: None,
    };
    let mut run = row(
        routine,
        now,
        StartedBy::Schedule,
        Some(span.last),
        &decision,
    );
    run.first_missed = Some(span.first);
    run.missed_count = span.count;
    run
}

/// Whether a routine is due at `now`: enabled, scheduled, not newer, and
/// its next due time come. Any other is passed over with no transaction.
fn is_due(routine: &StoredRoutine, now: DateTime<Utc>) -> bool {
    routine.is_kept_by_the_clock() && routine.next_due_at.is_some_and(|next| next <= now)
}

/// A row of `routine`'s, made at `now`.
fn row(
    routine: &StoredRoutine,
    now: DateTime<Utc>,
    started_by: StartedBy,
    due_at: Option<DateTime<Utc>>,
    decision: &Decision,
) -> RoutineRun {
    let sentence = decision
        .sentence
        .clone()
        .or_else(|| decision.reason.map(|r| r.sentence().to_owned()));
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine.id,
        label: routine.spec.label.clone(),
        flow_type: routine.spec.flow_type.name().unwrap_or(FlowTypeName::Solo),
        started_by,
        automatic: true,
        state: decision.state,
        due_at,
        started_at: (decision.state == RunState::Starting).then_some(now),
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: decision.reason,
        reason: sentence,
        created_at: now,
        updated_at: now,
    }
}

/// The routine clock's loop, until it is shut down.
pub struct RoutineClockHandle {
    cancel: CancellationToken,
    task: Option<JoinHandle<()>>,
    #[cfg_attr(not(any(test, feature = "test-util")), allow(dead_code))]
    ticks: tokio::sync::watch::Receiver<(u64, TickKind)>,
}

impl RoutineClockHandle {
    /// Cancels the loop and waits for it to end; a panic in it is logged,
    /// never re-raised.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            if let Err(e) = task.await {
                if e.is_panic() {
                    tracing::error!("the routine clock panicked");
                }
            }
        }
    }

    /// The count and kind of the loop's last tick.
    #[cfg(any(test, feature = "test-util"))]
    pub fn ticks(&self) -> tokio::sync::watch::Receiver<(u64, TickKind)> {
        self.ticks.clone()
    }
}

impl Drop for RoutineClockHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl RoutineService {
    /// Starts the routine clock's loop: it ticks at once, then after each
    /// tick sleeps until the earliest due time or release (between 250 ms
    /// and 30 s), or 5 s while a wake settles, until `cancel`. A change of
    /// the limits or the programs ends the sleep at once while a held row is
    /// left. It is not one of the daemon's tasks: what keeps the daemon up
    /// for the routines is [`RoutineService::keeping_up`], never work in
    /// flight.
    pub fn start_clock(&self, parts: ClockParts, cancel: CancellationToken) -> RoutineClockHandle {
        let mut clock = RoutineClock::new(self.clone(), parts);
        let (sender, ticks) = tokio::sync::watch::channel((0u64, TickKind::First));
        let stop = cancel.clone();
        let mut updates = self.bus().subscribe(None).ok().map(|s| s.live);
        let service = self.clone();
        let task = tokio::spawn(async move {
            let mut count = 0u64;
            loop {
                let report = clock.tick().await;
                let sleep = clock.sleep_after(report.kind).await;
                // Told only now, with the sleep's length known: the timer
                // starts as soon as anyone hears of the tick.
                count += 1;
                let _ = sender.send((count, report.kind));
                tokio::select! {
                    () = stop.cancelled() => break,
                    () = tokio::time::sleep(sleep) => {}
                    () = held_may_start(&mut updates, &service) => {}
                }
            }
        });
        RoutineClockHandle {
            cancel,
            task: Some(task),
            ticks,
        }
    }

    /// What a start settles, before the clock's first tick: runs left
    /// `starting` become `started` (their intent was made) or `failed`;
    /// held runs past their bound become `not_run`; a deleted routine's
    /// runs older than 30 days go. Answers the rows changed, each published.
    ///
    /// # Errors
    ///
    /// [`RoutineError::Store`] on a store failure.
    pub async fn settle_at_start(&self) -> Result<Vec<RoutineRun>, RoutineError> {
        let now = self.now();
        let store = self.store();
        let schedules: std::collections::HashMap<RoutineId, Option<Schedule>> = store
            .routines()
            .await?
            .into_iter()
            .map(|r| (r.id, r.schedule()))
            .collect();
        let mut tx = store.begin_write().await?;
        let mut changed = Vec::new();
        let starting: Vec<RoutineRun> = all_in_state_in(&mut tx, "starting").await?;
        let (mut started, mut failed) = (0u64, 0u64);
        for run in starting {
            let intent: Option<String> = sqlx::query_scalar(NEWEST_INTENT_NAMING_RUN)
                .bind(run.id.to_string())
                .fetch_optional(&mut *tx)
                .await
                .map_err(StoreError::from)?;
            let settled = match intent.and_then(|id| id.parse().ok()) {
                Some(intent_id) => {
                    started += 1;
                    RoutineRun {
                        state: RunState::Started,
                        intent_id: Some(intent_id),
                        updated_at: now,
                        ..run
                    }
                }
                None => {
                    failed += 1;
                    let reason = RunReason::StoppedWhileStarting;
                    RoutineRun {
                        state: RunState::Failed,
                        reason_code: Some(reason),
                        reason: Some(reason.sentence().to_owned()),
                        updated_at: now,
                        ..run
                    }
                }
            };
            write_settled(&mut tx, &settled).await?;
            changed.push(settled);
        }
        let held: Vec<RoutineRun> = all_in_state_in(&mut tx, "held").await?;
        for run in held {
            let schedule = schedules.get(&run.routine_id).and_then(Option::as_ref);
            let Some(due_at) = run.due_at else {
                continue;
            };
            if held_bound(schedule, due_at) > now {
                continue;
            }
            let reason = RunReason::HeldTooLong;
            let settled = RoutineRun {
                state: RunState::NotRun,
                reason_code: Some(reason),
                reason: run
                    .reason
                    .clone()
                    .or_else(|| Some(reason.sentence().to_owned())),
                updated_at: now,
                ..run
            };
            write_settled(&mut tx, &settled).await?;
            changed.push(settled);
        }
        let purged = sqlx::query(
            "DELETE FROM routine_runs WHERE created_at < ?              AND state NOT IN ('starting', 'held')              AND routine_id NOT IN (SELECT id FROM routines)",
        )
        .bind(ts(now - TimeDelta::days(DELETED_RUNS_KEPT_DAYS)))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from)?
        .rows_affected();
        tx.commit().await.map_err(StoreError::from)?;
        if !changed.is_empty() || purged > 0 {
            let held_ended = u64::try_from(changed.len()).unwrap_or(u64::MAX) - started - failed;
            tracing::info!(
                started,
                failed,
                held_ended,
                purged,
                "settled the routines' runs a stopped daemon left"
            );
        }
        for run in &changed {
            self.bus()
                .publish(EventKind::RoutineRunUpdated(Box::new(run.clone())));
        }
        if !changed.is_empty() {
            self.bus().publish(EventKind::RoutinesChanged {});
        }
        self.recount().await;
        Ok(changed)
    }
}

/// The newest intent whose origin names the routine's run `?`. An origin
/// that is not JSON names none: the `CASE`, which SQLite does not reorder,
/// keeps `json_extract` from reading it.
pub(crate) const NEWEST_INTENT_NAMING_RUN: &str = "SELECT i.id FROM intents i      WHERE i.origin_json IS NOT NULL AND CASE WHEN json_valid(i.origin_json) THEN      json_extract(i.origin_json, '$.routine.run_id') = ? ELSE 0 END      ORDER BY i.created_at DESC, i.id DESC LIMIT 1";

/// Every run in `state`, read inside a transaction.
async fn all_in_state_in(
    conn: &mut SqliteConnection,
    state: &str,
) -> Result<Vec<RoutineRun>, StoreError> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT routine_id FROM routine_runs WHERE state = ? ORDER BY routine_id",
    )
    .bind(state)
    .fetch_all(&mut *conn)
    .await?;
    let mut runs = Vec::new();
    for id in ids.iter().filter_map(|id| id.parse::<RoutineId>().ok()) {
        runs.extend(runs_in_state_in(conn, id, state).await?);
    }
    Ok(runs)
}

/// A settled run's state, intent, reason and time.
async fn write_settled(conn: &mut SqliteConnection, run: &RoutineRun) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE routine_runs SET state = ?, intent_id = ?, reason_code = ?, reason = ?,          updated_at = ? WHERE id = ?",
    )
    .bind(helmsmith_kernel::store::enum_to_str(&run.state)?)
    .bind(run.intent_id.map(|id| id.to_string()))
    .bind(run.reason_code.map(RunReason::as_str))
    .bind(&run.reason)
    .bind(ts(run.updated_at))
    .bind(run.id.to_string())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod tests;
