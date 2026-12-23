//! The working copies of a unit of work (an intent or a session), the
//! sessions, and an intent's unit branch.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::{Agent, AgentCopy, Repo};
use helmsmith_protocol::ids::{IntentId, RepoId, WorkSessionId, WorkingCopyId};
use helmsmith_protocol::sandbox::SandboxKind;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};

use super::agents::insert_agent_in;
use helmsmith_kernel::paths::{repo_folder_name, UnitKey};
use helmsmith_kernel::store::{corrupt, opt_ts, parse_id, parse_ts, ts, Store, StoreError};
use helmsmith_repositories_service::base_branch_of;
use helmsmith_repositories_service::rows::repos::{repo_from_row, warn_unreadable_repo};

/// A copy to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCopy {
    pub id: WorkingCopyId,
    pub repo_id: RepoId,
    /// Its folder's name in the unit's `worktree/` folder.
    pub name: String,
    /// Its folder as made; `None` for a copy inside a sandbox, stored as null.
    pub path: Option<PathBuf>,
    pub branch: String,
    /// The branch its changes are counted against.
    pub base: String,
    /// Its entry in the repository's git folder, read when it was made.
    pub git_entry: Option<String>,
    /// Its place in the unit's set.
    pub ord: i64,
    /// It was checked out with nothing of its repository's run on it, because a sandboxed or
    /// container agent may have written its branch ([`git::Checkout::FromSandbox`]), or it
    /// was left by a start stopped partway and taken up where the next start would have
    /// checked it out so: its unit's copies are read guarded from then on
    /// ([`Store::unit_worked_in_sandbox_or_container`]).
    ///
    /// [`git::Checkout::FromSandbox`]: helmsmith_kernel::git::Checkout::FromSandbox
    pub from_sandbox: bool,
    /// The commit its branch was cut from, when this making cut it: what a reviewer's changes
    /// are counted from, which no agent can move.
    pub start_commit: Option<String>,
    /// The hash of the local settings the daemon copied into it, when it copied them
    /// ([`crate::copy_settings::settings_hash`]).
    pub settings_hash: Option<String>,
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
    /// Why its removal kept it, in a sentence; `None` when no removal did.
    pub kept: Option<String>,
    /// The commit its branch was cut from, when Helmsmith cut it.
    pub start_commit: Option<String>,
    /// The hash of the local settings the daemon copied into it; `None` when it copied none.
    pub settings_hash: Option<String>,
    /// A reviewer's or checker's copy as the daemon recorded it right after its checkout
    /// ([`helmsmith_kernel::git::record_baseline`]); `None` when none was recorded.
    pub review_baseline: Option<Vec<u8>>,
}

/// What `working_copies.kept_json` holds: the last refusal of a copy's
/// removal, by its code and its sentence.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    code: String,
    sentence: String,
}

