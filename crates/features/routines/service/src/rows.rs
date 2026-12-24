//! The routines' rows and their runs' (the routines' migration).
//!
//! A routine is kept whole as JSON (`spec_json`, the wire's `NewRoutine`),
//! written only by a save, so a newer build's routine is kept byte for
//! byte. Its reading is strict first; when that fails, each known key is
//! read on its own and a key that does not read takes its default, and the
//! routine is listed as made by a newer build: never fired, never edited.
//! A row neither reads is never a panic and never quoted: a listing leaves
//! it out and warns about it by its id, once while the store is open.

use std::collections::HashMap;
use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::store::{
    enum_from_str, enum_to_str, parse_id, parse_ts, ts, Store, StoreError, WarnedOnce,
    MAX_WARNED_ROWS,
};
use helmsmith_protocol::ids::{IntentId, RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{
    ChangedBy, NewRoutine, RoutineRun, RoutineRunsPage, RoutineSchedule, RunReason, RunState,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

use crate::schedule::due::Schedule;

/// The columns [`routine_of`] reads.
macro_rules! select_routine {
    ($tail:literal) => {
        concat!(
            "SELECT id, spec_json, enabled, next_due_at, considered_until, changed_by, seen_at, \
             runs_seen_until, created_at, updated_at FROM routines ",
            $tail
        )
    };
}

/// The columns [`run_of`] reads.
macro_rules! select_run {
    ($tail:literal) => {
        concat!(
            "SELECT id, routine_id, label, flow_type, started_by, automatic, state, due_at, \
             started_at, first_missed, missed_count, intent_id, flow_run_id, flow_revision, \
             goal_id, message_id, record_count, left_out, reason_code, reason, created_at, \
             updated_at FROM routine_runs ",
            $tail
        )
    };
}

/// [`select_run!`]'s columns of `r`, a run joined with its intent `i`.
macro_rules! select_run_joined {
    ($tail:literal) => {
        concat!(
            "SELECT r.id, r.routine_id, r.label, r.flow_type, r.started_by, r.automatic, \
             r.state, r.due_at, r.started_at, r.first_missed, r.missed_count, r.intent_id, \
             r.flow_run_id, r.flow_revision, r.goal_id, r.message_id, r.record_count, \
             r.left_out, r.reason_code, r.reason, r.created_at, r.updated_at \
             FROM routine_runs r JOIN intents i ON i.id = r.intent_id ",
            $tail
        )
    };
}

/// A routine's live runs: the newest one starting, held or started, and the
/// newest started one with an intent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveRuns {
    pub newest: Option<RoutineRun>,
    pub last_started: Option<RoutineRun>,
}

/// The routines and their rows a range's schedule reads, in one snapshot.
pub struct ScheduleRead {
    pub routines: Vec<StoredRoutine>,
    /// Runs made around the range, never missed rows, oldest first.
    pub runs: Vec<RoutineRun>,
    /// Missed rows whose due times may meet the range.
    pub missed: Vec<RoutineRun>,
    /// The started runs whose intent is still queued, by hand included.
    pub queued: Vec<RoutineRunId>,
    /// A read that was full holds every row before this instant only.
    pub complete_until: Option<DateTime<Utc>>,
}

/// A routine as stored.
#[derive(Clone, PartialEq)]
pub struct StoredRoutine {
    pub id: RoutineId,
    /// The routine as this build reads it: the stored one, or, for a newer
    /// build's, each key this build reads, the rest defaulted.
    pub spec: NewRoutine,
    /// The stored text, byte for byte.
    pub spec_json: String,
    /// Made by a newer build: never fired, never edited here.
    pub newer: bool,
    pub enabled: bool,
    pub next_due_at: Option<DateTime<Utc>>,
    pub considered_until: Option<DateTime<Utc>>,
    pub changed_by: ChangedBy,
    pub seen_at: Option<DateTime<Utc>>,
    pub runs_seen_until: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The id and the flow type only: a label, a prompt and a zone never reach
/// a log.
impl fmt::Debug for StoredRoutine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredRoutine")
            .field("id", &self.id)
            .field("flow_type", &self.spec.flow_type.name())
            .finish_non_exhaustive()
    }
}

impl StoredRoutine {
    /// Its schedule, read; `None` on demand, or for a newer build's routine.
    pub fn schedule(&self) -> Option<Schedule> {
        if self.newer {
            return None;
        }
        Schedule::parse(self.spec.schedule.as_ref()?).ok()
    }

    /// Whether the routine clock keeps it: enabled, scheduled and not newer.
    pub fn is_kept_by_the_clock(&self) -> bool {
        self.enabled && self.schedule().is_some()
    }

    /// Saved through the API since a person last opened it.
    pub fn changed_outside_app(&self) -> bool {
        self.changed_by == ChangedBy::Api && self.seen_at.is_none_or(|s| s < self.updated_at)
    }
}

/// The store's routines and their runs.
#[async_trait]
pub trait RoutineRows {
    /// Every routine that reads, oldest first; a row that does not read is
    /// left out and warned about once, by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn routines(&self) -> Result<Vec<StoredRoutine>, StoreError>;

