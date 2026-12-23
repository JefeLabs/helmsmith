//! A person's prompt-based operations, the operation a monitor runs when it
//! alerts, and each call of an operation (migration `0023`). A call's state is
//! `starting`, `started`, `not_run`, `failed`, or `waiting`: an alert's
//! automatic call refused by the slot, tried again while its alert is open.
//!
//! A person's operation is kept whole as JSON beside its id and times, as a
//! person's monitor is. A row that cannot be read (edited by hand, or written
//! by a later build) is never a panic and never quoted: a listing leaves it
//! out and warns about it by its id, once while the store is open, a
//! single-row read answers a fixed [`StoreError::Corrupt`], and no write
//! replaces it, since a caller that cannot read it cannot rewrite it. The
//! text of a parse failure can quote the prompt it met, so it is never kept.

use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_protocol::ids::{AgentId, IntentId, OperationCallId, RepoId};
use helmsmith_protocol::plugin::RecordRef;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, NewPromptOperation, OnAlert, OperationCall, OperationCallsQuery,
    OperationOutcome, MAX_CALL_RECORDS_KEPT, MAX_CALL_RECORDS_SHOWN,
};
use sqlx::sqlite::SqliteRow;
use sqlx::{QueryBuilder, Row, Sqlite};

use helmsmith_kernel::store::{
    enum_from_str, enum_to_str, parse_id, parse_ts, ts, Store, StoreError, MAX_WARNED_ROWS,
};

/// The fixed text of a single-row read of an operation that cannot be parsed.
pub(crate) const UNREADABLE_OPERATION: &str = "a stored prompt-based operation cannot be read";
/// The fixed text of a single-row read of a follow-up that cannot be parsed.
const UNREADABLE_FOLLOW_UP: &str = "a stored follow-up of a monitor cannot be read";
/// The fixed text of a single-row read of a call that cannot be parsed.
pub(crate) const UNREADABLE_CALL: &str = "a stored operation call cannot be read";
/// The fixed text of the declared monitors not written as JSON for a count:
/// a failure of this daemon, never of a stored row.
const DECLARED_NOT_WRITTEN: &str = "the monitors the plugins declare could not be written as JSON";

/// The most calls one listing gives, and the number it gives with none asked.
const MAX_CALLS_LISTED: u32 = 200;
const DEFAULT_CALLS_LISTED: u32 = 50;
/// Records one statement writes: five values each, far under SQLite's limit
/// on parameters.
const RECORDS_PER_STATEMENT: usize = 400;

/// A `SELECT` of the columns [`call_of`] reads, then `$tail`.
macro_rules! select_call {
    ($tail:literal) => {
        concat!(
            "SELECT id, operation_id, label, started_by, alert_id, monitor_id, automatic, state, \
             outcome, agent_id, intent_id, record_count, left_out, reason, created_at, \
             updated_at FROM operation_calls ",
            $tail
        )
    };
}

/// A person's operation as stored.
#[derive(Clone, PartialEq)]
pub struct StoredOperation {
    pub id: String,
    pub new: NewPromptOperation,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The id and the times, never the operation: it holds a prompt.
impl fmt::Debug for StoredOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredOperation")
            .field("id", &self.id)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish_non_exhaustive()
    }
}

/// What automatic calls hold now ([`Store::automatic_in_flight`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomaticInFlight {
    /// Automatic `chat` calls whose agent is not made yet, and those whose
    /// agent's id cannot be read.
    pub starting_chat: u32,
    /// Automatic `intent` calls whose intent is not made yet, and those whose
    /// intent's id cannot be read.
    pub starting_intent: u32,
    /// The open agents of the `started` automatic `chat` calls.
    pub chat_agents: Vec<AgentId>,
    /// The intents of the `started` automatic `intent` calls of the day.
    pub intents: Vec<IntentId>,
}

/// What [`Store::settle_starting_calls`] did to the calls a stopped daemon
/// left `starting`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettledCalls {
    /// Calls marked `started`: their agent's message was recorded, or their
    /// intent was made.
    pub started: u64,
    /// Calls marked `failed`.
    pub failed: u64,
    /// The open agents never sent their message: those of the calls marked
    /// `failed` now, and those an earlier start's close left open.
    pub unsent: Vec<AgentId>,
}

fn unreadable_operation() -> StoreError {
    StoreError::Corrupt(UNREADABLE_OPERATION.into())
}

fn unreadable_follow_up() -> StoreError {
    StoreError::Corrupt(UNREADABLE_FOLLOW_UP.into())
}

fn unreadable_call() -> StoreError {
    StoreError::Corrupt(UNREADABLE_CALL.into())
}

fn time_of(row: &SqliteRow, col: &str) -> Option<DateTime<Utc>> {
    parse_ts(&row.try_get::<String, _>(col).ok()?).ok()
}

/// A nullable id column: `None` when it cannot be read, `Some(None)` when it
/// is null.
fn opt_id_of<T: FromStr>(row: &SqliteRow, col: &str) -> Option<Option<T>> {
    match row.try_get::<Option<String>, _>(col).ok()? {
        None => Some(None),
        Some(text) => text.parse().ok().map(Some),
    }
}

