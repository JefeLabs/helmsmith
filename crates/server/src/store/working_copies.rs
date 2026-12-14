//! The working copies of a unit of work (an intent or a session), the
//! sessions, and an intent's unit branch.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use smithagents_core::ids::{IntentId, RepoId, WorkSessionId, WorkingCopyId};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

use super::{corrupt, opt_ts, parse_id, parse_ts, ts, Store, StoreError};

/// A unit of work: an intent, or a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitKey {
    Intent(IntentId),
    Session(WorkSessionId),
}

impl UnitKey {
    /// `intent-<id>` or `session-<id>`, the id with hyphens: the unit's folder name.
    #[must_use]
    pub fn folder_name(&self) -> String {
        match self {
            UnitKey::Intent(id) => format!("intent-{id}"),
            UnitKey::Session(id) => format!("session-{id}"),
        }
    }

    /// The unit's `intent_id` and `work_session_id` columns in a row of
    /// `working_copies`: its id in its own column, null in the other.
    fn columns(self) -> (Option<String>, Option<String>) {
        match self {
            UnitKey::Intent(id) => (Some(id.to_string()), None),
            UnitKey::Session(id) => (None, Some(id.to_string())),
        }
    }

    /// The unit's id, as its own column of `working_copies` holds it.
    fn id(self) -> String {
        match self {
            UnitKey::Intent(id) => id.to_string(),
            UnitKey::Session(id) => id.to_string(),
        }
    }
}

/// A copy to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCopy {
    pub id: WorkingCopyId,
    pub repo_id: RepoId,
    /// Its folder's name in the unit's `worktree/` folder.
    pub name: String,
    pub path: PathBuf,
    pub branch: String,
    /// The branch its changes are counted against.
    pub base: String,
    /// Its entry in the repository's git folder, read when it was made.
    pub git_entry: Option<String>,
    /// Its place in the unit's set.
    pub ord: i64,
}

/// A stored copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyRow {
    pub id: WorkingCopyId,
    pub unit: UnitKey,
    pub repo_id: RepoId,
    /// Its folder's name in the unit's `worktree/` folder.
    pub name: String,
    /// Its folder as made; `None` for a copy inside a sandbox.
    pub path: Option<PathBuf>,
    pub branch: String,
    /// The branch its changes are counted against.
    pub base: String,
    pub created_at: DateTime<Utc>,
    /// The end of the last turn run in its unit.
    pub last_used_at: DateTime<Utc>,
    /// Its entry in the repository's git folder, read when it was made.
    pub git_entry: Option<String>,
    /// Its place in the unit's set.
    pub ord: i64,
    /// When its folder was removed, or found gone; `None` while it is live.
    pub removed_at: Option<DateTime<Utc>>,
}

/// The columns a copy is read from.
macro_rules! copy_columns {
    () => {
        "id, intent_id, work_session_id, repo_id, name, path, branch, base, ord, created_at, \
         last_used_at, git_entry, removed_at"
    };
}

/// Every row of one unit, `intent_id` and `work_session_id` bound in that
/// order as [`UnitKey::columns`] gives them, in the set's order.
macro_rules! unit_rows {
    () => {
        concat!(
            "SELECT ",
            copy_columns!(),
            " FROM working_copies WHERE intent_id IS ? AND work_session_id IS ?",
            " ORDER BY ord, created_at, id"
        )
    };
}

/// The live rows of one unit in the set's order, its id bound to `$column`
/// (`intent_id` or `work_session_id`): a comparison with `=` lets SQLite
/// answer from that column's index of live copies, where `IS` would read the
/// whole table. The table's check keeps the other column null.
macro_rules! live_rows {
    ($column:literal) => {
        concat!(
            "SELECT ",
            copy_columns!(),
            " FROM working_copies WHERE ",
            $column,
            " = ? AND removed_at IS NULL ORDER BY ord, created_at, id"
        )
    };
}

fn unit_from_row(r: &SqliteRow) -> Result<UnitKey, StoreError> {
    let intent: Option<&str> = r.try_get("intent_id")?;
    let session: Option<&str> = r.try_get("work_session_id")?;
    match (intent, session) {
        (Some(id), None) => Ok(UnitKey::Intent(parse_id(id)?)),
        (None, Some(id)) => Ok(UnitKey::Session(parse_id(id)?)),
        _ => Err(corrupt("a working copy of no unit, or of two")),
    }
}

fn copy_from_row(r: &SqliteRow) -> Result<CopyRow, StoreError> {
    Ok(CopyRow {
        id: parse_id(r.try_get("id")?)?,
        unit: unit_from_row(r)?,
        repo_id: parse_id(r.try_get("repo_id")?)?,
        name: r.try_get("name")?,
        path: r.try_get::<Option<String>, _>("path")?.map(PathBuf::from),
        branch: r.try_get("branch")?,
        base: r.try_get("base")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
        last_used_at: parse_ts(r.try_get("last_used_at")?)?,
        git_entry: r.try_get("git_entry")?,
        ord: r.try_get("ord")?,
        removed_at: opt_ts(r, "removed_at")?,
    })
}