    /// The routine `id`; `None` when there is none, or it does not read.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the row cannot be read.
    async fn routine(&self, id: RoutineId) -> Result<Option<StoredRoutine>, StoreError>;

    /// A page of `id`'s runs, newest first, older than its run `before`;
    /// `None` when `before` is not one of its runs.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn runs_of(
        &self,
        id: RoutineId,
        before: Option<RoutineRunId>,
        limit: u32,
    ) -> Result<Option<RoutineRunsPage>, StoreError>;

    /// Whether any run of `id` is kept.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn has_runs(&self, id: RoutineId) -> Result<bool, StoreError>;

    /// Each routine's newest run.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn last_runs(&self) -> Result<HashMap<RoutineId, RoutineRun>, StoreError>;

    /// Each routine's runs since History was last opened that need a
    /// person: `not_run` and `failed`, but not a due time recorded while
    /// runs are not built.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn runs_need_you(&self) -> Result<HashMap<RoutineId, u32>, StoreError>;

    /// The runs held, waiting for the gate.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the count cannot be read.
    async fn held_count(&self) -> Result<usize, StoreError>;

    /// The runs in a counted state whose `started_at` is at or after `since`:
    /// of `routine`, or of every routine for `None`; runs by hand count.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the count cannot be read.
    async fn started_since(
        &self,
        routine: Option<RoutineId>,
        since: DateTime<Utc>,
    ) -> Result<u32, StoreError>;

    /// The automatic runs still `starting`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the count cannot be read.
    async fn automatic_starting(&self) -> Result<u32, StoreError>;

    /// The runs `starting`, by hand included.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the count cannot be read.
    async fn runs_starting(&self) -> Result<u32, StoreError>;

    /// The runs `starting` since `before` or earlier, by hand included,
    /// oldest first: the watchdog's.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn starting_since(&self, before: DateTime<Utc>) -> Result<Vec<RoutineRun>, StoreError>;

    /// Whether a run of `routine` is `starting`: its carrier in flight.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when it cannot be read.
    async fn has_starting(&self, routine: RoutineId) -> Result<bool, StoreError>;

    /// The intents of the automatic runs `started` at or after `since`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn automatic_started_intents(
        &self,
        since: DateTime<Utc>,
    ) -> Result<Vec<IntentId>, StoreError>;

    /// The newest run of `routine` starting, held or started, and its newest
    /// started run with an intent, leaving out the run `except`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn live_runs(
        &self,
        routine: RoutineId,
        except: Option<RoutineRunId>,
    ) -> Result<LiveRuns, StoreError>;

    /// The `started` runs of `routine` past its newest `keep` started ones,
    /// newest first, whose intent is `sent` with an open agent, leaving out
    /// `except` (the run just started).
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn runs_past(
        &self,
        routine: RoutineId,
        keep: u32,
        except: RoutineRunId,
    ) -> Result<Vec<RoutineRun>, StoreError>;

    /// The `started` runs whose intent is still `queued`: the automatic ones
    /// only when `automatic_only`, else runs by hand too.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn started_and_queued(&self, automatic_only: bool)
        -> Result<Vec<RoutineRun>, StoreError>;

    /// The `started` runs whose intent is `complete`: made and never sent.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn started_and_unsent(&self) -> Result<Vec<RoutineRun>, StoreError>;

    /// The `started` runs whose intent is `resolved` with no agent ever
    /// made: a person resolved it while it waited `queued`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn started_and_dropped(&self) -> Result<Vec<RoutineRun>, StoreError>;

    /// Every held run, by due time, then by when it was made.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn held_runs(&self) -> Result<Vec<RoutineRun>, StoreError>;

    /// The run `id` of `routine`, if it reads.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the row cannot be read.
    async fn run(
        &self,
        routine: RoutineId,
        id: RoutineRunId,
    ) -> Result<Option<RoutineRun>, StoreError>;

    /// The newest `started_at` of `routine`'s runs, leaving out `except`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn last_started_at(
        &self,
        routine: RoutineId,
        except: Option<RoutineRunId>,
    ) -> Result<Option<DateTime<Utc>>, StoreError>;

    /// The routines and their rows in [`from`, `to`), in one read
    /// transaction: one snapshot. Each of the two row reads takes at most
    /// `limit` rows.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] when the rows cannot be read.
    async fn schedule_read(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        limit: usize,
    ) -> Result<ScheduleRead, StoreError>;
}

fn warn_unreadable_routine(warned: &WarnedOnce, id: &str) {
    if warned.first_sight(id, MAX_WARNED_ROWS) {
        tracing::warn!(routine = %id, "a stored routine cannot be read, so it is left out");
    }
}

fn warn_unreadable_run(warned: &WarnedOnce, id: &str) {
    if warned.first_sight(&format!("run:{id}"), MAX_WARNED_ROWS) {
        tracing::warn!(run = %id, "a stored run of a routine cannot be read, so it is left out");
    }
}