fn operation_of(row: &SqliteRow) -> Option<StoredOperation> {
    let spec_json = row.try_get::<String, _>("spec_json").ok()?;
    Some(StoredOperation {
        id: row.try_get("id").ok()?,
        new: serde_json::from_str(&spec_json).ok()?,
        created_at: time_of(row, "created_at")?,
        updated_at: time_of(row, "updated_at")?,
    })
}

fn follow_up_of(row: &SqliteRow) -> Option<(String, OnAlert)> {
    let run_cap_json = row.try_get::<String, _>("run_cap_json").ok()?;
    Some((
        row.try_get("monitor_id").ok()?,
        OnAlert {
            operation_id: row.try_get("operation_id").ok()?,
            run_cap: serde_json::from_str(&run_cap_json).ok()?,
        },
    ))
}

/// The call a row holds, with no records: [`Store::call`] and
/// [`Store::calls`] read those.
fn call_of(row: &SqliteRow) -> Option<OperationCall> {
    let started_by = match row.try_get::<String, _>("started_by").ok()?.as_str() {
        "person" => CallStarter::Person,
        "alert" => CallStarter::Alert {
            alert_id: row.try_get::<String, _>("alert_id").ok()?.parse().ok()?,
            monitor_id: row.try_get("monitor_id").ok()?,
            automatic: row.try_get::<i64, _>("automatic").ok()? != 0,
        },
        _ => return None,
    };
    Some(OperationCall {
        id: row.try_get::<String, _>("id").ok()?.parse().ok()?,
        operation_id: row.try_get("operation_id").ok()?,
        label: row.try_get("label").ok()?,
        started_by,
        state: enum_from_str(&row.try_get::<String, _>("state").ok()?).ok()?,
        outcome: enum_from_str(&row.try_get::<String, _>("outcome").ok()?).ok()?,
        agent_id: opt_id_of(row, "agent_id")?,
        intent_id: opt_id_of(row, "intent_id")?,
        records: Vec::new(),
        record_count: u64::try_from(row.try_get::<i64, _>("record_count").ok()?).ok()?,
        left_out: u64::try_from(row.try_get::<i64, _>("left_out").ok()?).ok()?,
        reason: row.try_get("reason").ok()?,
        created_at: time_of(row, "created_at")?,
        updated_at: time_of(row, "updated_at")?,
    })
}

/// A count as the number the wire and the callers use, held to its range.
fn count_of(n: i64) -> u32 {
    u32::try_from(n.max(0)).unwrap_or(u32::MAX)
}

/// A count as the integer the database stores, held to its range.
fn stored_count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The query, a string literal, of the newest intent whose stored origin
/// names the call `$call` (an SQL expression: a column or a `?`). An origin
/// that is not JSON names none: the `CASE`, which SQLite does not reorder,
/// keeps `json_extract` from reading it.
macro_rules! newest_intent_naming {
    ($call:literal) => {
        concat!(
            "SELECT i.id FROM intents i WHERE i.origin_json IS NOT NULL AND ",
            "CASE WHEN json_valid(i.origin_json) THEN ",
            "json_extract(i.origin_json, '$.operation.call_id') = ",
            $call,
            " ELSE 0 END ORDER BY i.created_at DESC, i.id DESC LIMIT 1"
        )
    };
}

/// Writes the first [`MAX_CALL_RECORDS_KEPT`] of `records` for call `call_id`,
/// in order, in the transaction `conn` is in.
async fn write_records(
    conn: &mut sqlx::SqliteConnection,
    call_id: OperationCallId,
    records: &[RecordRef],
) -> Result<(), StoreError> {
    let kept = &records[..records.len().min(MAX_CALL_RECORDS_KEPT)];
    let mut ord: i64 = 0;
    for chunk in kept.chunks(RECORDS_PER_STATEMENT) {
        let mut insert = QueryBuilder::<Sqlite>::new(
            "INSERT INTO operation_call_records (call_id, ord, plugin_id, resource, item_id) ",
        );
        insert.push_values(chunk, |mut row, record| {
            row.push_bind(call_id.to_string())
                .push_bind(ord)
                .push_bind(&record.plugin_id)
                .push_bind(&record.resource)
                .push_bind(&record.id);
            ord += 1;
        });
        insert.build().execute(&mut *conn).await?;
    }
    Ok(())
}

/// Writes `call`'s state, agent, intent, counts, reason and `updated_at`
/// over its row.
async fn write_call<'e, E>(executor: E, call: &OperationCall) -> Result<(), StoreError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query(
        "UPDATE operation_calls SET state = ?, agent_id = ?, intent_id = ?, \
         record_count = ?, left_out = ?, reason = ?, updated_at = ? WHERE id = ?",
    )
    .bind(enum_to_str(&call.state)?)
    .bind(call.agent_id.map(|id| id.to_string()))
    .bind(call.intent_id.map(|id| id.to_string()))
    .bind(stored_count(call.record_count))
    .bind(stored_count(call.left_out))
    .bind(call.reason.as_deref())
    .bind(ts(call.updated_at))
    .bind(call.id.to_string())
    .execute(executor)
    .await?;
    Ok(())
}

/// The store's prompt-based operations, monitors' follow-ups and operation calls.
#[async_trait]
pub trait OperationRows {
    /// Warns that the follow-up of monitor `id` cannot be read and is left
    /// out, by the monitor's id only, once while the store is open.
    fn warn_unreadable_follow_up(&self, id: &str);