/// The columns a copy is read from.
macro_rules! copy_columns {
    () => {
        "id, intent_id, work_session_id, repo_id, name, path, branch, base, ord, created_at, \
         last_used_at, git_entry, removed_at, kept_json, start_commit, settings_hash, \
         review_baseline"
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

/// The live rows of every unit of two JSON arrays of ids, intents' (`?1`)
/// and sessions' (`?2`), in the set's order: each kind's own column compared
/// with `IN`, so SQLite answers from that column's index of live copies as
/// in `live_rows!`, whatever the number of units.
const LIVE_ROWS_OF_UNITS: &str = concat!(
    "SELECT ",
    copy_columns!(),
    " FROM working_copies WHERE intent_id IN (SELECT value FROM json_each(?1))",
    " AND removed_at IS NULL UNION ALL SELECT ",
    copy_columns!(),
    " FROM working_copies WHERE work_session_id IN (SELECT value FROM json_each(?2))",
    " AND removed_at IS NULL ORDER BY ord, created_at, id"
);

/// Whether the repository `?1` is in use ([`Store::repo_in_use`]): its open
/// agents (their index of open agents by repository, `agents_repo_open`);
/// its live copies in the unit of an open agent with a set, read by walking
/// the open agents through that same index and looking up each one's unit
/// and the repository in that kind of unit's own index of copies
/// (`working_copies_intent`, `working_copies_session`), each kind compared
/// with `=` (a session's agent has no intent); and the intents not resolved
/// that name it (every intent read).
const REPO_IN_USE: &str = "SELECT \
     EXISTS (SELECT 1 FROM agents WHERE repo_id = ?1 AND closed_at IS NULL) \
     OR EXISTS (SELECT 1 FROM working_copies c JOIN agents a ON a.intent_id = c.intent_id \
         WHERE c.repo_id = ?1 AND c.removed_at IS NULL \
         AND a.closed_at IS NULL AND a.has_set = 1) \
     OR EXISTS (SELECT 1 FROM working_copies c \
         JOIN agents a ON a.work_session_id = c.work_session_id \
         WHERE c.repo_id = ?1 AND c.removed_at IS NULL \
         AND a.closed_at IS NULL AND a.has_set = 1 AND a.intent_id IS NULL) \
     OR EXISTS (SELECT 1 FROM intents i, json_each(i.more_repo_ids_json) j \
         WHERE i.resolved_at IS NULL AND j.value = ?1)";

/// The branches held in the repository `?1` ([`Store::held_branches`]):
/// every agent row's, open or closed, and every live copy's (the copies'
/// index by repository), each once.
const HELD_BRANCHES: &str = "SELECT branch FROM agents \
     WHERE repo_id = ?1 AND branch IS NOT NULL \
     UNION SELECT branch FROM working_copies WHERE repo_id = ?1 AND removed_at IS NULL \
     ORDER BY branch";

/// The unit of `agent`'s copies: its intent's, else its session's; `None`
/// for an agent with neither.
pub(crate) fn unit_of(agent: &Agent) -> Option<UnitKey> {
    match (agent.intent_id, agent.work_session_id) {
        (Some(intent), _) => Some(UnitKey::Intent(intent)),
        (None, Some(session)) => Some(UnitKey::Session(session)),
        (None, None) => None,
    }
}

/// `ids` as one JSON array, bound as one parameter and read with
/// `json_each`: never more parameters than SQLite takes.
fn json_ids(ids: &BTreeSet<String>) -> Result<String, StoreError> {
    serde_json::to_string(ids).map_err(corrupt)
}

/// What the one working copy of an agent with no set is built from.
#[derive(Default)]
struct RowSources {
    repos: HashMap<RepoId, Repo>,
    /// Each intent's own base branch; `None` when it has none.
    intent_bases: HashMap<IntentId, Option<String>>,
}

impl RowSources {
    /// The one copy of `agent`, which has no set: its repository's folder
    /// name, its branch, and its base (its intent's base branch, else the
    /// repository's default; none for a plain repository); `None` when its
    /// repository is not stored or cannot be read, since the copy needs that
    /// row's folder and source control. An intent that is not stored reads
    /// as none.
    fn copy_of(&self, agent: &Agent) -> Option<AgentCopy> {
        let repo = self.repos.get(&agent.repo_id)?;
        let intent_base = agent
            .intent_id
            .and_then(|id| self.intent_bases.get(&id))
            .and_then(Option::as_deref);
        Some(AgentCopy {
            repo_id: agent.repo_id,
            name: repo_folder_name(&repo.path),
            branch: agent.branch.clone(),
            base: (!repo.is_plain()).then(|| base_branch_of(intent_base, repo)),
        })
    }
}

/// Marks the copies `ids` removed at `at` on `conn`, which is in a
/// transaction. A copy marked already keeps its first time.
pub(crate) async fn mark_removed_in(
    conn: &mut SqliteConnection,
    ids: &[WorkingCopyId],
    at: DateTime<Utc>,
) -> Result<(), StoreError> {
    let at = ts(at);
    for id in ids {
        sqlx::query("UPDATE working_copies SET removed_at = ? WHERE id = ? AND removed_at IS NULL")
            .bind(&at)
            .bind(id.to_string())
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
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
        // A refusal this build cannot read says nothing: it is a note, never
        // a reason to fail the read of the copy.
        kept: r
            .try_get::<Option<String>, _>("kept_json")?
            .and_then(|json| serde_json::from_str::<Kept>(&json).ok())
            .map(|kept| kept.sentence),
        start_commit: r.try_get("start_commit")?,
        settings_hash: r.try_get("settings_hash")?,
        review_baseline: r.try_get("review_baseline")?,
    })
}

/// Records on `conn` the commit each copy's branch was cut from: `(id, commit)`.
///
/// # Errors
///
/// Returns [`StoreError::Sqlx`] on failure.
pub(crate) async fn set_start_commits_in(
    conn: &mut SqliteConnection,
    starts: &[(WorkingCopyId, String)],
) -> Result<(), StoreError> {
    for (id, commit) in starts {
        sqlx::query("UPDATE working_copies SET start_commit = ? WHERE id = ?")
            .bind(commit)
            .bind(id.to_string())
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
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
             branch, base, ord, created_at, last_used_at, git_entry, from_sandbox, start_commit, \
             settings_hash) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(copy.id.to_string())
        .bind(intent_id.as_deref())
        .bind(session_id.as_deref())
        .bind(copy.repo_id.to_string())
        .bind(&copy.name)
        .bind(
            copy.path
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
        )
        .bind(&copy.branch)
        .bind(&copy.base)
        .bind(copy.ord)
        .bind(&at)
        .bind(&at)
        .bind(copy.git_entry.as_deref())
        .bind(copy.from_sandbox)
        .bind(copy.start_commit.as_deref())
        .bind(copy.settings_hash.as_deref())
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The store's working copies, sessions and intents' unit branches.
#[async_trait]
pub trait WorkingCopyRows {
    /// Stores `copies` in `unit`, each made and last used at `at`, in one
    /// transaction: all of them or none. A session's row is made with its
    /// first copies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure: a repository or intent that
    /// does not exist, or a second live copy of a repository in the unit or
    /// at a path, included.
    async fn insert_copies(
        &self,
        unit: UnitKey,
        copies: &[NewCopy],
        at: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// The live copies of `unit` (not removed), in the set's order: by
    /// place, then by when each was made.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn live_copies(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError>;

    /// Keeps `baseline` as copy `id`'s review baseline (none: forgets it).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn set_review_baseline(
        &self,
        id: WorkingCopyId,
        baseline: Option<&[u8]>,
    ) -> Result<(), StoreError>;

    /// Every copy `unit` has had, the removed ones included, in the order of
    /// [`Self::live_copies`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn copies_of_unit(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError>;

    /// Marks the copies `ids` removed at `at`. A copy marked already keeps
    /// its first time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn mark_copies_removed(
        &self,
        ids: &[WorkingCopyId],
        at: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// Records why the removal of copy `id` kept it: `code` and the
    /// `sentence` a person reads.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn mark_copy_kept(
        &self,
        id: WorkingCopyId,
        code: &str,
        sentence: &str,
    ) -> Result<(), StoreError>;

    /// Sets the time every live copy of `unit` was last used to `at`, and
    /// answers how many it set.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn touch_copies(&self, unit: UnitKey, at: DateTime<Utc>) -> Result<u64, StoreError>;

    /// The branches of the live copies of `repo_id`, in any unit, each once.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn live_copy_branches(&self, repo_id: RepoId) -> Result<Vec<String>, StoreError>;

    /// Whether repository `repo_id` is in use, so that its source control
    /// may not be switched: an open agent of it; a live copy of it in the
    /// unit of an open agent that works in its unit's copies (an intent's, or
    /// a session's agent with no intent); or an intent not resolved that names
    /// it among its other repositories. One read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn repo_in_use(&self, repo_id: RepoId) -> Result<bool, StoreError>;

    /// The branches a container intent agent of `repo_id` passes over: every
    /// agent row's branch of the repository, open or closed, and every live
    /// copy's of it in any unit, each once, in order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn held_branches(&self, repo_id: RepoId) -> Result<Vec<String>, StoreError>;

    /// The branch of intent `id`'s unit; `None` before it is fixed, or when
    /// there is no such intent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn intent_work_branch(&self, id: IntentId) -> Result<Option<String>, StoreError>;

    /// Fixes the branch of intent `id`'s unit to `branch` unless one is fixed
    /// already (the first writer's stays), and answers the unit's branch as
    /// stored after the first writer; `None` when there is no such intent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn fix_intent_work_branch(
        &self,
        id: IntentId,
        branch: &str,
    ) -> Result<Option<String>, StoreError>;

    /// `agents`, each with its working copies filled, in a fixed number of
    /// reads whatever their number: an agent with a set gets the live copies
    /// of its unit in the set's order (none when it has no unit); any other
    /// gets one entry built from its row (its repository's folder name, its
    /// branch, and its base, none for a plain repository), or none when its
    /// repository is not stored or cannot be read: a repository this build
    /// cannot read fails no agent's read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn agents_with_copies(&self, agents: Vec<Agent>) -> Result<Vec<Agent>, StoreError>;

    /// `agent` with its working copies filled, as [`Self::agents_with_copies`]
    /// fills them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn agent_with_copies(&self, agent: Agent) -> Result<Agent, StoreError>;

    /// Inserts the agent row with its append, as
    /// [`AgentRows::insert_agent_with_append`](super::agents::AgentRows::insert_agent_with_append)
    /// does, and in the same transaction
    /// marks the copies `removed` removed and stores `copies` in the agent's
    /// unit (its intent's, else its session's), each made and last used when
    /// the agent was made: all of it, or nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] for copies of an agent with neither an
    /// intent nor a session, and [`StoreError::Sqlx`] on failure: a second
    /// live copy of a repository in the unit or at a path included.
    async fn insert_agent_with_copies(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
        copies: &[NewCopy],
        removed: &[WorkingCopyId],
    ) -> Result<(), StoreError>;

    /// As [`Self::insert_agent_with_copies`], with `agents.start_copy` set to
    /// `start_copy` in the same transaction.
    ///
    /// # Errors
    ///
    /// As [`Self::insert_agent_with_copies`].
    async fn insert_agent_starting_in(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
        copies: &[NewCopy],
        removed: &[WorkingCopyId],
        start_copy: &str,
    ) -> Result<(), StoreError>;

    /// Whether any agent row of `unit`, open or closed, is a Strands Box agent with a set: one
    /// that worked in the unit's copies in its box. A start with no sandbox reads this; a
    /// container agent (which clones in its container) and a Strands Box agent with no set (a
    /// worktree of its own) never count. The panels read
    /// [`Self::unit_worked_in_sandbox_or_container`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn unit_set_worked_in_box(&self, unit: UnitKey) -> Result<bool, StoreError>;

    /// Whether any agent row of `unit`, open or closed, ran in a sandbox (of any kind) or in a
    /// container, or any copy row of it, removed ones too, is marked `from_sandbox` (cut from,
    /// or checked out on, a branch such an agent may have written): commits such an agent
    /// wrote may be on the unit's branch on this computer, so a copy checked out on that branch
    /// here trusts nothing of it, and the panels' git guards the unit's copies.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn unit_worked_in_sandbox_or_container(&self, unit: UnitKey) -> Result<bool, StoreError>;

    /// Whether the local branch `branch` of the repository `repo_id` may hold commits a
    /// sandboxed or container agent wrote: an agent row, open or closed, that ran in a sandbox
    /// (of any kind) or in a container, and either is that repository's agent on `branch`, or
    /// belongs to a unit with a copy of that repository on `branch` (any of its copy rows,
    /// removed ones too: a set agent's row names its primary repository alone). So is a branch
    /// with a copy of that repository on it marked `from_sandbox`: one cut from, or checked out
    /// on, such a branch, whose history holds what that agent wrote. A checkout of that branch
    /// on this computer then trusts nothing of it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on failure.
    async fn branch_worked_in_sandbox_or_container(
        &self,
        repo_id: RepoId,
        branch: &str,
    ) -> Result<bool, StoreError>;

    /// The session's `created_at`; `None` when there is no such session.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on failure.
    async fn get_work_session(
        &self,
        id: WorkSessionId,
    ) -> Result<Option<DateTime<Utc>>, StoreError>;
}