/// A reason code a newer build wrote: warned once by the code, when it is
/// one word as codes are, and read as none.
fn warn_newer_reason(warned: &WarnedOnce, code: &str) {
    let word = !code.is_empty()
        && code.len() <= 40
        && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    let key = if word { code } else { "?" };
    if warned.first_sight(&format!("reason:{key}"), MAX_WARNED_ROWS) {
        if word {
            tracing::warn!(reason_code = %code, "a run's reason code is not known to this build");
        } else {
            tracing::warn!("a run's reason code is not known to this build");
        }
    }
}

/// A run's row read with this store's warnings.
fn readable_run(store: &Store, row: &SqliteRow) -> Option<RoutineRun> {
    let run = run_of(row, Some(store.unreadable_routines()));
    if run.is_none() {
        warn_unreadable_run(
            store.unreadable_routines(),
            &row.try_get::<String, _>("id").unwrap_or_default(),
        );
    }
    run
}

fn limit_of(limit: u32) -> usize {
    usize::try_from(limit).unwrap_or(usize::MAX)
}

#[async_trait]
impl RoutineRows for Store {
    async fn routines(&self) -> Result<Vec<StoredRoutine>, StoreError> {
        let rows = sqlx::query(select_routine!("ORDER BY created_at, id"))
            .fetch_all(self.reader())
            .await?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let routine = routine_of(row);
                if routine.is_none() {
                    warn_unreadable_routine(
                        self.unreadable_routines(),
                        &row.try_get::<String, _>("id").unwrap_or_default(),
                    );
                }
                routine
            })
            .collect())
    }

    async fn routine(&self, id: RoutineId) -> Result<Option<StoredRoutine>, StoreError> {
        let row = sqlx::query(select_routine!("WHERE id = ?"))
            .bind(id.to_string())
            .fetch_optional(self.reader())
            .await?;
        Ok(row.and_then(|row| {
            let routine = routine_of(&row);
            if routine.is_none() {
                warn_unreadable_routine(self.unreadable_routines(), &id.to_string());
            }
            routine
        }))
    }

    async fn runs_of(
        &self,
        id: RoutineId,
        before: Option<RoutineRunId>,
        limit: u32,
    ) -> Result<Option<RoutineRunsPage>, StoreError> {
        let fetch = i64::from(limit) + 1;
        let rows = match before {
            None => {
                sqlx::query(select_run!(
                    "WHERE routine_id = ? ORDER BY created_at DESC, rowid DESC LIMIT ?"
                ))
                .bind(id.to_string())
                .bind(fetch)
                .fetch_all(self.reader())
                .await?
            }
            Some(before) => {
                let at: Option<(String, i64)> = sqlx::query_as(
                    "SELECT created_at, rowid FROM routine_runs WHERE id = ? AND routine_id = ?",
                )
                .bind(before.to_string())
                .bind(id.to_string())
                .fetch_optional(self.reader())
                .await?;
                let Some((created_at, rowid)) = at else {
                    return Ok(None);
                };
                sqlx::query(select_run!(
                    "WHERE routine_id = ? AND (created_at < ? OR (created_at = ? AND rowid < ?)) \
                     ORDER BY created_at DESC, rowid DESC LIMIT ?"
                ))
                .bind(id.to_string())
                .bind(&created_at)
                .bind(&created_at)
                .bind(rowid)
                .bind(fetch)
                .fetch_all(self.reader())
                .await?
            }
        };
        let more = rows.len() > limit_of(limit);
        let runs = rows
            .iter()
            .take(limit_of(limit))
            .filter_map(|row| readable_run(self, row))
            .collect();
        Ok(Some(RoutineRunsPage { runs, more }))
    }

    async fn has_runs(&self, id: RoutineId) -> Result<bool, StoreError> {
        let found: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM routine_runs WHERE routine_id = ? LIMIT 1")
                .bind(id.to_string())
                .fetch_optional(self.reader())
                .await?;
        Ok(found.is_some())
    }

    async fn last_runs(&self) -> Result<HashMap<RoutineId, RoutineRun>, StoreError> {
        let rows = sqlx::query(select_run!(
            "WHERE rowid IN (SELECT rowid FROM (SELECT rowid, ROW_NUMBER() OVER \
             (PARTITION BY routine_id ORDER BY created_at DESC, rowid DESC) AS n \
             FROM routine_runs) WHERE n = 1)"
        ))
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| readable_run(self, row))
            .map(|run| (run.routine_id, run))
            .collect())
    }

    async fn runs_need_you(&self) -> Result<HashMap<RoutineId, u32>, StoreError> {
        // The person's own acts and the routine's own changes are left out,
        // and a row counts by when it last changed: a held row made before
        // History was opened that ends later counts.
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT r.routine_id, COUNT(*) FROM routine_runs r \
             JOIN routines t ON t.id = r.routine_id \
             WHERE (r.state IN ('not_run', 'failed', 'missed') \
                    OR (r.state = 'skipped' AND r.reason_code = 'last_run_waiting')) \
             AND (r.reason_code IS NULL OR r.reason_code NOT IN \
                  ('runs_not_built', 'cancelled', 'routine_paused', 'routine_changed', \
                   'routine_deleted')) \
             AND (t.runs_seen_until IS NULL OR r.updated_at > t.runs_seen_until) \
             GROUP BY r.routine_id",
        )
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, n)| Some((id.parse().ok()?, u32::try_from(n).unwrap_or(u32::MAX))))
            .collect())
    }

    async fn held_count(&self) -> Result<usize, StoreError> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM routine_runs WHERE state = 'held'")
            .fetch_one(self.reader())
            .await?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    async fn started_since(
        &self,
        routine: Option<RoutineId>,
        since: DateTime<Utc>,
    ) -> Result<u32, StoreError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM routine_runs WHERE state IN ('starting', 'started', 'failed') \
             AND started_at >= ?1 AND (?2 IS NULL OR routine_id = ?2)",
        )
        .bind(ts(since))
        .bind(routine.map(|id| id.to_string()))
        .fetch_one(self.reader())
        .await?;
        Ok(count_of(n))
    }

    async fn automatic_starting(&self) -> Result<u32, StoreError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM routine_runs WHERE state = 'starting' AND automatic = 1",
        )
        .fetch_one(self.reader())
        .await?;
        Ok(count_of(n))
    }

    async fn runs_starting(&self) -> Result<u32, StoreError> {
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM routine_runs WHERE state = 'starting'")
                .fetch_one(self.reader())
                .await?;
        Ok(count_of(n))
    }

    async fn has_starting(&self, routine: RoutineId) -> Result<bool, StoreError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM routine_runs WHERE routine_id = ? AND state = 'starting'",
        )
        .bind(routine.to_string())
        .fetch_one(self.reader())
        .await?;
        Ok(n > 0)
    }

    async fn starting_since(&self, before: DateTime<Utc>) -> Result<Vec<RoutineRun>, StoreError> {
        let rows = sqlx::query(select_run!(
            "WHERE state = 'starting' AND started_at <= ? ORDER BY started_at, rowid"
        ))
        .bind(ts(before))
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| readable_run(self, row))
            .collect())
    }

    async fn automatic_started_intents(
        &self,
        since: DateTime<Utc>,
    ) -> Result<Vec<IntentId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT intent_id FROM routine_runs WHERE state = 'started' AND automatic = 1 \
             AND intent_id IS NOT NULL AND started_at >= ? ORDER BY started_at, rowid",
        )
        .bind(ts(since))
        .fetch_all(self.reader())
        .await?;
        Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
    }

    async fn live_runs(
        &self,
        routine: RoutineId,
        except: Option<RoutineRunId>,
    ) -> Result<LiveRuns, StoreError> {
        let except = except.map(|id| id.to_string());
        let newest = sqlx::query(select_run!(
            "WHERE routine_id = ?1 AND state IN ('starting', 'held', 'started') \
             AND (?2 IS NULL OR id <> ?2) ORDER BY created_at DESC, rowid DESC LIMIT 1"
        ))
        .bind(routine.to_string())
        .bind(except.clone())
        .fetch_optional(self.reader())
        .await?;
        let last_started = sqlx::query(select_run!(
            "WHERE routine_id = ?1 AND state = 'started' AND intent_id IS NOT NULL \
             AND (?2 IS NULL OR id <> ?2) ORDER BY started_at DESC, rowid DESC LIMIT 1"
        ))
        .bind(routine.to_string())
        .bind(except)
        .fetch_optional(self.reader())
        .await?;
        Ok(LiveRuns {
            newest: newest.and_then(|row| readable_run(self, &row)),
            last_started: last_started.and_then(|row| readable_run(self, &row)),
        })
    }

    async fn runs_past(
        &self,
        routine: RoutineId,
        keep: u32,
        except: RoutineRunId,
    ) -> Result<Vec<RoutineRun>, StoreError> {
        let rows = sqlx::query(select_run_joined!(
            "JOIN agents a ON a.id = i.agent_id \
             WHERE r.routine_id = ?1 AND r.state = 'started' AND r.id <> ?2 \
             AND i.state = 'sent' AND a.closed_at IS NULL \
             AND r.id NOT IN (SELECT id FROM routine_runs WHERE routine_id = ?1 \
                              AND state = 'started' ORDER BY started_at DESC, rowid DESC \
                              LIMIT ?3) \
             ORDER BY r.started_at DESC, r.rowid DESC"
        ))
        .bind(routine.to_string())
        .bind(except.to_string())
        .bind(i64::from(keep))
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| readable_run(self, row))
            .collect())
    }

    async fn started_and_queued(
        &self,
        automatic_only: bool,
    ) -> Result<Vec<RoutineRun>, StoreError> {
        let rows = sqlx::query(select_run_joined!(
            "WHERE r.state = 'started' AND i.state = 'queued' AND (?1 = 0 OR r.automatic = 1) \
             ORDER BY r.started_at, r.rowid"
        ))
        .bind(i64::from(automatic_only))
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| readable_run(self, row))
            .collect())
    }

    async fn started_and_unsent(&self) -> Result<Vec<RoutineRun>, StoreError> {
        let rows = sqlx::query(select_run_joined!(
            "WHERE r.state = 'started' AND i.state = 'complete' ORDER BY r.started_at, r.rowid"
        ))
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| readable_run(self, row))
            .collect())
    }

    async fn started_and_dropped(&self) -> Result<Vec<RoutineRun>, StoreError> {
        let rows = sqlx::query(select_run_joined!(
            "WHERE r.state = 'started' AND i.state = 'resolved' AND i.agent_id IS NULL \
             AND NOT EXISTS (SELECT 1 FROM agents a WHERE a.intent_id = i.id) \
             ORDER BY r.started_at, r.rowid"
        ))
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| readable_run(self, row))
            .collect())
    }

    async fn held_runs(&self) -> Result<Vec<RoutineRun>, StoreError> {
        let rows = sqlx::query(select_run!(
            "WHERE state = 'held' ORDER BY due_at, created_at, rowid"
        ))
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| readable_run(self, row))
            .collect())
    }

    async fn run(
        &self,
        routine: RoutineId,
        id: RoutineRunId,
    ) -> Result<Option<RoutineRun>, StoreError> {
        let row = sqlx::query(select_run!("WHERE id = ? AND routine_id = ?"))
            .bind(id.to_string())
            .bind(routine.to_string())
            .fetch_optional(self.reader())
            .await?;
        Ok(row.and_then(|row| readable_run(self, &row)))
    }

    async fn last_started_at(
        &self,
        routine: RoutineId,
        except: Option<RoutineRunId>,
    ) -> Result<Option<DateTime<Utc>>, StoreError> {
        let at: Option<String> = sqlx::query_scalar(
            "SELECT MAX(started_at) FROM routine_runs WHERE routine_id = ?1 \
             AND started_at IS NOT NULL AND (?2 IS NULL OR id <> ?2)",
        )
        .bind(routine.to_string())
        .bind(except.map(|id| id.to_string()))
        .fetch_one(self.reader())
        .await?;
        at.map(|text| parse_ts(&text)).transpose()
    }

    async fn schedule_read(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        limit: usize,
    ) -> Result<ScheduleRead, StoreError> {
        schedule_read_with(self, from, to, limit, std::future::ready(())).await
    }
}