    /// Whether to warn now that the follow-up of monitor `id` is left out of
    /// a list: the first time while the store is open, for every service
    /// over it.
    fn first_left_out_follow_up(&self, id: &str) -> bool;

    /// Stores a person's operation as `id`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure (an operation with this id
    /// is stored already, for one), [`StoreError::Corrupt`] if it cannot be
    /// written as JSON.
    async fn insert_user_operation(
        &self,
        id: &str,
        new: &NewPromptOperation,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// Replaces a person's operation and its `updated_at`; false when there
    /// is no row of that id. A row that cannot be read is replaced like any
    /// other here: the caller reads it first with [`Store::user_operation`],
    /// which refuses it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`] if
    /// it cannot be written as JSON.
    async fn update_user_operation(
        &self,
        id: &str,
        new: &NewPromptOperation,
        at: DateTime<Utc>,
    ) -> Result<bool, StoreError>;

    /// The person's operation stored as `id`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`]
    /// for a row it cannot read, so no caller writes over it.
    async fn user_operation(&self, id: &str) -> Result<Option<StoredOperation>, StoreError>;

    /// Every person's operation, by `created_at`, then id. One whose row
    /// cannot be read is left out and warned about by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn user_operations(&self) -> Result<Vec<StoredOperation>, StoreError>;

    /// How many operations are stored, readable or not.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn user_operation_count(&self) -> Result<usize, StoreError>;

    /// Removes a person's operation, readable or not; false when there is no
    /// row of that id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn delete_user_operation(&self, id: &str) -> Result<bool, StoreError>;

    /// Sets the operation monitor `monitor_id` runs when it alerts, and its
    /// run cap, replacing what was there.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`] if
    /// the cap cannot be written as JSON.
    async fn set_follow_up(
        &self,
        monitor_id: &str,
        on_alert: &OnAlert,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// Takes the follow-up off monitor `monitor_id`; false when it had none.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn remove_follow_up(&self, monitor_id: &str) -> Result<bool, StoreError>;

    /// The follow-up of monitor `monitor_id`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`]
    /// for a row it cannot read.
    async fn follow_up(&self, monitor_id: &str) -> Result<Option<OnAlert>, StoreError>;

    /// Every monitor's follow-up, by monitor id. One whose row cannot be read
    /// is left out and warned about by its monitor's id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn follow_ups(&self) -> Result<Vec<(String, OnAlert)>, StoreError>;

    /// How many monitors run `operation_id`, readable rows or not: a
    /// person's (a row in `monitors`), and a plugin's in `declared`, the
    /// monitors the plugins' manifests declare. The follow-up of a plugin's
    /// monitor no longer declared counts for nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure. A list of strings is
    /// always written as JSON; were `declared` ever not, the failure is
    /// [`StoreError::Corrupt`] with a sentence of its own, an internal error
    /// that names no stored row.
    async fn monitors_running(
        &self,
        operation_id: &str,
        declared: &[String],
    ) -> Result<u64, StoreError>;

    /// Writes `call` and up to 2,000 of `records`, in one transaction. With
    /// `automatic`, false (and nothing written) when an automatic call of the
    /// same alert is there already. `automatic` is what the row records,
    /// whatever `call.started_by` says.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure (a call with this id is
    /// stored already, for one).
    async fn insert_call(
        &self,
        call: &OperationCall,
        records: &[RecordRef],
        automatic: bool,
    ) -> Result<bool, StoreError>;

    /// Writes `call`'s state, agent, intent, counts, reason and `updated_at`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn update_call(&self, call: &OperationCall) -> Result<(), StoreError>;

    /// [`Store::update_call`], and the call's records replaced by up to
    /// 2,000 of `records`, in one transaction: a call composed again for
    /// another place.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn update_call_with_records(
        &self,
        call: &OperationCall,
        records: &[RecordRef],
    ) -> Result<(), StoreError>;

    /// Writes up to 2,000 of `records` for call `id` when it has none yet: an
    /// automatic dataset call's, claimed before its run gathered them. A call
    /// that has records keeps them.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure (no call of this id, for
    /// one).
    async fn set_call_records(
        &self,
        id: OperationCallId,
        records: &[RecordRef],
    ) -> Result<(), StoreError>;

    /// The call `id`, with the first 20 of its records.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`]
    /// for a row it cannot read.
    async fn call(&self, id: OperationCallId) -> Result<Option<OperationCall>, StoreError>;

    /// The calls `q` asks for, newest first (`created_at DESC, rowid DESC`:
    /// calls made at one instant list the last written first), `limit` held
    /// to 1 to 200 (50 with none). A row that cannot be read is left out and
    /// warned about by its id.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn calls(&self, q: &OperationCallsQuery) -> Result<Vec<OperationCall>, StoreError>;

    /// Automatic calls claimed at or after `since` (a call with no claim
    /// time, by when it was made) that are neither `not_run` nor `waiting`:
    /// of `monitor_id`, or of every monitor for `None`. Calls still
    /// `starting` and calls that `failed` count.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn automatic_runs_since(
        &self,
        monitor_id: Option<&str>,
        since: DateTime<Utc>,
    ) -> Result<u32, StoreError>;

