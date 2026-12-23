//! The routines service: make, change, pause, delete and list routines,
//! check a schedule, and read a routine's runs.
//!
//! A save reads what it needs through the store's pools first (the
//! repositories, the other routines' runs a day), then writes in one
//! transaction that reads only through its own connection: on the
//! in-memory store, whose one connection the transaction holds, a pool read
//! inside it would wait for itself.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::store::{enum_to_str, ts, Store, StoreError};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::intent::{FlowType, FlowTypeName};
use helmsmith_protocol::routine::{
    ChangedBy, CutWhy, Routine, RoutineField, RoutineRun, RoutineRunsPage, Routines, RunReason,
    RunState, SaveRoutine, ScheduleCheck, ScheduleCheckRequest, ScheduleCut, ScheduleDays,
    ScheduleSpan, MAX_ROUTINES, RUNS_PAGE_DEFAULT, RUNS_PAGE_MAX, SCHEDULE_COUNT_MAX,
    SCHEDULE_COUNT_RUNS_MAX, SCHEDULE_DAYS_STARTS_MAX, SCHEDULE_RUNS_MAX, SCHEDULE_TIMES_MAX,
    SCHEDULE_WEEK_STARTS_MAX,
};

use crate::clock::TickClock;
use crate::error::RoutineError;
use crate::rows::{
    count_in, label_taken_in, read_routine_in, runs_in_state_in, RoutineRows, StoredRoutine,
};
use crate::rules;
use crate::run::RunParts;
use crate::schedule::check::{check_schedule, counted_a_day, CheckInput};
use crate::schedule::preset::preset_of;
use crate::schedule::span::{check_starts, days_of, span_of, SpanInput, SpanRoutine};
use helmsmith_repositories_service::rows::repos::RepoRows;
use tokio::time::Instant;

/// The store read's deadline for a range's schedule: past it, the read is
/// refused as slow.
pub const SCHEDULE_READ_WITHIN: Duration = Duration::from_secs(2);
/// The walk's deadline: past it, the walk stops and its cut says `Late`.
pub const SCHEDULE_WALK_WITHIN: Duration = Duration::from_secs(1);

/// A range's walk: [`span_of`] or [`days_of`].
pub(crate) type Walk<T> = fn(&SpanInput<'_>, &mut dyn FnMut() -> bool) -> T;

/// A range's answer, logged by its counts only: never a label, a reason or
/// a time a person typed.
pub(crate) trait ScheduleAnswer {
    fn log_read(&self);
}

impl ScheduleAnswer for ScheduleSpan {
    fn log_read(&self) {
        let due: usize = self.due.iter().map(|d| d.at.len()).sum();
        tracing::debug!(
            days = self.days.len(),
            due,
            runs = self.runs.len(),
            missed = self.missed.len(),
            queued = self.queued.len(),
            cut = %cut_word(self.cut.as_ref()),
            "read a week's routines schedule"
        );
    }
}

impl ScheduleAnswer for ScheduleDays {
    fn log_read(&self) {
        let items: u32 = self.days.iter().map(|d| d.counts.total()).sum();
        tracing::debug!(
            days = self.days.len(),
            items,
            cut = %cut_word(self.cut.as_ref()),
            "read a month's routines schedule"
        );
    }
}

fn cut_word(cut: Option<&ScheduleCut>) -> &'static str {
    match cut.map(|c| c.why) {
        None => "none",
        Some(CutWhy::Full) => "full",
        Some(CutWhy::Late) => "late",
    }
}

/// A stored routine as the range's walk reads it.
fn span_routine(routine: &StoredRoutine) -> SpanRoutine {
    SpanRoutine {
        id: routine.id,
        label: routine.spec.label.clone(),
        schedule: routine.schedule(),
        ahead: routine.is_kept_by_the_clock(),
        considered_until: routine.considered_until,
        created_at: routine.created_at,
        updated_at: routine.updated_at,
        runs_a_day: routine.spec.runs_a_day.clone(),
    }
}

