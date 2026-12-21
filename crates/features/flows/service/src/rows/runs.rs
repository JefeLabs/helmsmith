//! A flow run's rows: the run (`flow_runs`), one row per attempt of each
//! step (`flow_steps`), and the engine's state (`flow_run_state`). One event
//! of a run is one write of all three. A row this build cannot read is
//! never a panic and never quoted: a run whose rows do not read is answered
//! as what of its run row does, and warned about once by its id.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_kernel::store::{
    corrupt, enum_from_str, enum_to_str, opt_ts, parse_id, parse_ts, ts, Store, StoreError,
    MAX_WARNED_ROWS,
};
use helmsmith_protocol::flow_run::{NeedsYouReason, RunState, StepState};
use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

/// A run's own row.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: FlowRunId,
    pub intent_id: IntentId,
    pub goal_id: Option<String>,
    pub flow_id: String,
    pub revision: String,
    /// The flow as the run runs it, kept when the run started.
    pub flow_json: String,
    pub state: RunState,
    /// The step executions made, attempts included.
    pub executions: u32,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub output_json: Option<String>,
    pub failure: Option<String>,
    /// One higher at every write of the run; the engine sets it, the store
    /// writes it as given.
    pub version: u64,
}

/// Why an attempt waits on the person, since when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsYouRow {
    pub reason: NeedsYouReason,
    pub message: String,
    pub since: DateTime<Utc>,
}

/// One attempt of one step of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRow {
    pub run_id: FlowRunId,
    pub step_id: String,
    pub attempt: u32,
    pub state: StepState,
    pub intent_id: Option<IntentId>,
    pub agent_id: Option<AgentId>,
    pub error_name: Option<String>,
    pub error_message: Option<String>,
    pub output_text: Option<String>,
    pub output_json: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub deadline_at: Option<DateTime<Utc>>,
    pub retry_at: Option<DateTime<Utc>>,
    pub needs_you: Option<NeedsYouRow>,
    pub note: Option<String>,
    /// The input the attempt was started with (the runner's steps), kept for
    /// a retry or a recovered start; none for the engine's own steps.
    pub input_text: Option<String>,
    /// The runner has not yet been asked to stop this attempt, which Stop, a
    /// time limit or "Run step again" ended.
    pub stop_owed: bool,
    /// The run's `version` when this row was last written: what a runner's
    /// answer is checked against.
    pub version: u64,
}

/// A run read whole: its row, its step rows by step and attempt, and its
/// state.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredRun {
    pub run: RunRow,
    pub steps: Vec<StepRow>,
    pub state_json: String,
}

/// What one event changed: the run's row, the step rows it wrote, and the
/// whole state.
#[derive(Debug, Clone, Copy)]
pub struct RunWrite<'a> {
    pub run: &'a RunRow,
    pub steps: &'a [StepRow],
    pub state_json: &'a str,
}

/// A run read for a view or a listing: whole, or, when a column of its run
/// row or of a step row does not read (`Corrupt`), what of its run row does.
#[derive(Debug, Clone, PartialEq)]
pub enum RunRead {
    Stored(StoredRun),
    Unreadable(RawRun),
}

impl RunRead {
    /// The run's id.
    pub fn id(&self) -> FlowRunId {
        match self {
            RunRead::Stored(stored) => stored.run.id,
            RunRead::Unreadable(raw) => raw.id,
        }
    }

    /// When the run started, if that reads.
    pub fn started_at(&self) -> Option<DateTime<Utc>> {
        match self {
            RunRead::Stored(stored) => Some(stored.run.started_at),
            RunRead::Unreadable(raw) => raw.started_at,
        }
    }
}

/// The run row's columns read one by one; a column that does not read is
/// `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRun {
    pub id: FlowRunId,
    pub intent_id: Option<IntentId>,
    pub flow_id: Option<String>,
    pub revision: Option<String>,
    pub state: Option<RunState>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
}