/// Stores `copies` in `unit` on `conn`, each made and last used at `at`; for
/// a session, its row first, made at `at` unless it is there already.
///
/// # Errors
///
/// Returns [`StoreError::Sqlx`] on failure: a unit, repository or intent
/// that does not exist, or a second live copy of a repository in the unit or
/// at a path, included.
pub(crate) async fn insert_copies_in(
    conn: &mut SqliteConnection,
    unit: UnitKey,
    copies: &[NewCopy],
    at: DateTime<Utc>,
) -> Result<(), StoreError> {
    let at = ts(at);
    if let UnitKey::Session(id) = unit {
        sqlx::query("INSERT OR IGNORE INTO work_sessions (id, created_at) VALUES (?, ?)")
            .bind(id.to_string())
            .bind(&at)
            .execute(&mut *conn)
            .await?;
    }
    let (intent_id, session_id) = unit.columns();
    for copy in copies {
        sqlx::query(
            "INSERT INTO working_copies (id, intent_id, work_session_id, repo_id, name, path, \
             branch, base, ord, created_at, last_used_at, git_entry) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(copy.id.to_string())
        .bind(intent_id.as_deref())
        .bind(session_id.as_deref())
        .bind(copy.repo_id.to_string())
        .bind(&copy.name)
        .bind(copy.path.to_string_lossy().into_owned())
        .bind(&copy.branch)
        .bind(&copy.base)
        .bind(copy.ord)
        .bind(&at)
        .bind(&at)
        .bind(copy.git_entry.as_deref())
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

impl Store {
    /// Stores `copies` in `unit`, each made and last used at `at`, in one
    /// transaction: all of them or none. A session's row is made with its
    /// first copies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure: a repository or intent that
    /// does not exist, or a second live copy of a repository in the unit or
    /// at a path, included.
    pub async fn insert_copies(
        &self,
        unit: UnitKey,
        copies: &[NewCopy],
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let mut tx = self.state.begin_write().await?;
        insert_copies_in(&mut tx, unit, copies, at).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The live copies of `unit` (not removed), in the set's order: by
    /// place, then by when each was made.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    pub async fn live_copies(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError> {
        let sql = match unit {
            UnitKey::Intent(_) => live_rows!("intent_id"),
            UnitKey::Session(_) => live_rows!("work_session_id"),
        };
        let rows = sqlx::query(sql)
            .bind(unit.id())
            .fetch_all(self.state.reader())
            .await?;
        rows.iter().map(copy_from_row).collect()
    }

    /// Every copy `unit` has had, the removed ones included, in the order of
    /// [`Self::live_copies`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    pub async fn copies_of_unit(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError> {
        let (intent_id, session_id) = unit.columns();
        let rows = sqlx::query(unit_rows!())
            .bind(intent_id)
            .bind(session_id)
            .fetch_all(self.state.reader())
            .await?;
        rows.iter().map(copy_from_row).collect()
    }

    /// Marks the copies `ids` removed at `at`. A copy marked already keeps
    /// its first time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn mark_copies_removed(
        &self,
        ids: &[WorkingCopyId],
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        if ids.is_empty() {
            return Ok(());
        }
        let at = ts(at);
        let mut tx = self.state.begin_write().await?;
        for id in ids {
            sqlx::query(
                "UPDATE working_copies SET removed_at = ? WHERE id = ? AND removed_at IS NULL",
            )
            .bind(&at)
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Sets the time every live copy of `unit` was last used to `at`, and
    /// answers how many it set.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn touch_copies(&self, unit: UnitKey, at: DateTime<Utc>) -> Result<u64, StoreError> {
        // Each kind's own column with `=`, so its index of live copies is
        // used, as in `live_rows!`.
        let sql = match unit {
            UnitKey::Intent(_) => {
                "UPDATE working_copies SET last_used_at = ? \
                 WHERE intent_id = ? AND removed_at IS NULL"
            }
            UnitKey::Session(_) => {
                "UPDATE working_copies SET last_used_at = ? \
                 WHERE work_session_id = ? AND removed_at IS NULL"
            }
        };
        let touched = sqlx::query(sql)
            .bind(ts(at))
            .bind(unit.id())
            .execute(self.state.writer())
            .await?
            .rows_affected();
        Ok(touched)
    }

    /// The branches of the live copies of `repo_id`, in any unit, each once.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn live_copy_branches(&self, repo_id: RepoId) -> Result<Vec<String>, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT DISTINCT branch FROM working_copies \
             WHERE repo_id = ? AND removed_at IS NULL ORDER BY branch",
        )
        .bind(repo_id.to_string())
        .fetch_all(self.state.reader())
        .await?)
    }

    /// The branch of intent `id`'s unit; `None` before it is fixed, or when
    /// there is no such intent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn intent_work_branch(&self, id: IntentId) -> Result<Option<String>, StoreError> {
        let stored: Option<Option<String>> =
            sqlx::query_scalar("SELECT work_branch FROM intents WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(self.state.reader())
                .await?;
        Ok(stored.flatten())
    }

    /// Fixes the branch of intent `id`'s unit to `branch` unless one is fixed
    /// already (the first writer's stays), and answers the unit's branch as
    /// stored after the first writer; `None` when there is no such intent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    pub async fn fix_intent_work_branch(
        &self,
        id: IntentId,
        branch: &str,
    ) -> Result<Option<String>, StoreError> {
        let mut tx = self.state.begin_write().await?;
        sqlx::query("UPDATE intents SET work_branch = ? WHERE id = ? AND work_branch IS NULL")
            .bind(branch)
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        let stored: Option<Option<String>> =
            sqlx::query_scalar("SELECT work_branch FROM intents WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(&mut *tx)
                .await?;
        tx.commit().await?;
        Ok(stored.flatten())
    }

    /// The session's `created_at`; `None` when there is no such session.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    pub async fn get_work_session(
        &self,
        id: WorkSessionId,
    ) -> Result<Option<DateTime<Utc>>, StoreError> {
        let created: Option<String> =
            sqlx::query_scalar("SELECT created_at FROM work_sessions WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(self.state.reader())
                .await?;
        created.as_deref().map(parse_ts).transpose()
    }
}