/// [`RoutineRows::schedule_read`], running `between` after the routines'
/// read and before the rows'.
pub(crate) async fn schedule_read_with(
    store: &Store,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    limit: usize,
    between: impl std::future::Future<Output = ()> + Send,
) -> Result<ScheduleRead, StoreError> {
    let take = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
    let mut tx = store.reader().begin().await?;
    let rows = sqlx::query(select_routine!("ORDER BY created_at, id"))
        .fetch_all(&mut *tx)
        .await?;
    let routines = rows
        .iter()
        .filter_map(|row| {
            let routine = routine_of(row);
            if routine.is_none() {
                warn_unreadable_routine(
                    store.unreadable_routines(),
                    &row.try_get::<String, _>("id").unwrap_or_default(),
                );
            }
            routine
        })
        .collect();
    between.await;
    let mut run_rows = sqlx::query(select_run!(
        "WHERE routine_id IN (SELECT id FROM routines) AND state <> 'missed' \
         AND created_at >= ?1 AND created_at < ?2 ORDER BY created_at, rowid LIMIT ?3"
    ))
    .bind(ts(from - TimeDelta::hours(SCHEDULE_RUNS_BEFORE_HOURS)))
    .bind(ts(to + TimeDelta::hours(SCHEDULE_RUNS_AFTER_HOURS)))
    .bind(take)
    .fetch_all(&mut *tx)
    .await?;
    let mut missed_rows = sqlx::query(select_run!(
        "WHERE routine_id IN (SELECT id FROM routines) AND automatic = 1 \
         AND state = 'missed' AND due_at >= ?1 AND first_missed < ?2 \
         ORDER BY first_missed, rowid LIMIT ?3"
    ))
    .bind(ts(from))
    .bind(ts(to))
    .bind(take)
    .fetch_all(&mut *tx)
    .await?;
    let queued: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM routine_runs r JOIN intents i ON i.id = r.intent_id \
         WHERE r.state = 'started' AND i.state = 'queued'",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    // A full read's extra row says where its rows stop being complete: a run
    // is never shown more than an hour before its row was made, and a
    // missed row never before its first time.
    let mut complete_until: Option<DateTime<Utc>> = None;
    let mut stops_at = |at: Option<DateTime<Utc>>| {
        if let Some(at) = at {
            complete_until = Some(complete_until.map_or(at, |was| was.min(at)));
        }
    };
    if run_rows.len() > limit {
        let extra = run_rows.pop();
        stops_at(
            extra
                .and_then(|row| time(&row, "created_at"))
                .map(|at| at - TimeDelta::hours(1)),
        );
    }
    if missed_rows.len() > limit {
        let extra = missed_rows.pop();
        stops_at(extra.and_then(|row| opt_time(&row, "first_missed").flatten()));
    }
    Ok(ScheduleRead {
        routines,
        runs: run_rows
            .iter()
            .filter_map(|row| readable_run(store, row))
            .collect(),
        missed: missed_rows
            .iter()
            .filter_map(|row| readable_run(store, row))
            .collect(),
        queued: queued.iter().filter_map(|id| id.parse().ok()).collect(),
        complete_until,
    })
}