/// The store's flow runs.
#[async_trait]
pub trait FlowRunRows {
    /// The run's row upserted, each of `steps` upserted by (run, step,
    /// attempt), and the state replaced, in one transaction: all of them or
    /// none.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] for a number that does not fit its column;
    /// [`StoreError::Sqlx`] when a write fails (nothing of it is stored).
    async fn save_run(&self, write: RunWrite<'_>) -> Result<(), StoreError>;

    /// The run, whole.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] when a column of it does not read, its type
    /// included; [`StoreError::Sqlx`].
    async fn stored_run(&self, id: FlowRunId) -> Result<Option<StoredRun>, StoreError>;

    /// As `stored_run`, with a run whose rows cannot be read answered
    /// `Unreadable` (warned about once by its id) instead of `Corrupt`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`].
    async fn read_run(&self, id: FlowRunId) -> Result<Option<RunRead>, StoreError>;

    /// The intent's runs, newest `started_at` first (an unreadable
    /// `started_at` last); a run whose rows cannot be read is answered
    /// `Unreadable` and warned about once by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`].
    async fn runs_of_intent(&self, intent: IntentId) -> Result<Vec<RunRead>, StoreError>;

    /// Every run `running` or `needs_you`, oldest first.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`].
    async fn live_run_ids(&self) -> Result<Vec<FlowRunId>, StoreError>;

    /// The intent's run that is `running` or `needs_you`, if any. Reads the
    /// `state` column alone, so a run whose other columns are corrupt still
    /// counts.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`].
    async fn live_run_of_intent(&self, intent: IntentId) -> Result<Option<FlowRunId>, StoreError>;

    /// Stop without reading the run: in one transaction, the run's `state`
    /// set `stopped`, its `ended_at` and `version` one higher, and every step
    /// row `running` or `needs_you` marked `stop_owed`, reading no other
    /// column. Answers whether the run was live.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`].
    async fn stop_by_columns(&self, id: FlowRunId, now: DateTime<Utc>) -> Result<bool, StoreError>;

    /// Every attempt whose `stop_owed` is set, in live and ended runs alike,
    /// by run, step and attempt; a row whose `step_id` or `attempt` does not
    /// read is left out and warned about once.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`].
    async fn owed_stops(&self) -> Result<Vec<(FlowRunId, String, u32)>, StoreError>;

    /// The attempt's `stop_owed` cleared: the runner was asked to stop it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`].
    async fn clear_stop_owed(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
    ) -> Result<(), StoreError>;
}

/// A whole number for its column, or `Corrupt` naming it.
fn column_i64<T: TryInto<i64>>(value: T, what: &str) -> Result<i64, StoreError> {
    value
        .try_into()
        .map_err(|_| corrupt(format!("a flow run's {what} does not fit its column")))
}

/// `save_run`'s writes in the caller's transaction (a run's start writes
/// its intent's row in the same one).
///
/// # Errors
///
/// As [`FlowRunRows::save_run`].
pub async fn save_run_in(
    conn: &mut SqliteConnection,
    write: RunWrite<'_>,
) -> Result<(), StoreError> {
    let run = write.run;
    sqlx::query(
        "INSERT INTO flow_runs (id, intent_id, goal_id, flow_id, revision, flow_json, state, \
         executions, started_at, ended_at, output_json, failure, version) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (id) DO UPDATE SET intent_id = excluded.intent_id, \
         goal_id = excluded.goal_id, flow_id = excluded.flow_id, \
         revision = excluded.revision, flow_json = excluded.flow_json, \
         state = excluded.state, executions = excluded.executions, \
         started_at = excluded.started_at, ended_at = excluded.ended_at, \
         output_json = excluded.output_json, failure = excluded.failure, \
         version = excluded.version",
    )
    .bind(run.id.to_string())
    .bind(run.intent_id.to_string())
    .bind(run.goal_id.as_deref())
    .bind(&run.flow_id)
    .bind(&run.revision)
    .bind(&run.flow_json)
    .bind(enum_to_str(&run.state)?)
    .bind(column_i64(run.executions, "executions")?)
    .bind(ts(run.started_at))
    .bind(run.ended_at.map(ts))
    .bind(run.output_json.as_deref())
    .bind(run.failure.as_deref())
    .bind(column_i64(run.version, "version")?)
    .execute(&mut *conn)
    .await?;
    for step in write.steps {
        save_step(conn, step).await?;
    }
    sqlx::query(
        "INSERT INTO flow_run_state (run_id, state_json) VALUES (?, ?) \
         ON CONFLICT (run_id) DO UPDATE SET state_json = excluded.state_json",
    )
    .bind(run.id.to_string())
    .bind(write.state_json)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn save_step(conn: &mut SqliteConnection, step: &StepRow) -> Result<(), StoreError> {
    let needs_you = step.needs_you.as_ref();
    sqlx::query(
        "INSERT INTO flow_steps (run_id, step_id, attempt, state, intent_id, agent_id, \
         error_name, error_message, output_text, output_json, started_at, ended_at, \
         deadline_at, retry_at, needs_you_reason, needs_you_message, needs_you_since, note, \
         input_text, stop_owed, version) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (run_id, step_id, attempt) DO UPDATE SET state = excluded.state, \
         intent_id = excluded.intent_id, agent_id = excluded.agent_id, \
         error_name = excluded.error_name, error_message = excluded.error_message, \
         output_text = excluded.output_text, output_json = excluded.output_json, \
         started_at = excluded.started_at, ended_at = excluded.ended_at, \
         deadline_at = excluded.deadline_at, retry_at = excluded.retry_at, \
         needs_you_reason = excluded.needs_you_reason, \
         needs_you_message = excluded.needs_you_message, \
         needs_you_since = excluded.needs_you_since, note = excluded.note, \
         input_text = excluded.input_text, stop_owed = excluded.stop_owed, \
         version = excluded.version",
    )
    .bind(step.run_id.to_string())
    .bind(&step.step_id)
    .bind(column_i64(step.attempt, "attempt")?)
    .bind(enum_to_str(&step.state)?)
    .bind(step.intent_id.map(|id| id.to_string()))
    .bind(step.agent_id.map(|id| id.to_string()))
    .bind(step.error_name.as_deref())
    .bind(step.error_message.as_deref())
    .bind(step.output_text.as_deref())
    .bind(step.output_json.as_deref())
    .bind(step.started_at.map(ts))
    .bind(step.ended_at.map(ts))
    .bind(step.deadline_at.map(ts))
    .bind(step.retry_at.map(ts))
    .bind(needs_you.map(|n| enum_to_str(&n.reason)).transpose()?)
    .bind(needs_you.map(|n| n.message.as_str()))
    .bind(needs_you.map(|n| ts(n.since)))
    .bind(step.note.as_deref())
    .bind(step.input_text.as_deref())
    .bind(i64::from(step.stop_owed))
    .bind(column_i64(step.version, "version")?)
    .execute(conn)
    .await?;
    Ok(())
}

fn opt_id<T: std::str::FromStr>(r: &SqliteRow, col: &str) -> Result<Option<T>, StoreError>
where
    T::Err: std::fmt::Display,
{
    r.try_get::<Option<String>, _>(col)?
        .as_deref()
        .map(parse_id)
        .transpose()
}

fn run_from_row(r: &SqliteRow) -> Result<RunRow, StoreError> {
    Ok(RunRow {
        id: parse_id(r.try_get("id")?)?,
        intent_id: parse_id(r.try_get("intent_id")?)?,
        goal_id: r.try_get("goal_id")?,
        flow_id: r.try_get("flow_id")?,
        revision: r.try_get("revision")?,
        flow_json: r.try_get("flow_json")?,
        state: enum_from_str(r.try_get("state")?)?,
        executions: u32::try_from(r.try_get::<i64, _>("executions")?).map_err(corrupt)?,
        started_at: parse_ts(r.try_get("started_at")?)?,
        ended_at: opt_ts(r, "ended_at")?,
        output_json: r.try_get("output_json")?,
        failure: r.try_get("failure")?,
        version: u64::try_from(r.try_get::<i64, _>("version")?).map_err(corrupt)?,
    })
}

fn needs_you_from_row(r: &SqliteRow) -> Result<Option<NeedsYouRow>, StoreError> {
    let reason: Option<String> = r.try_get("needs_you_reason")?;
    let message: Option<String> = r.try_get("needs_you_message")?;
    let since = opt_ts(r, "needs_you_since")?;
    match (reason, message, since) {
        (None, None, None) => Ok(None),
        (Some(reason), Some(message), Some(since)) => Ok(Some(NeedsYouRow {
            reason: enum_from_str(&reason)?,
            message,
            since,
        })),
        _ => Err(corrupt("a flow step's needs-you columns disagree")),
    }
}

fn step_from_row(r: &SqliteRow) -> Result<StepRow, StoreError> {
    Ok(StepRow {
        run_id: parse_id(r.try_get("run_id")?)?,
        step_id: r.try_get("step_id")?,
        attempt: u32::try_from(r.try_get::<i64, _>("attempt")?).map_err(corrupt)?,
        state: enum_from_str(r.try_get("state")?)?,
        intent_id: opt_id(r, "intent_id")?,
        agent_id: opt_id(r, "agent_id")?,
        error_name: r.try_get("error_name")?,
        error_message: r.try_get("error_message")?,
        output_text: r.try_get("output_text")?,
        output_json: r.try_get("output_json")?,
        started_at: opt_ts(r, "started_at")?,
        ended_at: opt_ts(r, "ended_at")?,
        deadline_at: opt_ts(r, "deadline_at")?,
        retry_at: opt_ts(r, "retry_at")?,
        needs_you: needs_you_from_row(r)?,
        note: r.try_get("note")?,
        input_text: r.try_get("input_text")?,
        stop_owed: match r.try_get::<i64, _>("stop_owed")? {
            0 => false,
            1 => true,
            _ => return Err(corrupt("a flow step's stop_owed is not 0 or 1")),
        },
        version: u64::try_from(r.try_get::<i64, _>("version")?).map_err(corrupt)?,
    })
}

/// A column whose value sqlx cannot decode as its type is `Corrupt`, as a
/// value that does not parse is: named by what it is, never by its value.
fn decode_is_corrupt(e: StoreError) -> StoreError {
    match e {
        StoreError::Sqlx(sqlx::Error::ColumnDecode { .. } | sqlx::Error::Decode(_)) => {
            corrupt("a flow run's column does not read as its type")
        }
        e => e,
    }
}

/// The run's row's columns, each one alone; a column that does not read is
/// `None`.
fn raw_from_row(id: FlowRunId, r: &SqliteRow) -> RawRun {
    let text = |col: &str| r.try_get::<Option<String>, _>(col).ok().flatten();
    RawRun {
        id,
        intent_id: text("intent_id").and_then(|s| parse_id(&s).ok()),
        flow_id: text("flow_id"),
        revision: text("revision"),
        state: text("state").and_then(|s| enum_from_str(&s).ok()),
        started_at: text("started_at").and_then(|s| parse_ts(&s).ok()),
        ended_at: text("ended_at").and_then(|s| parse_ts(&s).ok()),
    }
}

/// Warns once, by its id alone, that a run's rows do not read.
fn warn_unreadable(store: &Store, id: FlowRunId) {
    if store
        .unreadable_flow_runs()
        .first_sight(&id.to_string(), MAX_WARNED_ROWS)
    {
        tracing::warn!(run_id = %id, code = "row_unreadable", "a stored flow run cannot be read");
    }
}

/// The run read whole in one read transaction.
async fn read_whole(store: &Store, id: FlowRunId) -> Result<Option<StoredRun>, StoreError> {
    let mut tx = store.reader().begin().await?;
    let Some(row) = sqlx::query("SELECT * FROM flow_runs WHERE id = ?")
        .bind(id.to_string())
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(None);
    };
    let run = run_from_row(&row).map_err(decode_is_corrupt)?;
    let steps = sqlx::query("SELECT * FROM flow_steps WHERE run_id = ? ORDER BY step_id, attempt")
        .bind(id.to_string())
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(step_from_row)
        .collect::<Result<Vec<_>, _>>()
        .map_err(decode_is_corrupt)?;
    let state_json: Option<String> =
        sqlx::query_scalar("SELECT state_json FROM flow_run_state WHERE run_id = ?")
            .bind(id.to_string())
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| decode_is_corrupt(e.into()))?;
    tx.commit().await?;
    let state_json = state_json.ok_or_else(|| corrupt("a flow run has no state"))?;
    Ok(Some(StoredRun {
        run,
        steps,
        state_json,
    }))
}