    /// Whether an automatic call of `operation_id` claimed (else made) at or
    /// after `since`, not `not_run` (a `waiting` one counts), handed over `record` (through
    /// `operation_call_records_item`), leaving out the call `except`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn automatic_run_on_record(
        &self,
        operation_id: &str,
        record: &RecordRef,
        since: DateTime<Utc>,
        except: Option<OperationCallId>,
    ) -> Result<bool, StoreError>;

    /// The automatic calls `waiting` for a slot, oldest first, with their
    /// records. A row that cannot be read is left out and warned about.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn waiting_calls(&self) -> Result<Vec<OperationCall>, StoreError>;

    /// Whether any automatic call is `waiting` for a slot.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn any_call_waiting(&self) -> Result<bool, StoreError>;

    /// Writes `call` (its state, reason and times, as [`Self::update_call`])
    /// only while the stored row is still `waiting`, with `claimed_at` when
    /// it starts; true when it was written.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn update_waiting_call(
        &self,
        call: &OperationCall,
        claimed_at: Option<DateTime<Utc>>,
    ) -> Result<bool, StoreError>;

    /// What automatic calls hold now: those still `starting`, by outcome; the
    /// open agents of the `started` `chat` ones; the intents of the `started`
    /// `intent` ones made at or after `since`. One read transaction, so a
    /// call that moves from `starting` to `started` meanwhile is counted
    /// once, never in neither.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn automatic_in_flight(
        &self,
        since: DateTime<Utc>,
    ) -> Result<AutomaticInFlight, StoreError>;

    /// The agents (open ones) and intents of the calls made on `record`,
    /// newest first, at most `limit` of each.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn calls_on_record(
        &self,
        record: &RecordRef,
        limit: u32,
    ) -> Result<(Vec<AgentId>, Vec<IntentId>), StoreError>;

    /// Every call still `starting`, by what its row names, in one
    /// transaction, updated at `at`: an `intent` call that names no intent
    /// first names the newest intent whose stored origin names the call (an
    /// origin that is not JSON names none); then one whose agent's message
    /// was recorded (a `user` message of that agent), or that names its
    /// intent, becomes `started`; every other becomes `failed`, with
    /// `intent_reason` for an `intent` call and `agent_reason` for a `chat`
    /// one. No call is left `starting`. Then lists the open agents of every
    /// call `failed` with `agent_reason`, at this start or an earlier one
    /// (whose close failed or was cut short), but for an agent with a `user`
    /// message since: a person uses it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn settle_starting_calls(
        &self,
        agent_reason: &str,
        intent_reason: &str,
        at: DateTime<Utc>,
    ) -> Result<SettledCalls, StoreError>;

    /// The newest intent whose stored origin names the call `call` (an
    /// origin that is not JSON names none), as a start's settling finds it.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`] for
    /// an id it cannot read.
    async fn intent_of_call(&self, call: OperationCallId) -> Result<Option<IntentId>, StoreError>;

    /// Removes the calls made before `before` whose agent is closed or that
    /// have none, with their records, never one still `starting`; how many.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure.
    async fn purge_operation_calls(&self, before: DateTime<Utc>) -> Result<u64, StoreError>;

    /// The ids of the calls whose agent is closed or that have none and are
    /// not `starting`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`] for
    /// an id it cannot read.
    async fn finished_call_ids(&self) -> Result<Vec<OperationCallId>, StoreError>;

    /// The repository of this daemon's newest agent (closed ones included)
    /// whose repository is still added.
    ///
    /// # Errors
    ///
    /// [`StoreError::Sqlx`] on a database failure, [`StoreError::Corrupt`] for
    /// an id it cannot read.
    async fn last_used_repo(&self) -> Result<Option<RepoId>, StoreError>;
}

#[async_trait]
impl OperationRows for Store {
    fn warn_unreadable_follow_up(&self, id: &str) {
        if self
            .unreadable_operations()
            .first_sight(&format!("follow-up:{id}"), MAX_WARNED_ROWS)
        {
            tracing::warn!(monitor = %id, "a stored follow-up of a monitor cannot be read, so it is left out");
        }
    }

    fn first_left_out_follow_up(&self, id: &str) -> bool {
        self.unreadable_operations()
            .first_sight(&format!("left-out:{id}"), MAX_WARNED_ROWS)
    }

    async fn insert_user_operation(
        &self,
        id: &str,
        new: &NewPromptOperation,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let spec_json = serde_json::to_string(new).map_err(|_| unreadable_operation())?;
        sqlx::query(
            "INSERT INTO prompt_operations (id, spec_json, created_at, updated_at) \
             VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(spec_json)
        .bind(ts(at))
        .bind(ts(at))
        .execute(self.writer())
        .await?;
        Ok(())
    }

    async fn update_user_operation(
        &self,
        id: &str,
        new: &NewPromptOperation,
        at: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let spec_json = serde_json::to_string(new).map_err(|_| unreadable_operation())?;
        let done =
            sqlx::query("UPDATE prompt_operations SET spec_json = ?, updated_at = ? WHERE id = ?")
                .bind(spec_json)
                .bind(ts(at))
                .bind(id)
                .execute(self.writer())
                .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn user_operation(&self, id: &str) -> Result<Option<StoredOperation>, StoreError> {
        let row = sqlx::query(
            "SELECT id, spec_json, created_at, updated_at FROM prompt_operations WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.reader())
        .await?;
        row.map(|r| operation_of(&r).ok_or_else(unreadable_operation))
            .transpose()
    }

    async fn user_operations(&self) -> Result<Vec<StoredOperation>, StoreError> {
        let rows = sqlx::query(
            "SELECT id, spec_json, created_at, updated_at FROM prompt_operations \
             ORDER BY created_at, id",
        )
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let operation = operation_of(row);
                if operation.is_none() {
                    warn_unreadable_operation(
                        self,
                        &row.try_get::<String, _>("id").unwrap_or_default(),
                    );
                }
                operation
            })
            .collect())
    }