/// Runs made this many hours before a range may be shown in it: a catch-up
/// is made at most 12 hours after its due time, and its row is read by when
/// it was made.
const SCHEDULE_RUNS_BEFORE_HOURS: i64 = 13;
/// Runs made this many hours after a range may be shown in it: a scheduled
/// run's row is made within minutes of its due time.
const SCHEDULE_RUNS_AFTER_HOURS: i64 = 1;

/// A count of the store's, held to `u32`.
/// Whether a run in `state` counts toward its routine's cap and the day's
/// 50: the states `started_since` counts.
pub(crate) fn counts_toward_caps(state: RunState) -> bool {
    matches!(
        state,
        RunState::Starting | RunState::Started | RunState::Failed
    )
}

fn count_of(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(if n < 0 { 0 } else { u32::MAX })
}

/// A stored routine's spec as this build reads it, and whether a newer
/// build made it: its strict reading failed, its flow type is not known
/// here, or its schedule does not read.
pub(crate) fn read_spec(json: &str) -> Option<(NewRoutine, bool)> {
    let (spec, strict) = match serde_json::from_str::<NewRoutine>(json) {
        Ok(spec) => (spec, true),
        Err(_) => (lenient(json)?, false),
    };
    let newer = !strict
        || spec.flow_type.is_newer()
        || spec
            .schedule
            .as_ref()
            .is_some_and(|s| Schedule::parse(s).is_err());
    Some((spec, newer))
}