/// The run's row's columns that read, for a run whose rows do not.
async fn read_raw(store: &Store, id: FlowRunId) -> Result<Option<RawRun>, StoreError> {
    let row = sqlx::query("SELECT * FROM flow_runs WHERE id = ?")
        .bind(id.to_string())
        .fetch_optional(store.reader())
        .await?;
    Ok(row.map(|r| raw_from_row(id, &r)))
}

#[async_trait]
impl FlowRunRows for Store {
    async fn save_run(&self, write: RunWrite<'_>) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        save_run_in(&mut tx, write).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn stored_run(&self, id: FlowRunId) -> Result<Option<StoredRun>, StoreError> {
        read_whole(self, id).await
    }

    async fn read_run(&self, id: FlowRunId) -> Result<Option<RunRead>, StoreError> {
        match read_whole(self, id).await {
            Ok(stored) => Ok(stored.map(RunRead::Stored)),
            Err(StoreError::Corrupt(_)) => {
                let raw = read_raw(self, id).await?;
                if raw.is_some() {
                    warn_unreadable(self, id);
                }
                Ok(raw.map(RunRead::Unreadable))
            }
            Err(e) => Err(e),
        }
    }

    async fn runs_of_intent(&self, intent: IntentId) -> Result<Vec<RunRead>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM flow_runs WHERE intent_id = ?")
            .bind(intent.to_string())
            .fetch_all(self.reader())
            .await?;
        let mut reads = Vec::with_capacity(ids.len());
        for id in ids {
            let Ok(id) = parse_id::<FlowRunId>(&id) else {
                tracing::warn!(intent_id = %intent, code = "row_unreadable", "a stored flow run's id cannot be read");
                continue;
            };
            if let Some(read) = self.read_run(id).await? {
                reads.push(read);
            }
        }
        // Newest first; a start that does not read goes last.
        reads.sort_by_key(|read| std::cmp::Reverse(read.started_at()));
        Ok(reads)
    }

    async fn live_run_ids(&self) -> Result<Vec<FlowRunId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM flow_runs WHERE state IN ('running', 'needs_you') \
             ORDER BY started_at, id",
        )
        .fetch_all(self.reader())
        .await?;
        Ok(ids
            .iter()
            .filter_map(|id| parse_id::<FlowRunId>(id).ok())
            .collect())
    }

    async fn live_run_of_intent(&self, intent: IntentId) -> Result<Option<FlowRunId>, StoreError> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT id FROM flow_runs WHERE intent_id = ? AND state IN ('running', 'needs_you') \
             LIMIT 1",
        )
        .bind(intent.to_string())
        .fetch_optional(self.reader())
        .await?;
        Ok(id.and_then(|id| parse_id(&id).ok()))
    }

    async fn stop_by_columns(&self, id: FlowRunId, now: DateTime<Utc>) -> Result<bool, StoreError> {
        let mut tx = self.begin_write().await?;
        let stopped = sqlx::query(
            "UPDATE flow_runs SET state = 'stopped', ended_at = ?, version = version + 1 \
             WHERE id = ? AND state IN ('running', 'needs_you')",
        )
        .bind(ts(now))
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if stopped {
            sqlx::query(
                "UPDATE flow_steps SET stop_owed = 1 \
                 WHERE run_id = ? AND state IN ('running', 'needs_you')",
            )
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(stopped)
    }

    async fn owed_stops(&self) -> Result<Vec<(FlowRunId, String, u32)>, StoreError> {
        let rows = sqlx::query(
            "SELECT run_id, step_id, attempt FROM flow_steps WHERE stop_owed = 1 \
             ORDER BY run_id, step_id, attempt",
        )
        .fetch_all(self.reader())
        .await?;
        let mut owed = Vec::with_capacity(rows.len());
        for row in &rows {
            let read = (|| -> Result<(FlowRunId, String, u32), StoreError> {
                Ok((
                    parse_id(row.try_get("run_id")?)?,
                    row.try_get("step_id")?,
                    u32::try_from(row.try_get::<i64, _>("attempt")?).map_err(corrupt)?,
                ))
            })();
            match read {
                Ok(stop) => owed.push(stop),
                Err(_) => {
                    let run: Option<String> = row.try_get("run_id").ok();
                    let key = format!("owed:{}", run.as_deref().unwrap_or("?"));
                    if self
                        .unreadable_flow_runs()
                        .first_sight(&key, MAX_WARNED_ROWS)
                    {
                        let run_id = run.as_deref().and_then(|r| parse_id::<FlowRunId>(r).ok());
                        tracing::warn!(run_id = ?run_id, code = "row_unreadable", "a flow step owed a stop cannot be read");
                    }
                }
            }
        }
        Ok(owed)
    }

    async fn clear_stop_owed(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE flow_steps SET stop_owed = 0 WHERE run_id = ? AND step_id = ? AND attempt = ?",
        )
        .bind(run.to_string())
        .bind(step)
        .bind(i64::from(attempt))
        .execute(self.writer())
        .await?;
        Ok(())
    }
}