    async fn user_operation_count(&self) -> Result<usize, StoreError> {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prompt_operations")
            .fetch_one(self.reader())
            .await?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    async fn delete_user_operation(&self, id: &str) -> Result<bool, StoreError> {
        let done = sqlx::query("DELETE FROM prompt_operations WHERE id = ?")
            .bind(id)
            .execute(self.writer())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn set_follow_up(
        &self,
        monitor_id: &str,
        on_alert: &OnAlert,
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let run_cap_json =
            serde_json::to_string(&on_alert.run_cap).map_err(|_| unreadable_follow_up())?;
        sqlx::query(
            "INSERT INTO monitor_follow_ups (monitor_id, operation_id, run_cap_json, updated_at) \
             VALUES (?, ?, ?, ?) ON CONFLICT(monitor_id) DO UPDATE SET \
             operation_id = excluded.operation_id, run_cap_json = excluded.run_cap_json, \
             updated_at = excluded.updated_at",
        )
        .bind(monitor_id)
        .bind(&on_alert.operation_id)
        .bind(run_cap_json)
        .bind(ts(at))
        .execute(self.writer())
        .await?;
        Ok(())
    }

    async fn remove_follow_up(&self, monitor_id: &str) -> Result<bool, StoreError> {
        let done = sqlx::query("DELETE FROM monitor_follow_ups WHERE monitor_id = ?")
            .bind(monitor_id)
            .execute(self.writer())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn follow_up(&self, monitor_id: &str) -> Result<Option<OnAlert>, StoreError> {
        let row = sqlx::query(
            "SELECT monitor_id, operation_id, run_cap_json FROM monitor_follow_ups \
             WHERE monitor_id = ?",
        )
        .bind(monitor_id)
        .fetch_optional(self.reader())
        .await?;
        row.map(|r| {
            follow_up_of(&r)
                .map(|(_, on_alert)| on_alert)
                .ok_or_else(unreadable_follow_up)
        })
        .transpose()
    }

    async fn follow_ups(&self) -> Result<Vec<(String, OnAlert)>, StoreError> {
        let rows = sqlx::query(
            "SELECT monitor_id, operation_id, run_cap_json FROM monitor_follow_ups \
             ORDER BY monitor_id",
        )
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let follow_up = follow_up_of(row);
                if follow_up.is_none() {
                    self.warn_unreadable_follow_up(
                        &row.try_get::<String, _>("monitor_id").unwrap_or_default(),
                    );
                }
                follow_up
            })
            .collect())
    }