fn key<T: DeserializeOwned>(map: &Map<String, Value>, name: &str) -> Option<T> {
    map.get(name)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
}

/// Each known key read on its own, with its strict type; a key that does
/// not read takes its default, and an unknown key is skipped. `label` and
/// `prompt` must be strings.
fn lenient(json: &str) -> Option<NewRoutine> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json) else {
        return None;
    };
    let label = map.get("label")?.as_str()?;
    let prompt = map.get("prompt")?.as_str()?;
    let mut spec: NewRoutine =
        serde_json::from_value(serde_json::json!({"label": label, "prompt": prompt})).ok()?;
    if let Some(flow_type) = key(&map, "flow_type") {
        spec.flow_type = flow_type;
    }
    spec.schedule = map.get("schedule").and_then(lenient_schedule);
    spec.repository = key(&map, "repository").unwrap_or_default();
    spec.more_repositories = key(&map, "more_repositories").unwrap_or_default();
    if let Some(kind) = key(&map, "kind") {
        spec.kind = kind;
    }
    spec.program = key(&map, "program").unwrap_or_default();
    spec.model = key(&map, "model").unwrap_or_default();
    spec.effort = key(&map, "effort").unwrap_or_default();
    spec.role = key(&map, "role").unwrap_or_default();
    spec.runs_a_day = key(&map, "runs_a_day").unwrap_or_default();
    if let Some(keep_runs) = key(&map, "keep_runs") {
        spec.keep_runs = keep_runs;
    }
    Some(spec)
}

/// A schedule read strictly, or its zone and lines with `missed` read on
/// its own.
fn lenient_schedule(value: &Value) -> Option<RoutineSchedule> {
    if let Ok(schedule) = serde_json::from_value(value.clone()) {
        return Some(schedule);
    }
    let map = value.as_object()?;
    Some(RoutineSchedule {
        zone: key(map, "zone")?,
        times: key(map, "times")?,
        missed: key(map, "missed").unwrap_or_default(),
    })
}

fn opt_time(row: &SqliteRow, col: &str) -> Option<Option<DateTime<Utc>>> {
    match row.try_get::<Option<String>, _>(col).ok()? {
        None => Some(None),
        Some(text) => parse_ts(&text).ok().map(Some),
    }
}

fn time(row: &SqliteRow, col: &str) -> Option<DateTime<Utc>> {
    parse_ts(&row.try_get::<String, _>(col).ok()?).ok()
}

fn opt_id<T: std::str::FromStr>(row: &SqliteRow, col: &str) -> Option<Option<T>> {
    match row.try_get::<Option<String>, _>(col).ok()? {
        None => Some(None),
        Some(text) => text.parse().ok().map(Some),
    }
}

fn routine_of(row: &SqliteRow) -> Option<StoredRoutine> {
    let spec_json: String = row.try_get("spec_json").ok()?;
    let (spec, newer) = read_spec(&spec_json)?;
    Some(StoredRoutine {
        id: parse_id(&row.try_get::<String, _>("id").ok()?).ok()?,
        spec,
        spec_json,
        newer,
        enabled: row.try_get::<i64, _>("enabled").ok()? != 0,
        next_due_at: opt_time(row, "next_due_at")?,
        considered_until: opt_time(row, "considered_until")?,
        changed_by: enum_from_str(&row.try_get::<String, _>("changed_by").ok()?).ok()?,
        seen_at: opt_time(row, "seen_at")?,
        runs_seen_until: opt_time(row, "runs_seen_until")?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
    })
}

