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
use chrono::{DateTime, Utc};
use helmsmith_kernel::store::{
    enum_from_str, enum_to_str, parse_id, parse_ts, ts, Store, StoreError, WarnedOnce,
    MAX_WARNED_ROWS,
};
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{
    ChangedBy, NewRoutine, RoutineRun, RoutineRunsPage, RoutineSchedule, RunReason,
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
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT r.routine_id, COUNT(*) FROM routine_runs r \
             JOIN routines t ON t.id = r.routine_id \
             WHERE r.state IN ('not_run', 'failed') \
             AND (r.reason_code IS NULL OR r.reason_code != 'runs_not_built') \
             AND (t.runs_seen_until IS NULL OR r.created_at > t.runs_seen_until) \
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