#[async_trait]
impl WorkingCopyRows for Store {
    async fn insert_copies(
        &self,
        unit: UnitKey,
        copies: &[NewCopy],
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let mut tx = self.begin_write().await?;
        insert_copies_in(&mut tx, unit, copies, at).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn set_review_baseline(
        &self,
        id: WorkingCopyId,
        baseline: Option<&[u8]>,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE working_copies SET review_baseline = ? WHERE id = ?")
            .bind(baseline)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn live_copies(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError> {
        let sql = match unit {
            UnitKey::Intent(_) => live_rows!("intent_id"),
            UnitKey::Session(_) => live_rows!("work_session_id"),
        };
        let rows = sqlx::query(sql)
            .bind(unit.id())
            .fetch_all(self.reader())
            .await?;
        rows.iter().map(copy_from_row).collect()
    }

    async fn copies_of_unit(&self, unit: UnitKey) -> Result<Vec<CopyRow>, StoreError> {
        let (intent_id, session_id) = unit.columns();
        let rows = sqlx::query(unit_rows!())
            .bind(intent_id)
            .bind(session_id)
            .fetch_all(self.reader())
            .await?;
        rows.iter().map(copy_from_row).collect()
    }

    async fn mark_copies_removed(
        &self,
        ids: &[WorkingCopyId],
        at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut tx = self.begin_write().await?;
        mark_removed_in(&mut tx, ids, at).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn mark_copy_kept(
        &self,
        id: WorkingCopyId,
        code: &str,
        sentence: &str,
    ) -> Result<(), StoreError> {
        let kept = serde_json::to_string(&Kept {
            code: code.to_owned(),
            sentence: sentence.to_owned(),
        })
        .map_err(corrupt)?;
        sqlx::query("UPDATE working_copies SET kept_json = ? WHERE id = ?")
            .bind(kept)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn touch_copies(&self, unit: UnitKey, at: DateTime<Utc>) -> Result<u64, StoreError> {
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
            .execute(self.writer())
            .await?
            .rows_affected();
        Ok(touched)
    }

    async fn live_copy_branches(&self, repo_id: RepoId) -> Result<Vec<String>, StoreError> {
        Ok(sqlx::query_scalar(
            "SELECT DISTINCT branch FROM working_copies \
             WHERE repo_id = ? AND removed_at IS NULL ORDER BY branch",
        )
        .bind(repo_id.to_string())
        .fetch_all(self.reader())
        .await?)
    }

    async fn repo_in_use(&self, repo_id: RepoId) -> Result<bool, StoreError> {
        let in_use: i64 = sqlx::query_scalar(REPO_IN_USE)
            .bind(repo_id.to_string())
            .fetch_one(self.reader())
            .await?;
        Ok(in_use != 0)
    }

    async fn held_branches(&self, repo_id: RepoId) -> Result<Vec<String>, StoreError> {
        Ok(sqlx::query_scalar(HELD_BRANCHES)
            .bind(repo_id.to_string())
            .fetch_all(self.reader())
            .await?)
    }

    async fn intent_work_branch(&self, id: IntentId) -> Result<Option<String>, StoreError> {
        let stored: Option<Option<String>> =
            sqlx::query_scalar("SELECT work_branch FROM intents WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(self.reader())
                .await?;
        Ok(stored.flatten())
    }

    async fn fix_intent_work_branch(
        &self,
        id: IntentId,
        branch: &str,
    ) -> Result<Option<String>, StoreError> {
        let mut tx = self.begin_write().await?;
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

    async fn agents_with_copies(&self, mut agents: Vec<Agent>) -> Result<Vec<Agent>, StoreError> {
        let sets = live_copies_of_sets(self, &agents).await?;
        let sources = row_sources(self, &agents).await?;
        for agent in &mut agents {
            agent.working_copies = if agent.has_set {
                unit_of(agent)
                    .and_then(|unit| sets.get(&unit))
                    .cloned()
                    .unwrap_or_default()
            } else {
                sources.copy_of(agent).into_iter().collect()
            };
        }
        Ok(agents)
    }

    async fn agent_with_copies(&self, agent: Agent) -> Result<Agent, StoreError> {
        #[cfg(test)]
        if self.read_backs_fail() {
            return Err(corrupt("a read made to fail"));
        }
        let mut filled = self.agents_with_copies(vec![agent]).await?;
        filled
            .pop()
            .ok_or_else(|| corrupt("an agent was lost while its copies were read"))
    }

    async fn insert_agent_with_copies(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
        copies: &[NewCopy],
        removed: &[WorkingCopyId],
    ) -> Result<(), StoreError> {
        insert_agent_with_copies_starting_in(
            self,
            agent,
            system_prompt_append,
            copies,
            removed,
            None,
        )
        .await
    }

    async fn insert_agent_starting_in(
        &self,
        agent: &Agent,
        system_prompt_append: Option<&str>,
        copies: &[NewCopy],
        removed: &[WorkingCopyId],
        start_copy: &str,
    ) -> Result<(), StoreError> {
        insert_agent_with_copies_starting_in(
            self,
            agent,
            system_prompt_append,
            copies,
            removed,
            Some(start_copy),
        )
        .await
    }

    async fn unit_set_worked_in_box(&self, unit: UnitKey) -> Result<bool, StoreError> {
        // An agent's unit is its intent's, else its session's (`unit_of`).
        let sql = match unit {
            UnitKey::Intent(_) => {
                "SELECT EXISTS(SELECT 1 FROM agents WHERE intent_id = ? AND has_set = 1 \
                 AND json_extract(sandbox_json, '$.provider') = ?)"
            }
            UnitKey::Session(_) => {
                "SELECT EXISTS(SELECT 1 FROM agents WHERE work_session_id = ? AND intent_id IS NULL \
                 AND has_set = 1 AND json_extract(sandbox_json, '$.provider') = ?)"
            }
        };
        let exists: i64 = sqlx::query_scalar(sql)
            .bind(unit.id())
            .bind(SandboxKind::StrandsBox.word())
            .fetch_one(self.reader())
            .await?;
        Ok(exists != 0)
    }

    async fn unit_worked_in_sandbox_or_container(&self, unit: UnitKey) -> Result<bool, StoreError> {
        // An agent's unit is its intent's, else its session's (`unit_of`).
        let sql = match unit {
            UnitKey::Intent(_) => {
                "SELECT EXISTS(SELECT 1 FROM agents WHERE intent_id = ? \
                 AND (isolation = 'container' OR sandbox_json IS NOT NULL)) \
                 OR EXISTS(SELECT 1 FROM working_copies WHERE intent_id = ? AND from_sandbox = 1)"
            }
            UnitKey::Session(_) => {
                "SELECT EXISTS(SELECT 1 FROM agents WHERE work_session_id = ? AND intent_id IS NULL \
                 AND (isolation = 'container' OR sandbox_json IS NOT NULL)) \
                 OR EXISTS(SELECT 1 FROM working_copies WHERE work_session_id = ? \
                 AND from_sandbox = 1)"
            }
        };
        let exists: i64 = sqlx::query_scalar(sql)
            .bind(unit.id())
            .bind(unit.id())
            .fetch_one(self.reader())
            .await?;
        Ok(exists != 0)
    }

    async fn branch_worked_in_sandbox_or_container(
        &self,
        repo_id: RepoId,
        branch: &str,
    ) -> Result<bool, StoreError> {
        // An agent's unit is its intent's, else its session's (`unit_of`).
        let sql = "SELECT EXISTS(SELECT 1 FROM agents AS a \
             WHERE (a.isolation = 'container' OR a.sandbox_json IS NOT NULL) \
             AND ((a.repo_id = ? AND a.branch = ?) \
             OR EXISTS(SELECT 1 FROM working_copies AS w WHERE w.repo_id = ? AND w.branch = ? \
             AND ((a.intent_id IS NOT NULL AND w.intent_id = a.intent_id) \
             OR (a.intent_id IS NULL AND w.work_session_id = a.work_session_id))))) \
             OR EXISTS(SELECT 1 FROM working_copies WHERE repo_id = ? AND branch = ? \
             AND from_sandbox = 1)";
        let repo = repo_id.to_string();
        let exists: i64 = sqlx::query_scalar(sql)
            .bind(&repo)
            .bind(branch)
            .bind(&repo)
            .bind(branch)
            .bind(&repo)
            .bind(branch)
            .fetch_one(self.reader())
            .await?;
        Ok(exists != 0)
    }

    async fn get_work_session(
        &self,
        id: WorkSessionId,
    ) -> Result<Option<DateTime<Utc>>, StoreError> {
        let created: Option<String> =
            sqlx::query_scalar("SELECT created_at FROM work_sessions WHERE id = ?")
                .bind(id.to_string())
                .fetch_optional(self.reader())
                .await?;
        created.as_deref().map(parse_ts).transpose()
    }
}

/// The one transaction of [`WorkingCopyRows::insert_agent_with_copies`]
/// and [`WorkingCopyRows::insert_agent_starting_in`]: the agent row with
/// its append and its start copy when there is one, the copies `removed`
/// marked removed, and `copies` stored in the agent's unit.
async fn insert_agent_with_copies_starting_in(
    store: &Store,
    agent: &Agent,
    system_prompt_append: Option<&str>,
    copies: &[NewCopy],
    removed: &[WorkingCopyId],
    start_copy: Option<&str>,
) -> Result<(), StoreError> {
    let unit = unit_of(agent);
    if unit.is_none() && !copies.is_empty() {
        return Err(corrupt("working copies of an agent with no unit"));
    }
    let mut tx = store.begin_write().await?;
    insert_agent_in(&mut tx, agent, system_prompt_append).await?;
    if let Some(start_copy) = start_copy {
        sqlx::query("UPDATE agents SET start_copy = ? WHERE id = ?")
            .bind(start_copy)
            .bind(agent.id.to_string())
            .execute(&mut *tx)
            .await?;
    }
    mark_removed_in(&mut tx, removed, agent.created_at).await?;
    if let Some(unit) = unit {
        insert_copies_in(&mut tx, unit, copies, agent.created_at).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The live copies of the unit of each agent of `agents` with a set, in
/// one read, each unit's in the set's order.
async fn live_copies_of_sets(
    store: &Store,
    agents: &[Agent],
) -> Result<HashMap<UnitKey, Vec<AgentCopy>>, StoreError> {
    let mut intents = BTreeSet::new();
    let mut sessions = BTreeSet::new();
    for unit in agents.iter().filter(|a| a.has_set).filter_map(unit_of) {
        match unit {
            UnitKey::Intent(id) => intents.insert(id.to_string()),
            UnitKey::Session(id) => sessions.insert(id.to_string()),
        };
    }
    let mut sets: HashMap<UnitKey, Vec<AgentCopy>> = HashMap::new();
    if intents.is_empty() && sessions.is_empty() {
        return Ok(sets);
    }
    let rows = sqlx::query(LIVE_ROWS_OF_UNITS)
        .bind(json_ids(&intents)?)
        .bind(json_ids(&sessions)?)
        .fetch_all(store.reader())
        .await?;
    for row in &rows {
        let copy = copy_from_row(row)?;
        sets.entry(copy.unit).or_default().push(AgentCopy {
            repo_id: copy.repo_id,
            name: copy.name,
            branch: Some(copy.branch),
            base: Some(copy.base),
        });
    }
    Ok(sets)
}

/// What the one copy of each agent of `agents` with no set is built
/// from: their repositories in one read, and their intents' base
/// branches in another. Only the base branch of an intent is read, so an
/// intent whose other columns cannot be read fails no agent's read; a
/// repository row that cannot be read (written by a later build, say) is
/// left out, as one not stored is, and warned about.
async fn row_sources(store: &Store, agents: &[Agent]) -> Result<RowSources, StoreError> {
    let others = || agents.iter().filter(|a| !a.has_set);
    let repo_ids: BTreeSet<String> = others().map(|a| a.repo_id.to_string()).collect();
    let intent_ids: BTreeSet<String> = others()
        .filter_map(|a| a.intent_id)
        .map(|id| id.to_string())
        .collect();
    let mut sources = RowSources::default();
    if !repo_ids.is_empty() {
        let rows = sqlx::query("SELECT * FROM repos WHERE id IN (SELECT value FROM json_each(?))")
            .bind(json_ids(&repo_ids)?)
            .fetch_all(store.reader())
            .await?;
        for row in &rows {
            match repo_from_row(row) {
                Ok(repo) => {
                    sources.repos.insert(repo.id, repo);
                }
                Err(e) => {
                    warn_unreadable_repo(store, row, &e);
                }
            }
        }
    }
    if !intent_ids.is_empty() {
        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT id, base_branch FROM intents WHERE id IN (SELECT value FROM json_each(?))",
        )
        .bind(json_ids(&intent_ids)?)
        .fetch_all(store.reader())
        .await?;
        for (id, base) in rows {
            sources.intent_bases.insert(parse_id(&id)?, base);
        }
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps of `sql`'s plan in the store's own SQLite, its one id bound.
    async fn plan_of(store: &Store, sql: &str) -> Vec<String> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
            .bind(RepoId::new().to_string())
            .fetch_all(store.reader())
            .await
            .unwrap_or_else(|e| panic!("plan: {e}"));
        let steps: Vec<String> = rows
            .iter()
            .map(|row| row.try_get::<String, _>("detail"))
            .collect::<Result<_, _>>()
            .unwrap_or_else(|e| panic!("plan's detail: {e}"));
        // Shown with `--nocapture`, to quote.
        println!("{sql}\n{steps:#?}");
        steps
    }

    #[tokio::test]
    async fn what_holds_a_repository_reads_its_copies_and_open_agents_by_index() {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("store: {e}"));
        let steps = plan_of(&store, REPO_IN_USE).await;
        let has = |start: &str| steps.iter().any(|s| s.starts_with(start));
        assert!(
            has("SEARCH agents USING INDEX agents_repo_open (repo_id=?)"),
            "{steps:?}"
        );
        // Each kind of unit's live copies through that kind's own index.
        assert!(
            has("SEARCH c USING INDEX working_copies_intent (intent_id=?"),
            "{steps:?}"
        );
        assert!(
            has("SEARCH c USING INDEX working_copies_session (work_session_id=?"),
            "{steps:?}"
        );
        // The agents only through their index of open agents; no copy but by an index.
        assert!(
            !steps
                .iter()
                .any(|s| s == "SCAN a" || s == "SCAN agents" || s.starts_with("SCAN c")),
            "{steps:?}"
        );

        let steps = plan_of(&store, HELD_BRANCHES).await;
        assert!(
            steps
                .iter()
                .any(|s| s.starts_with("SEARCH working_copies USING INDEX working_copies_repo")),
            "{steps:?}"
        );
        assert!(
            !steps.iter().any(|s| s.starts_with("SCAN working_copies")),
            "{steps:?}"
        );
    }
}