/// A run's row; a reason code this build does not know reads as none (and
/// is warned about once, when `warned` is given).
pub(crate) fn run_of(row: &SqliteRow, warned: Option<&WarnedOnce>) -> Option<RoutineRun> {
    let reason_code = match row.try_get::<Option<String>, _>("reason_code").ok()? {
        None => None,
        Some(code) => {
            let known = RunReason::from_code(&code);
            if known.is_none() {
                if let Some(warned) = warned {
                    warn_newer_reason(warned, &code);
                }
            }
            known
        }
    };
    Some(RoutineRun {
        id: parse_id(&row.try_get::<String, _>("id").ok()?).ok()?,
        routine_id: parse_id(&row.try_get::<String, _>("routine_id").ok()?).ok()?,
        label: row.try_get("label").ok()?,
        flow_type: enum_from_str(&row.try_get::<String, _>("flow_type").ok()?).ok()?,
        started_by: enum_from_str(&row.try_get::<String, _>("started_by").ok()?).ok()?,
        automatic: row.try_get::<i64, _>("automatic").ok()? != 0,
        state: enum_from_str(&row.try_get::<String, _>("state").ok()?).ok()?,
        due_at: opt_time(row, "due_at")?,
        started_at: opt_time(row, "started_at")?,
        first_missed: opt_time(row, "first_missed")?,
        missed_count: u32::try_from(row.try_get::<i64, _>("missed_count").ok()?).ok()?,
        intent_id: opt_id(row, "intent_id")?,
        flow_run_id: opt_id(row, "flow_run_id")?,
        flow_revision: row.try_get("flow_revision").ok()?,
        goal_id: row.try_get("goal_id").ok()?,
        message_id: opt_id(row, "message_id")?,
        record_count: u64::try_from(row.try_get::<i64, _>("record_count").ok()?).ok()?,
        left_out: u64::try_from(row.try_get::<i64, _>("left_out").ok()?).ok()?,
        reason_code,
        reason: row.try_get("reason").ok()?,
        created_at: time(row, "created_at")?,
        updated_at: time(row, "updated_at")?,
    })
}

/// The routine `id` read inside a transaction; `None` when there is none,
/// or it does not read.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when the row cannot be read.
pub(crate) async fn read_routine_in(
    conn: &mut SqliteConnection,
    id: RoutineId,
) -> Result<Option<StoredRoutine>, StoreError> {
    let row = sqlx::query(select_routine!("WHERE id = ?"))
        .bind(id.to_string())
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row.as_ref().and_then(routine_of))
}

/// The routine `id`'s runs in `state`, read inside a transaction.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when the rows cannot be read.
pub(crate) async fn runs_in_state_in(
    conn: &mut SqliteConnection,
    id: RoutineId,
    state: &str,
) -> Result<Vec<RoutineRun>, StoreError> {
    let rows = sqlx::query(select_run!(
        "WHERE routine_id = ? AND state = ? ORDER BY created_at, rowid"
    ))
    .bind(id.to_string())
    .bind(state)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.iter().filter_map(|row| run_of(row, None)).collect())
}

fn opt_ts(at: Option<DateTime<Utc>>) -> Option<String> {
    at.map(ts)
}

