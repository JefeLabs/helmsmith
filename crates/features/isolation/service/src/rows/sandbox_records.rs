//! The record a sandbox tool kept of each turn of a sandboxed agent.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::sandbox::{
    RecordState, RecordSummary, SandboxKind, SandboxRecord, SandboxRecordRow,
};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use helmsmith_kernel::store::{
    corrupt, enum_from_str, enum_to_str, parse_id, parse_ts, ts, Store, StoreError,
};

/// A record to store: the turn it is of, what it holds and how it is counted.
/// The entries are masked before they get here.
pub struct NewSandboxRecord<'a> {
    pub agent_id: AgentId,
    /// The message that started the turn.
    pub message_id: MessageId,
    pub provider: SandboxKind,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub state: RecordState,
    pub summary: &'a RecordSummary,
    pub entries: &'a [Value],
    /// Docker Sandboxes: the tool's running totals after the turn.
    pub totals: Option<&'a Value>,
}

/// The columns a listing reads: every one but the entries and the totals.
macro_rules! row_columns {
    () => {
        "id, message_id, provider, started_at, ended_at, state, summary_json"
    };
}

fn row_from(r: &SqliteRow) -> Result<SandboxRecordRow, StoreError> {
    Ok(SandboxRecordRow {
        id: r.try_get("id")?,
        message_id: parse_id(r.try_get("message_id")?)?,
        provider: enum_from_str(r.try_get("provider")?)?,
        started_at: parse_ts(r.try_get("started_at")?)?,
        ended_at: parse_ts(r.try_get("ended_at")?)?,
        state: enum_from_str(r.try_get("state")?)?,
        summary: serde_json::from_str(r.try_get("summary_json")?).map_err(corrupt)?,
    })
}

/// The store's records of sandboxed turns.
#[async_trait]
pub trait SandboxRecordRows {
    /// Stores `record` and answers its number, which is higher than every
    /// earlier record's.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] if a member cannot be written as JSON,
    /// or [`StoreError::Sqlx`] on failure (an agent that does not exist
    /// included).
    async fn insert_sandbox_record(&self, record: &NewSandboxRecord<'_>)
        -> Result<i64, StoreError>;

    /// The records of `agent` without their entries, newest first: those with
    /// a number below `before` when it is given, at most `limit`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn sandbox_records(
        &self,
        agent: AgentId,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<SandboxRecordRow>, StoreError>;

    /// One record of `agent`, whole; `None` for no such record, or one of
    /// another agent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn sandbox_record(
        &self,
        agent: AgentId,
        id: i64,
    ) -> Result<Option<SandboxRecord>, StoreError>;

    /// Deletes the records whose turn ended before `cutoff`, whether or not
    /// their agent is still open, and answers how many.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn prune_sandbox_records_before(&self, cutoff: DateTime<Utc>) -> Result<u64, StoreError>;
}

#[async_trait]
impl SandboxRecordRows for Store {
    async fn insert_sandbox_record(
        &self,
        record: &NewSandboxRecord<'_>,
    ) -> Result<i64, StoreError> {
        let totals = record
            .totals
            .map(serde_json::to_string)
            .transpose()
            .map_err(corrupt)?;
        let id = sqlx::query(
            "INSERT INTO sandbox_records (agent_id, message_id, provider, started_at, ended_at, \
             state, summary_json, entries_json, totals_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
             RETURNING id",
        )
        .bind(record.agent_id.to_string())
        .bind(record.message_id.to_string())
        .bind(enum_to_str(&record.provider)?)
        .bind(ts(record.started_at))
        .bind(ts(record.ended_at))
        .bind(enum_to_str(&record.state)?)
        .bind(serde_json::to_string(record.summary).map_err(corrupt)?)
        .bind(serde_json::to_string(record.entries).map_err(corrupt)?)
        .bind(totals)
        .fetch_one(self.writer())
        .await?
        .try_get("id")?;
        Ok(id)
    }

    async fn sandbox_records(
        &self,
        agent: AgentId,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<SandboxRecordRow>, StoreError> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            row_columns!(),
            " FROM sandbox_records WHERE agent_id = ? AND id < ? ORDER BY id DESC LIMIT ?"
        ))
        .bind(agent.to_string())
        .bind(before.unwrap_or(i64::MAX))
        .bind(i64::from(limit))
        .fetch_all(self.reader())
        .await?;
        rows.iter().map(row_from).collect()
    }

    async fn sandbox_record(
        &self,
        agent: AgentId,
        id: i64,
    ) -> Result<Option<SandboxRecord>, StoreError> {
        let row = sqlx::query(concat!(
            "SELECT ",
            row_columns!(),
            ", entries_json FROM sandbox_records WHERE agent_id = ? AND id = ?"
        ))
        .bind(agent.to_string())
        .bind(id)
        .fetch_optional(self.reader())
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let SandboxRecordRow {
            id,
            message_id,
            provider,
            started_at,
            ended_at,
            state,
            summary,
        } = row_from(&row)?;
        let entries = serde_json::from_str(row.try_get("entries_json")?).map_err(corrupt)?;
        Ok(Some(SandboxRecord {
            id,
            message_id,
            provider,
            started_at,
            ended_at,
            state,
            summary,
            entries,
        }))
    }

    async fn prune_sandbox_records_before(&self, cutoff: DateTime<Utc>) -> Result<u64, StoreError> {
        let done = sqlx::query("DELETE FROM sandbox_records WHERE ended_at < ?")
            .bind(ts(cutoff))
            .execute(self.writer())
            .await?;
        Ok(done.rows_affected())
    }
}