/// What the routines service needs.
pub struct RoutinesConfig {
    pub store: Store,
    pub bus: EventBus,
    pub clock: Arc<dyn TickClock>,
}

/// The routines service; cheap to clone.
#[derive(Clone)]
pub struct RoutineService {
    inner: Arc<Inner>,
}

struct Inner {
    config: RoutinesConfig,
    /// Enabled, scheduled routines not made by a newer build, plus held
    /// runs: what keeps the daemon up once keep-alive is wired.
    keep_alive: AtomicUsize,
    /// What the runs are wired with, set once; until then due times are
    /// recorded and not run.
    runs: OnceLock<RunParts>,
    /// The work read out for each routine.
    work_reads: crate::run::work::WorkReadsOut,
}

fn log_store_failure(e: &StoreError, what: &'static str) {
    tracing::warn!(class = e.class(), "{what}");
}

impl RoutineService {
    /// Opens the service over its store.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the routines cannot be read.
    pub async fn open(config: RoutinesConfig) -> Result<RoutineService, StoreError> {
        let service = RoutineService {
            inner: Arc::new(Inner {
                config,
                keep_alive: AtomicUsize::new(0),
                runs: OnceLock::new(),
                work_reads: Default::default(),
            }),
        };
        let count = service.count_keeping_up().await?;
        service.inner.keep_alive.store(count, Ordering::Relaxed);
        Ok(service)
    }

    /// Wires the runs, once; a second call is ignored.
    pub fn set_runs(&self, parts: RunParts) {
        let _ = self.inner.runs.set(parts);
    }

    /// What the runs are wired with; `None` until they are.
    pub fn run_parts(&self) -> Option<&RunParts> {
        self.inner.runs.get()
    }

    /// The work reads out, by routine.
    pub(crate) fn work_reads_out(&self) -> &crate::run::work::WorkReadsOut {
        &self.inner.work_reads
    }

    pub(crate) fn store(&self) -> &Store {
        &self.inner.config.store
    }

    pub(crate) fn bus(&self) -> &EventBus {
        &self.inner.config.bus
    }

    pub(crate) fn clock(&self) -> &dyn TickClock {
        &*self.inner.config.clock
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        self.clock().wall()
    }

    /// The flow types this daemon accepts.
    pub fn accepted_flow_types(&self) -> Vec<FlowTypeName> {
        vec![FlowTypeName::Solo]
    }

    /// Every routine that reads, with its last run and its runs that need a
    /// person, and the flow types this daemon accepts.
    ///
    /// # Errors
    ///
    /// [`RoutineError::Store`] when the rows cannot be read.
    pub async fn list(&self) -> Result<Routines, RoutineError> {
        // Before the first read: a run changed after it is not in this
        // answer's count, so runs-seen with it leaves that run counted.
        let read_at = self.now();
        let store = self.store();
        let stored = store.routines().await?;
        let mut last = store.last_runs().await?;
        let need = store.runs_need_you().await?;
        Ok(Routines {
            routines: stored
                .into_iter()
                .map(|r| {
                    let last_run = last.remove(&r.id);
                    let need = need.get(&r.id).copied().unwrap_or(0);
                    routine_of(r, last_run, need)
                })
                .collect(),
            flow_types: self.accepted_flow_types(),
            read_at,
        })
    }

    /// One routine as the listing shows it.
    async fn read_back(&self, id: RoutineId) -> Result<Routine, RoutineError> {
        let store = self.store();
        let stored = store.routine(id).await?.ok_or(RoutineError::NotFound)?;
        let last_run = store.last_runs().await?.remove(&id);
        let need = store.runs_need_you().await?.get(&id).copied().unwrap_or(0);
        Ok(routine_of(stored, last_run, need))
    }

    /// The other enabled, scheduled routines' counted runs a day.
    async fn others_a_day(&self, except: Option<RoutineId>) -> Result<u32, StoreError> {
        Ok(self
            .store()
            .routines()
            .await?
            .iter()
            .filter(|r| Some(r.id) != except && r.enabled)
            .filter_map(|r| Some(counted_a_day(r.schedule()?.lines(), &r.spec.runs_a_day)))
            .fold(0, u32::saturating_add))
    }