fn stored_count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Inserts `run` unless the unique index already holds its due time
/// (`ON CONFLICT DO NOTHING`); true when the row was inserted.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when it cannot be written.
pub(crate) async fn insert_run_in(
    conn: &mut SqliteConnection,
    run: &RoutineRun,
) -> Result<bool, StoreError> {
    let done = sqlx::query(
        "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, \
         state, due_at, started_at, first_missed, missed_count, intent_id, flow_run_id, \
         flow_revision, goal_id, message_id, record_count, left_out, reason_code, reason, \
         created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT DO NOTHING",
    )
    .bind(run.id.to_string())
    .bind(run.routine_id.to_string())
    .bind(&run.label)
    .bind(enum_to_str(&run.flow_type)?)
    .bind(enum_to_str(&run.started_by)?)
    .bind(i64::from(run.automatic))
    .bind(enum_to_str(&run.state)?)
    .bind(opt_ts(run.due_at))
    .bind(opt_ts(run.started_at))
    .bind(opt_ts(run.first_missed))
    .bind(i64::from(run.missed_count))
    .bind(run.intent_id.map(|id| id.to_string()))
    .bind(run.flow_run_id.map(|id| id.to_string()))
    .bind(&run.flow_revision)
    .bind(&run.goal_id)
    .bind(run.message_id.map(|id| id.to_string()))
    .bind(stored_count(run.record_count))
    .bind(stored_count(run.left_out))
    .bind(run.reason_code.map(RunReason::as_str))
    .bind(&run.reason)
    .bind(ts(run.created_at))
    .bind(ts(run.updated_at))
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Writes `run`'s state, `started_at`, intent, reason and `updated_at`, only
/// while the stored row is still in `from`; true when it was written.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when it cannot be written.
pub(crate) async fn update_run_from_in(
    conn: &mut SqliteConnection,
    run: &RoutineRun,
    from: RunState,
) -> Result<bool, StoreError> {
    let from = enum_to_str(&from)?;
    let done = run_update(run, Some(from)).execute(&mut *conn).await?;
    Ok(done.rows_affected() == 1)
}

/// Writes `run` (its carrier's late answer) only while the stored row is
/// the watchdog's ending: `not_run` for `could_not_start`; true when it was
/// written.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when it cannot be written.
pub(crate) async fn update_run_ended_unstarted_in(
    conn: &mut SqliteConnection,
    run: &RoutineRun,
) -> Result<bool, StoreError> {
    let done = sqlx::query(
        "UPDATE routine_runs SET state = ?, started_at = ?, intent_id = ?, reason_code = ?, \
         reason = ?, updated_at = ? WHERE id = ? AND state = 'not_run' \
         AND reason_code = 'could_not_start'",
    )
    .bind(enum_to_str(&run.state)?)
    .bind(opt_ts(run.started_at))
    .bind(run.intent_id.map(|id| id.to_string()))
    .bind(run.reason_code.map(RunReason::as_str))
    .bind(run.reason.clone())
    .bind(ts(run.updated_at))
    .bind(run.id.to_string())
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Writes `run`, failed, over the row the watchdog wrote `started` with the
/// same intent: whether it was written.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when it cannot be written.
pub(crate) async fn update_run_failed_after_started_in(
    conn: &mut SqliteConnection,
    run: &RoutineRun,
) -> Result<bool, StoreError> {
    let Some(intent) = run.intent_id else {
        return Ok(false);
    };
    let done = sqlx::query(
        "UPDATE routine_runs SET state = ?, reason_code = ?, reason = ?, updated_at = ? \
         WHERE id = ? AND state = 'started' AND intent_id = ?",
    )
    .bind(enum_to_str(&run.state)?)
    .bind(run.reason_code.map(RunReason::as_str))
    .bind(run.reason.clone())
    .bind(ts(run.updated_at))
    .bind(run.id.to_string())
    .bind(intent.to_string())
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// The update of a run's changing columns, while its state is `from` when
/// one is given.
fn run_update(
    run: &RoutineRun,
    from: Option<String>,
) -> sqlx::query::Query<'static, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    sqlx::query(
        "UPDATE routine_runs SET state = ?, started_at = ?, intent_id = ?, reason_code = ?, \
         reason = ?, updated_at = ? WHERE id = ? AND (? IS NULL OR state = ?)",
    )
    .bind(enum_to_str(&run.state).unwrap_or_default())
    .bind(opt_ts(run.started_at))
    .bind(run.intent_id.map(|id| id.to_string()))
    .bind(run.reason_code.map(RunReason::as_str))
    .bind(run.reason.clone())
    .bind(ts(run.updated_at))
    .bind(run.id.to_string())
    .bind(from.clone())
    .bind(from)
}

/// A held run `starting` from `now`, only while it is held and its routine is
/// enabled and one this build reads (not newer): true when this call claimed
/// it.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when it cannot be read or written.
pub(crate) async fn claim_held_in(
    conn: &mut SqliteConnection,
    run: RoutineRunId,
    now: DateTime<Utc>,
) -> Result<bool, StoreError> {
    let routine: Option<String> =
        sqlx::query_scalar("SELECT routine_id FROM routine_runs WHERE id = ? AND state = 'held'")
            .bind(run.to_string())
            .fetch_optional(&mut *conn)
            .await?;
    let Some(routine) = routine.and_then(|id| id.parse::<RoutineId>().ok()) else {
        return Ok(false);
    };
    let runs = read_routine_in(conn, routine)
        .await?
        .is_some_and(|r| r.enabled && !r.newer);
    if !runs {
        return Ok(false);
    }
    let done = sqlx::query(
        "UPDATE routine_runs SET state = 'starting', started_at = ?, updated_at = ? \
         WHERE id = ? AND state = 'held'",
    )
    .bind(ts(now))
    .bind(ts(now))
    .bind(run.to_string())
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Moves a routine's `considered_until` and `next_due_at`, inside the
/// transaction that wrote its runs.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when it cannot be written.
pub(crate) async fn advance_in(
    conn: &mut SqliteConnection,
    id: RoutineId,
    considered_until: DateTime<Utc>,
    next_due_at: Option<DateTime<Utc>>,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE routines SET considered_until = ?, next_due_at = ? WHERE id = ?")
        .bind(ts(considered_until))
        .bind(opt_ts(next_due_at))
        .bind(id.to_string())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// How many routines are stored, read or not.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when the count cannot be read.
pub(crate) async fn count_in(conn: &mut SqliteConnection) -> Result<usize, StoreError> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM routines")
        .fetch_one(&mut *conn)
        .await?;
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

/// Whether another routine's label is `label`, ASCII case ignored. Every
/// row's label counts, a newer or unreadable row's too, when its JSON holds
/// one.
///
/// # Errors
///
/// [`StoreError::Sqlx`] when the rows cannot be read.
pub(crate) async fn label_taken_in(
    conn: &mut SqliteConnection,
    label: &str,
    except: Option<RoutineId>,
) -> Result<bool, StoreError> {
    let found: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM routines WHERE id != ? AND CASE WHEN json_valid(spec_json) THEN \
         lower(trim(json_extract(spec_json, '$.label'))) = lower(?) ELSE 0 END LIMIT 1",
    )
    .bind(except.map(|id| id.to_string()).unwrap_or_default())
    .bind(label)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(found.is_some())
}

#[cfg(test)]
mod tests;