    async fn monitors_running(
        &self,
        operation_id: &str,
        declared: &[String],
    ) -> Result<u64, StoreError> {
        let declared = serde_json::to_string(declared)
            .map_err(|_| StoreError::Corrupt(DECLARED_NOT_WRITTEN.into()))?;
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM monitor_follow_ups f WHERE f.operation_id = ? \
             AND (f.monitor_id IN (SELECT id FROM monitors) \
              OR f.monitor_id IN (SELECT value FROM json_each(?)))",
        )
        .bind(operation_id)
        .bind(declared)
        .fetch_one(self.reader())
        .await?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    async fn insert_call(
        &self,
        call: &OperationCall,
        records: &[RecordRef],
        automatic: bool,
    ) -> Result<bool, StoreError> {
        let (started_by, alert_id, monitor_id) = match &call.started_by {
            CallStarter::Person => ("person", None, None),
            CallStarter::Alert {
                alert_id,
                monitor_id,
                ..
            } => (
                "alert",
                Some(alert_id.to_string()),
                Some(monitor_id.as_str()),
            ),
        };
        macro_rules! insert_call_sql {
            ($tail:literal) => {
                concat!(
                    "INSERT INTO operation_calls (id, operation_id, label, started_by, \
                     alert_id, monitor_id, automatic, state, outcome, agent_id, intent_id, \
                     record_count, left_out, reason, created_at, updated_at, claimed_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    $tail
                )
            };
        }
        // An automatic call of an alert that has one is no error, only no call;
        // naming the index keeps a call id used twice an error.
        let sql = if automatic {
            insert_call_sql!(" ON CONFLICT (alert_id) WHERE automatic = 1 DO NOTHING")
        } else {
            insert_call_sql!("")
        };
        let mut tx = self.begin_write().await?;
        let done = sqlx::query(sql)
            .bind(call.id.to_string())
            .bind(&call.operation_id)
            .bind(&call.label)
            .bind(started_by)
            .bind(alert_id)
            .bind(monitor_id)
            .bind(i64::from(automatic))
            .bind(enum_to_str(&call.state)?)
            .bind(enum_to_str(&call.outcome)?)
            .bind(call.agent_id.map(|id| id.to_string()))
            .bind(call.intent_id.map(|id| id.to_string()))
            .bind(stored_count(call.record_count))
            .bind(stored_count(call.left_out))
            .bind(call.reason.as_deref())
            .bind(ts(call.created_at))
            .bind(ts(call.updated_at))
            // A call written `starting` is claimed as it is written; one
            // waiting is claimed when it starts, and one not run never is.
            .bind((call.state == CallState::Starting).then(|| ts(call.created_at)))
            .execute(&mut *tx)
            .await?;
        if done.rows_affected() == 0 {
            return Ok(false);
        }
        write_records(&mut tx, call.id, records).await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn update_call(&self, call: &OperationCall) -> Result<(), StoreError> {
        write_call(self.writer(), call).await
    }

    async fn update_call_with_records(
        &self,
        call: &OperationCall,
        records: &[RecordRef],
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        write_call(&mut *tx, call).await?;
        sqlx::query("DELETE FROM operation_call_records WHERE call_id = ?")
            .bind(call.id.to_string())
            .execute(&mut *tx)
            .await?;
        write_records(&mut tx, call.id, records).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn set_call_records(
        &self,
        id: OperationCallId,
        records: &[RecordRef],
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        let held: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM operation_call_records WHERE call_id = ?")
                .bind(id.to_string())
                .fetch_one(&mut *tx)
                .await?;
        if held > 0 {
            return Ok(());
        }
        write_records(&mut tx, id, records).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn call(&self, id: OperationCallId) -> Result<Option<OperationCall>, StoreError> {
        let row = sqlx::query(select_call!("WHERE id = ?"))
            .bind(id.to_string())
            .fetch_optional(self.reader())
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let mut call = call_of(&row).ok_or_else(unreadable_call)?;
        call.records = shown_records(self, id).await?;
        Ok(Some(call))
    }

    async fn calls(&self, q: &OperationCallsQuery) -> Result<Vec<OperationCall>, StoreError> {
        let limit = q
            .limit
            .unwrap_or(DEFAULT_CALLS_LISTED)
            .clamp(1, MAX_CALLS_LISTED);
        let rows = sqlx::query(select_call!(
            "WHERE (?1 IS NULL OR agent_id = ?1) AND (?2 IS NULL OR alert_id = ?2) \
             AND (?3 IS NULL OR monitor_id = ?3) ORDER BY created_at DESC, rowid DESC LIMIT ?4"
        ))
        .bind(q.agent.map(|id| id.to_string()))
        .bind(q.alert.map(|id| id.to_string()))
        .bind(q.monitor.as_deref())
        .bind(i64::from(limit))
        .fetch_all(self.reader())
        .await?;
        let mut calls = Vec::with_capacity(rows.len());
        for row in &rows {
            match call_of(row) {
                Some(mut call) => {
                    call.records = shown_records(self, call.id).await?;
                    calls.push(call);
                }
                None => {
                    warn_unreadable_call(self, &row.try_get::<String, _>("id").unwrap_or_default());
                }
            }
        }
        Ok(calls)
    }

    async fn automatic_runs_since(
        &self,
        monitor_id: Option<&str>,
        since: DateTime<Utc>,
    ) -> Result<u32, StoreError> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM operation_calls WHERE automatic = 1 \
             AND state NOT IN ('not_run', 'waiting') \
             AND COALESCE(claimed_at, created_at) >= ?1 AND (?2 IS NULL OR monitor_id = ?2)",
        )
        .bind(ts(since))
        .bind(monitor_id)
        .fetch_one(self.reader())
        .await?;
        Ok(count_of(n))
    }

    async fn automatic_run_on_record(
        &self,
        operation_id: &str,
        record: &RecordRef,
        since: DateTime<Utc>,
        except: Option<OperationCallId>,
    ) -> Result<bool, StoreError> {
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM operation_call_records r \
             JOIN operation_calls c ON c.id = r.call_id \
             WHERE r.plugin_id = ? AND r.resource = ? AND r.item_id = ? \
             AND c.automatic = 1 AND c.operation_id = ? AND c.state <> 'not_run' \
             AND COALESCE(c.claimed_at, c.created_at) >= ? AND (? IS NULL OR c.id <> ?))",
        )
        .bind(&record.plugin_id)
        .bind(&record.resource)
        .bind(&record.id)
        .bind(operation_id)
        .bind(ts(since))
        .bind(except.map(|id| id.to_string()))
        .bind(except.map(|id| id.to_string()))
        .fetch_one(self.reader())
        .await?;
        Ok(found)
    }

    async fn waiting_calls(&self) -> Result<Vec<OperationCall>, StoreError> {
        let rows = sqlx::query(select_call!(
            "WHERE automatic = 1 AND state = 'waiting' ORDER BY created_at, rowid"
        ))
        .fetch_all(self.reader())
        .await?;
        let mut calls = Vec::with_capacity(rows.len());
        for row in &rows {
            match call_of(row) {
                Some(mut call) => {
                    call.records = shown_records(self, call.id).await?;
                    calls.push(call);
                }
                None => {
                    warn_unreadable_call(self, &row.try_get::<String, _>("id").unwrap_or_default());
                }
            }
        }
        Ok(calls)
    }

    async fn any_call_waiting(&self) -> Result<bool, StoreError> {
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM operation_calls \
             WHERE automatic = 1 AND state = 'waiting')",
        )
        .fetch_one(self.reader())
        .await?;
        Ok(found)
    }

    async fn update_waiting_call(
        &self,
        call: &OperationCall,
        claimed_at: Option<DateTime<Utc>>,
    ) -> Result<bool, StoreError> {
        let done = sqlx::query(
            "UPDATE operation_calls SET state = ?, agent_id = ?, intent_id = ?, \
             record_count = ?, left_out = ?, reason = ?, updated_at = ?, \
             claimed_at = COALESCE(?, claimed_at) WHERE id = ? AND state = ?",
        )
        .bind(enum_to_str(&call.state)?)
        .bind(call.agent_id.map(|id| id.to_string()))
        .bind(call.intent_id.map(|id| id.to_string()))
        .bind(stored_count(call.record_count))
        .bind(stored_count(call.left_out))
        .bind(call.reason.as_deref())
        .bind(ts(call.updated_at))
        .bind(claimed_at.map(ts))
        .bind(call.id.to_string())
        .bind(enum_to_str(&CallState::Waiting)?)
        .execute(self.writer())
        .await?;
        Ok(done.rows_affected() == 1)
    }

    async fn automatic_in_flight(
        &self,
        since: DateTime<Utc>,
    ) -> Result<AutomaticInFlight, StoreError> {
        let mut tx = self.reader().begin().await?;
        let starting: Vec<(String, i64)> = sqlx::query_as(
            "SELECT outcome, COUNT(*) FROM operation_calls \
             WHERE state = 'starting' AND automatic = 1 GROUP BY outcome",
        )
        .fetch_all(&mut *tx)
        .await?;
        let agents: Vec<(String, String)> = sqlx::query_as(
            "SELECT c.id, c.agent_id FROM operation_calls c JOIN agents a ON a.id = c.agent_id \
             WHERE c.state = 'started' AND c.automatic = 1 AND c.outcome = 'chat' \
             AND a.closed_at IS NULL ORDER BY c.created_at, c.rowid",
        )
        .fetch_all(&mut *tx)
        .await?;
        let intents: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, intent_id FROM operation_calls \
             WHERE state = 'started' AND automatic = 1 AND outcome = 'intent' \
             AND intent_id IS NOT NULL AND COALESCE(claimed_at, created_at) >= ? \
             ORDER BY created_at, rowid",
        )
        .bind(ts(since))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let starting_of = |outcome: OperationOutcome| {
            let word = enum_to_str(&outcome).unwrap_or_default();
            starting
                .iter()
                .find(|(o, _)| *o == word)
                .map_or(0, |(_, n)| count_of(*n))
        };
        let (chat_agents, unread_chat) = readable_ids(self, &agents);
        let (intents, unread_intent) = readable_ids(self, &intents);
        Ok(AutomaticInFlight {
            starting_chat: starting_of(OperationOutcome::Chat).saturating_add(unread_chat),
            starting_intent: starting_of(OperationOutcome::Intent).saturating_add(unread_intent),
            chat_agents,
            intents,
        })
    }

    async fn calls_on_record(
        &self,
        record: &RecordRef,
        limit: u32,
    ) -> Result<(Vec<AgentId>, Vec<IntentId>), StoreError> {
        let agents: Vec<String> = sqlx::query_scalar(
            "SELECT c.agent_id FROM operation_call_records r \
             JOIN operation_calls c ON c.id = r.call_id JOIN agents a ON a.id = c.agent_id \
             WHERE r.plugin_id = ? AND r.resource = ? AND r.item_id = ? AND a.closed_at IS NULL \
             GROUP BY c.agent_id ORDER BY MAX(c.created_at) DESC, MAX(c.rowid) DESC LIMIT ?",
        )
        .bind(&record.plugin_id)
        .bind(&record.resource)
        .bind(&record.id)
        .bind(i64::from(limit))
        .fetch_all(self.reader())
        .await?;
        let intents: Vec<String> = sqlx::query_scalar(
            "SELECT c.intent_id FROM operation_call_records r \
             JOIN operation_calls c ON c.id = r.call_id \
             WHERE r.plugin_id = ? AND r.resource = ? AND r.item_id = ? \
             AND c.intent_id IS NOT NULL \
             GROUP BY c.intent_id ORDER BY MAX(c.created_at) DESC, MAX(c.rowid) DESC LIMIT ?",
        )
        .bind(&record.plugin_id)
        .bind(&record.resource)
        .bind(&record.id)
        .bind(i64::from(limit))
        .fetch_all(self.reader())
        .await?;
        Ok((
            agents.iter().filter_map(|id| id.parse().ok()).collect(),
            intents.iter().filter_map(|id| id.parse().ok()).collect(),
        ))
    }

    async fn settle_starting_calls(
        &self,
        agent_reason: &str,
        intent_reason: &str,
        at: DateTime<Utc>,
    ) -> Result<SettledCalls, StoreError> {
        let at = ts(at);
        let mut tx = self.begin_write().await?;
        // The intent is made before its call is written `started`: a stop
        // between the two leaves an intent whose call names none.
        sqlx::query(concat!(
            "UPDATE operation_calls SET intent_id = (",
            newest_intent_naming!("operation_calls.id"),
            ") WHERE state = 'starting' AND outcome = 'intent' AND intent_id IS NULL"
        ))
        .execute(&mut *tx)
        .await?;
        let started = sqlx::query(
            "UPDATE operation_calls SET state = 'started', reason = NULL, updated_at = ? \
             WHERE state = 'starting' AND (intent_id IS NOT NULL OR EXISTS \
             (SELECT 1 FROM messages m \
              WHERE m.agent_id = operation_calls.agent_id AND m.role = 'user'))",
        )
        .bind(&at)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let failed = sqlx::query(
            "UPDATE operation_calls SET state = 'failed', \
             reason = CASE outcome WHEN 'intent' THEN ? ELSE ? END, updated_at = ? \
             WHERE state = 'starting'",
        )
        .bind(intent_reason)
        .bind(agent_reason)
        .bind(&at)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let unsent: Vec<String> = sqlx::query_scalar(
            "SELECT c.agent_id FROM operation_calls c JOIN agents a ON a.id = c.agent_id \
             WHERE c.state = 'failed' AND c.reason = ? AND a.closed_at IS NULL \
             AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.agent_id = c.agent_id AND m.role = 'user') \
             ORDER BY c.created_at, c.id",
        )
        .bind(agent_reason)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(SettledCalls {
            started,
            failed,
            unsent: unsent.iter().filter_map(|id| id.parse().ok()).collect(),
        })
    }

    async fn intent_of_call(&self, call: OperationCallId) -> Result<Option<IntentId>, StoreError> {
        let found: Option<String> = sqlx::query_scalar(newest_intent_naming!("?"))
            .bind(call.to_string())
            .fetch_optional(self.reader())
            .await?;
        found.as_deref().map(parse_id).transpose()
    }

    async fn purge_operation_calls(&self, before: DateTime<Utc>) -> Result<u64, StoreError> {
        let done = sqlx::query(
            "DELETE FROM operation_calls WHERE created_at < ? AND state <> 'starting' \
             AND NOT EXISTS \
             (SELECT 1 FROM agents a WHERE a.id = operation_calls.agent_id AND a.closed_at IS NULL)",
        )
        .bind(ts(before))
        .execute(self.writer())
        .await?;
        Ok(done.rows_affected())
    }

    async fn finished_call_ids(&self) -> Result<Vec<OperationCallId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT c.id FROM operation_calls c WHERE c.state <> 'starting' AND NOT EXISTS \
             (SELECT 1 FROM agents a WHERE a.id = c.agent_id AND a.closed_at IS NULL) \
             ORDER BY c.created_at, c.rowid",
        )
        .fetch_all(self.reader())
        .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    async fn last_used_repo(&self) -> Result<Option<RepoId>, StoreError> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT a.repo_id FROM agents a JOIN repos r ON r.id = a.repo_id \
             ORDER BY a.created_at DESC, a.rowid DESC LIMIT 1",
        )
        .fetch_optional(self.reader())
        .await?;
        id.as_deref().map(parse_id).transpose()
    }
}