    /// Makes a routine.
    ///
    /// # Errors
    ///
    /// [`RoutineError::Bad`] or [`RoutineError::BadSchedule`] for a rule
    /// broken, [`RoutineError::Full`] past 100 routines,
    /// [`RoutineError::Store`] on a store failure.
    pub async fn create(&self, save: SaveRoutine) -> Result<Routine, RoutineError> {
        let now = self.now();
        let others = self.others_a_day(None).await?;
        let spec = rules::check(self.store(), &save.routine, others, now).await?;
        let next_due_at = next_due(&spec, now);
        let spec_json = serde_json::to_string(&spec).map_err(|_| unwritable())?;
        let id = RoutineId::new();
        let mut tx = self.store().begin_write().await?;
        if count_in(&mut tx).await? >= MAX_ROUTINES {
            return Err(RoutineError::Full);
        }
        if label_taken_in(&mut tx, &spec.label, None).await? {
            return Err(taken(&spec.label));
        }
        sqlx::query(
            "INSERT INTO routines (id, spec_json, enabled, next_due_at, considered_until, \
             changed_by, seen_at, runs_seen_until, created_at, updated_at) \
             VALUES (?, ?, 1, ?, ?, ?, ?, NULL, ?, ?)",
        )
        .bind(id.to_string())
        .bind(&spec_json)
        .bind(next_due_at.map(ts))
        .bind(ts(now))
        .bind(enum_to_str(&save.by)?)
        .bind((save.by == ChangedBy::App).then(|| ts(now)))
        .bind(ts(now))
        .bind(ts(now))
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from)?;
        tx.commit().await.map_err(StoreError::from)?;
        self.changed().await;
        self.read_back(id).await
    }

    /// Changes a routine: the whole of it, from now on.
    ///
    /// # Errors
    ///
    /// As [`Self::create`], and [`RoutineError::NotFound`] for no such
    /// routine, [`RoutineError::Newer`] for a newer build's.
    pub async fn update(&self, id: RoutineId, save: SaveRoutine) -> Result<Routine, RoutineError> {
        let now = self.now();
        let stored = self
            .store()
            .routine(id)
            .await?
            .ok_or(RoutineError::NotFound)?;
        if stored.newer {
            return Err(RoutineError::Newer);
        }
        let others = self.others_a_day(Some(id)).await?;
        let spec = rules::check(self.store(), &save.routine, others, now).await?;
        let spec_json = serde_json::to_string(&spec).map_err(|_| unwritable())?;
        let mut tx = self.store().begin_write().await?;
        let Some(current) = read_routine_in(&mut tx, id).await? else {
            return Err(RoutineError::NotFound);
        };
        if current.newer {
            return Err(RoutineError::Newer);
        }
        if label_taken_in(&mut tx, &spec.label, Some(id)).await? {
            return Err(taken(&spec.label));
        }
        let next_due_at = if current.enabled {
            next_due(&spec, now)
        } else {
            None
        };
        let seen_at = match save.by {
            ChangedBy::App => Some(now),
            ChangedBy::Api => current.seen_at,
        };
        sqlx::query(
            "UPDATE routines SET spec_json = ?, next_due_at = ?, considered_until = ?, \
             changed_by = ?, seen_at = ?, updated_at = ? WHERE id = ?",
        )
        .bind(&spec_json)
        .bind(next_due_at.map(ts))
        .bind(ts(now))
        .bind(enum_to_str(&save.by)?)
        .bind(seen_at.map(ts))
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from)?;
        tx.commit().await.map_err(StoreError::from)?;
        self.changed().await;
        self.read_back(id).await
    }

    /// Deletes a routine by its id, whether it reads or not. Its held runs
    /// end `not_run`; its runs are kept.
    ///
    /// # Errors
    ///
    /// [`RoutineError::NotFound`] for no such routine,
    /// [`RoutineError::Store`] on a store failure.
    pub async fn delete(&self, id: RoutineId) -> Result<(), RoutineError> {
        let now = self.now();
        let mut tx = self.store().begin_write().await?;
        let gone = sqlx::query("DELETE FROM routines WHERE id = ?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(StoreError::from)?;
        if gone.rows_affected() == 0 {
            return Err(RoutineError::NotFound);
        }
        let reason = RunReason::RoutineDeleted;
        let held = runs_in_state_in(&mut tx, id, "held").await?;
        sqlx::query(
            "UPDATE routine_runs SET state = 'not_run', reason_code = ?, reason = ?, \
             updated_at = ? WHERE routine_id = ? AND state = 'held'",
        )
        .bind(reason.as_str())
        .bind(reason.sentence())
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from)?;
        let ended: Vec<RoutineRun> = held
            .into_iter()
            .map(|run| RoutineRun {
                state: RunState::NotRun,
                reason_code: Some(reason),
                reason: Some(reason.sentence().to_owned()),
                updated_at: now,
                ..run
            })
            .collect();
        tx.commit().await.map_err(StoreError::from)?;
        for run in ended {
            self.bus()
                .publish(EventKind::RoutineRunUpdated(Box::new(run)));
        }
        self.changed().await;
        Ok(())
    }

    /// Pauses (false) or resumes (true) a routine by its id, whether it
    /// reads or not, writing only its `enabled`, `considered_until` (now,
    /// when resuming) and `next_due_at`.
    ///
    /// # Errors
    ///
    /// [`RoutineError::NotFound`] for no such routine, and for one that does
    /// not read (whose change is still made); [`RoutineError::Store`] on a
    /// store failure.
    pub async fn set_enabled(&self, id: RoutineId, enabled: bool) -> Result<Routine, RoutineError> {
        let now = self.now();
        let mut tx = self.store().begin_write().await?;
        let done = sqlx::query(
            "UPDATE routines SET enabled = ?, next_due_at = NULL, \
             considered_until = CASE WHEN ? THEN ? ELSE considered_until END WHERE id = ?",
        )
        .bind(i64::from(enabled))
        .bind(enabled)
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(StoreError::from)?;
        if done.rows_affected() == 0 {
            return Err(RoutineError::NotFound);
        }
        let current = read_routine_in(&mut tx, id).await?;
        let next_due_at = current
            .as_ref()
            .filter(|r| r.enabled)
            .and_then(StoredRoutine::schedule)
            .and_then(|s| s.next_after(now));
        if next_due_at.is_some() {
            sqlx::query("UPDATE routines SET next_due_at = ? WHERE id = ?")
                .bind(next_due_at.map(ts))
                .bind(id.to_string())
                .execute(&mut *tx)
                .await
                .map_err(StoreError::from)?;
        }
        tx.commit().await.map_err(StoreError::from)?;
        self.changed().await;
        if current.is_none() {
            return Err(RoutineError::NotFound);
        }
        self.read_back(id).await
    }

    /// A page of a routine's runs, newest first: `limit` from 1 to 200 (50
    /// by default), older than its run `before`. A deleted routine's runs
    /// are read while they are kept.
    ///
    /// # Errors
    ///
    /// [`RoutineError::NotFound`] for a routine with neither a row nor
    /// runs, [`RoutineError::RunNotFound`] for a `before` that is not one of
    /// its runs, [`RoutineError::Store`] on a store failure.
    pub async fn runs(
        &self,
        id: RoutineId,
        before: Option<RoutineRunId>,
        limit: u32,
    ) -> Result<RoutineRunsPage, RoutineError> {
        let store = self.store();
        let exists = sqlx::query_scalar::<_, i64>("SELECT 1 FROM routines WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(store.reader())
            .await
            .map_err(StoreError::from)?
            .is_some();
        if !exists && !store.has_runs(id).await? {
            return Err(RoutineError::NotFound);
        }
        let limit = match limit {
            0 => RUNS_PAGE_DEFAULT,
            n => n.min(RUNS_PAGE_MAX),
        };
        store
            .runs_of(id, before, limit)
            .await?
            .ok_or(RoutineError::RunNotFound)
    }

    /// History was opened: every routine's runs up to `until` no longer
    /// need the person. It never moves back.
    ///
    /// # Errors
    ///
    /// [`RoutineError::Store`] on a store failure.
    pub async fn runs_seen(&self, until: DateTime<Utc>) -> Result<(), RoutineError> {
        sqlx::query(
            "UPDATE routines SET runs_seen_until = ? \
             WHERE runs_seen_until IS NULL OR runs_seen_until < ?",
        )
        .bind(ts(until))
        .bind(ts(until))
        .execute(self.store().writer())
        .await
        .map_err(StoreError::from)?;
        self.changed().await;
        Ok(())
    }

    /// A person opened the routine: it is no longer "changed outside the
    /// app".
    ///
    /// # Errors
    ///
    /// [`RoutineError::NotFound`] for no such routine,
    /// [`RoutineError::Store`] on a store failure.
    pub async fn seen(&self, id: RoutineId) -> Result<(), RoutineError> {
        let done = sqlx::query("UPDATE routines SET seen_at = ? WHERE id = ?")
            .bind(ts(self.now()))
            .bind(id.to_string())
            .execute(self.store().writer())
            .await
            .map_err(StoreError::from)?;
        if done.rows_affected() == 0 {
            return Err(RoutineError::NotFound);
        }
        self.changed().await;
        Ok(())
    }

    /// A schedule's check, as a save would make it, counting the other
    /// enabled routines (all but the one being edited).
    ///
    /// # Errors
    ///
    /// [`RoutineError::Store`] when the other routines cannot be read.
    pub async fn check_schedule(
        &self,
        request: ScheduleCheckRequest,
    ) -> Result<ScheduleCheck, RoutineError> {
        let others = self.others_a_day(request.routine).await?;
        Ok(check_schedule(CheckInput {
            schedule: &request.schedule,
            runs_a_day: &request.runs_a_day,
            app_zone: request.app_zone.as_deref(),
            others_a_day: others,
            now: self.now(),
        }))
    }

    /// A week of the app's day starts: each routine's due times, the runs
    /// and missed times shown, and each day's facts.
    ///
    /// # Errors
    ///
    /// [`RoutineError::BadStarts`] for starts that cannot be read;
    /// [`RoutineError::ScheduleReadSlow`] past the read's deadline;
    /// [`RoutineError::Store`].
    pub async fn schedule_span(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> Result<ScheduleSpan, RoutineError> {
        let read_by = Instant::now() + SCHEDULE_READ_WITHIN;
        self.schedule_within(starts, SCHEDULE_WEEK_STARTS_MAX, read_by, None, span_of)
            .await
    }

    /// A month of the app's day starts: each day's facts only.
    ///
    /// # Errors
    ///
    /// As [`RoutineService::schedule_span`].
    pub async fn schedule_days(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> Result<ScheduleDays, RoutineError> {
        let read_by = Instant::now() + SCHEDULE_READ_WITHIN;
        self.schedule_within(starts, SCHEDULE_DAYS_STARTS_MAX, read_by, None, days_of)
            .await
    }

    /// Reads the routines and their rows by `read_by`, then walks them with
    /// `walk` on a blocking thread, its deadline `walk_by` (else
    /// `SCHEDULE_WALK_WITHIN` after the walk starts).
    pub(crate) async fn schedule_within<T: ScheduleAnswer + Send + 'static>(
        &self,
        starts: Vec<DateTime<Utc>>,
        max_starts: usize,
        read_by: Instant,
        walk_by: Option<Instant>,
        walk: Walk<T>,
    ) -> Result<T, RoutineError> {
        check_starts(&starts, max_starts).map_err(RoutineError::BadStarts)?;
        let (Some(&from), Some(&to)) = (starts.first(), starts.last()) else {
            return Err(RoutineError::BadStarts("no day starts"));
        };
        let read = self
            .store()
            .schedule_read(from, to, SCHEDULE_COUNT_RUNS_MAX);
        let read = match tokio::time::timeout_at(read_by, read).await {
            Ok(read) => read?,
            Err(_) => return Err(RoutineError::ScheduleReadSlow),
        };
        if Instant::now() >= read_by {
            return Err(RoutineError::ScheduleReadSlow);
        }
        let routines: Vec<SpanRoutine> = read.routines.iter().map(span_routine).collect();
        let answer = tokio::task::spawn_blocking(move || {
            let walk_by = walk_by.unwrap_or_else(|| Instant::now() + SCHEDULE_WALK_WITHIN);
            let input = SpanInput {
                starts: &starts,
                routines: &routines,
                runs: &read.runs,
                missed: &read.missed,
                queued: &read.queued,
                rows_complete_until: read.complete_until,
                max_count: SCHEDULE_COUNT_MAX,
                max_times: SCHEDULE_TIMES_MAX,
                max_runs: SCHEDULE_RUNS_MAX,
            };
            walk(&input, &mut || Instant::now() >= walk_by)
        })
        .await
        .map_err(|e| RoutineError::Store(StoreError::Io(std::io::Error::other(e))))?;
        answer.log_read();
        Ok(answer)
    }

    /// The enabled, scheduled routines not made by a newer build that can
    /// start (run Solo, on a repository still added), plus the held runs, as
    /// last counted.
    pub fn keeping_up(&self) -> usize {
        self.inner.keep_alive.load(Ordering::Relaxed)
    }

    async fn count_keeping_up(&self) -> Result<usize, StoreError> {
        let store = self.store();
        let mut scheduled = 0;
        for routine in store.routines().await? {
            if routine.is_kept_by_the_clock() && self.can_start(&routine).await? {
                scheduled += 1;
            }
        }
        Ok(scheduled + store.held_count().await?)
    }

    /// Whether a run of `routine` could ever start: it runs Solo, and its
    /// repository is still added. One that cannot never keeps the daemon up.
    async fn can_start(&self, routine: &StoredRoutine) -> Result<bool, StoreError> {
        if routine.spec.flow_type != FlowType::Solo {
            return Ok(false);
        }
        match routine.spec.repository {
            Some(repo) => Ok(self.store().get_repo(repo).await?.is_some()),
            None => Ok(false),
        }
    }

    /// Counts what keeps the daemon up again.
    pub(crate) async fn recount(&self) {
        match self.count_keeping_up().await {
            Ok(count) => self.inner.keep_alive.store(count, Ordering::Relaxed),
            Err(e) => log_store_failure(&e, "the routines to keep up with could not be counted"),
        }
    }

    /// After a change: `routines_changed`, and the count again.
    async fn changed(&self) {
        self.bus().publish(EventKind::RoutinesChanged {});
        self.recount().await;
    }
}

/// A routine's next due time after `now`; none on demand.
fn next_due(
    spec: &helmsmith_protocol::routine::NewRoutine,
    now: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    crate::schedule::due::Schedule::parse(spec.schedule.as_ref()?)
        .ok()?
        .next_after(now)
}

fn taken(label: &str) -> RoutineError {
    RoutineError::bad(
        RoutineField::Label,
        format!("Another routine is called {label}."),
    )
}

fn unwritable() -> RoutineError {
    RoutineError::Store(StoreError::Corrupt(
        "a routine could not be written as JSON".into(),
    ))
}

/// A stored routine as the listing shows it, with the preset the schedule
/// check would read in its lines.
fn routine_of(stored: StoredRoutine, last_run: Option<RoutineRun>, need: u32) -> Routine {
    let changed_outside_app = stored.changed_outside_app();
    let preset = stored
        .schedule()
        .and_then(|schedule| preset_of(schedule.lines()));
    let next_due_at = if stored.newer || !stored.enabled {
        None
    } else {
        stored.next_due_at
    };
    Routine {
        id: stored.id,
        spec: stored.spec,
        enabled: stored.enabled,
        newer: stored.newer,
        next_due_at,
        changed_by: stored.changed_by,
        changed_outside_app,
        last_run,
        runs_need_you: need,
        created_at: stored.created_at,
        updated_at: stored.updated_at,
        preset,
    }
}