/// Warns that the stored operation `id` cannot be read and is left out,
/// naming it by its id only, once while the store is open.
fn warn_unreadable_operation(store: &Store, id: &str) {
    if store
        .unreadable_operations()
        .first_sight(&format!("operation:{id}"), MAX_WARNED_ROWS)
    {
        tracing::warn!(operation = %id, "a stored prompt-based operation cannot be read, so it is left out");
    }
}

/// Warns that the call `id` cannot be read and is left out, by its id
/// only, once while the store is open.
fn warn_unreadable_call(store: &Store, id: &str) {
    if store
        .unreadable_operations()
        .first_sight(&format!("call:{id}"), MAX_WARNED_ROWS)
    {
        tracing::warn!(call = %id, "a stored operation call cannot be read, so it is left out");
    }
}

/// The first [`MAX_CALL_RECORDS_SHOWN`] records of call `id`.
async fn shown_records(store: &Store, id: OperationCallId) -> Result<Vec<RecordRef>, StoreError> {
    let rows = sqlx::query(
        "SELECT plugin_id, resource, item_id FROM operation_call_records \
         WHERE call_id = ? ORDER BY ord LIMIT ?",
    )
    .bind(id.to_string())
    .bind(i64::try_from(MAX_CALL_RECORDS_SHOWN).unwrap_or(20))
    .fetch_all(store.reader())
    .await?;
    rows.iter()
        .map(|row| {
            Ok(RecordRef {
                plugin_id: row.try_get("plugin_id")?,
                resource: row.try_get("resource")?,
                id: row.try_get("item_id")?,
            })
        })
        .collect()
}

/// The ids of `(call id, id)` pairs that read, and how many did not. A call
/// whose id cannot be read still holds a place, so a caller counts it as
/// one that has not started; it is warned about by the call's id, once.
fn readable_ids<T: FromStr>(store: &Store, pairs: &[(String, String)]) -> (Vec<T>, u32) {
    let mut ids = Vec::with_capacity(pairs.len());
    let mut unread: u32 = 0;
    for (call_id, id) in pairs {
        match id.parse() {
            Ok(id) => ids.push(id),
            Err(_) => {
                unread = unread.saturating_add(1);
                if store
                    .unreadable_operations()
                    .first_sight(&format!("in-flight:{call_id}"), MAX_WARNED_ROWS)
                {
                    tracing::warn!(call = %call_id, "the agent or intent of an automatic call cannot be read, so it counts as still starting");
                }
            }
        }
    }
    (ids, unread)
}
