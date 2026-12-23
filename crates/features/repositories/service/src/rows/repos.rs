//! Repository persistence and plain-folder hold queries.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use helmsmith_protocol::agent::{Repo, SourceControl};
use helmsmith_protocol::ids::{IntentId, RepoId};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use helmsmith_kernel::store::{
    corrupt, parse_id, parse_ts, ts, Store, StoreError, MAX_WARNED_ROWS,
};
use helmsmith_limits_service::RepoFolders;

/// The repository of a `repos` row.
///
/// # Errors
///
/// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] when a column
/// cannot be read.
pub fn repo_from_row(r: &SqliteRow) -> Result<Repo, StoreError> {
    Ok(Repo {
        id: parse_id(r.try_get("id")?)?,
        path: r.try_get::<String, _>("path")?.into(),
        source_control: r
            .try_get::<Option<String>, _>("source_control")?
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(corrupt)?,
        created_at: parse_ts(r.try_get("created_at")?)?,
    })
}

/// The repositories [`Store::readable_repos`] reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReadableRepos {
    /// Each repository whose row can be read, in the order they were added.
    pub repos: Vec<Repo>,
    /// The ids of those whose row cannot be read (written by a later build,
    /// say), in the same order; `None` for a row whose id cannot be read
    /// either.
    pub unreadable: Vec<Option<RepoId>>,
}

impl ReadableRepos {
    /// Whether the row of repository `id` is there and cannot be read.
    #[must_use]
    pub fn cannot_read(&self, id: RepoId) -> bool {
        self.unreadable.contains(&Some(id))
    }
}

/// `repos.source_control`: the JSON of `SourceControl`, `NULL` for a plain folder.
///
/// # Errors
///
/// Returns [`StoreError::Corrupt`] when it cannot be written as JSON.
pub fn source_control_json(to: Option<&SourceControl>) -> Result<Option<String>, StoreError> {
    to.map(|s| serde_json::to_string(s).map_err(corrupt))
        .transpose()
}

/// The store's repositories.
#[async_trait]
pub trait RepoRows {
    /// # Errors
    ///
    /// Returns [`StoreError::DuplicateRepoPath`] if a repository with `repo.path`
    /// already exists, or [`StoreError::Sqlx`] on a database error.
    async fn insert_repo(&self, repo: &Repo) -> Result<(), StoreError>;

    /// Records the source control of repository `id`; `None` makes it a plain
    /// folder.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] if serializing
    /// or updating fails.
    async fn set_repo_source_control(
        &self,
        id: RepoId,
        to: Option<&SourceControl>,
    ) -> Result<(), StoreError>;

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError>;

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn list_repos(&self) -> Result<Vec<Repo>, StoreError>;

    /// Every repository, as [`Self::list_repos`] reads them, except that a
    /// row that cannot be read fails nothing: it is named in `unreadable`
    /// and warned about ([`Store::warn_unreadable_repo`]), and the others are
    /// read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    async fn readable_repos(&self) -> Result<ReadableRepos, StoreError>;

    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn repo_by_path(&self, path: &Path) -> Result<Option<Repo>, StoreError>;

    /// Ids of all plain-folder repositories (`source_control IS NULL`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError>;

    /// Ids of plain-folder repositories that currently have a `sent` intent
    /// attached to an open (`closed_at IS NULL`) agent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn held_plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError> {
        self.held_plain_repo_ids_except(None).await
    }

    /// As [`Self::held_plain_repo_ids`], leaving out the intent `except`: its folder is
    /// not held by it (a caller resolves it first).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn held_plain_repo_ids_except(
        &self,
        except: Option<IntentId>,
    ) -> Result<HashSet<RepoId>, StoreError>;
}

#[async_trait]
impl RepoRows for Store {
    async fn insert_repo(&self, repo: &Repo) -> Result<(), StoreError> {
        let res = sqlx::query(
            "INSERT INTO repos (id, path, source_control, created_at) VALUES (?, ?, ?, ?)",
        )
        .bind(repo.id.to_string())
        .bind(repo.path.to_string_lossy().into_owned())
        .bind(source_control_json(repo.source_control.as_ref())?)
        .bind(ts(repo.created_at))
        .execute(self.writer())
        .await;
        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e))
                if e.is_unique_violation() && e.message().contains("repos.path") =>
            {
                Err(StoreError::DuplicateRepoPath)
            }
            Err(e) => Err(e.into()),
        }
    }

    async fn set_repo_source_control(
        &self,
        id: RepoId,
        to: Option<&SourceControl>,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
            .bind(source_control_json(to)?)
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.reader())
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    async fn list_repos(&self) -> Result<Vec<Repo>, StoreError> {
        let rows = sqlx::query("SELECT * FROM repos ORDER BY created_at, id")
            .fetch_all(self.reader())
            .await?;
        rows.iter().map(repo_from_row).collect()
    }

    async fn readable_repos(&self) -> Result<ReadableRepos, StoreError> {
        let rows = sqlx::query("SELECT * FROM repos ORDER BY created_at, id")
            .fetch_all(self.reader())
            .await?;
        let mut read = ReadableRepos::default();
        for row in &rows {
            match repo_from_row(row) {
                Ok(repo) => read.repos.push(repo),
                Err(e) => read.unreadable.push(warn_unreadable_repo(self, row, &e)),
            }
        }
        Ok(read)
    }

    async fn repo_by_path(&self, path: &Path) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE path = ?")
            .bind(path.to_string_lossy().into_owned())
            .fetch_optional(self.reader())
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    async fn plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError> {
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM repos WHERE source_control IS NULL")
                .fetch_all(self.reader())
                .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    async fn held_plain_repo_ids_except(
        &self,
        except: Option<IntentId>,
    ) -> Result<HashSet<RepoId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT i.repo_id \
             FROM intents i \
             JOIN repos r ON r.id = i.repo_id \
             JOIN agents a ON a.id = i.agent_id \
             WHERE r.source_control IS NULL \
               AND i.state = 'sent' \
               AND a.closed_at IS NULL \
               AND (?1 IS NULL OR i.id <> ?1)",
        )
        .bind(except.map(|id| id.to_string()))
        .fetch_all(self.reader())
        .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }
}

/// Warns that the repository of `row` cannot be read, by its id when
/// that reads as one and by `e`'s class, never its folder or what the row
/// holds, once while the store is open; answers that id.
pub fn warn_unreadable_repo(store: &Store, row: &SqliteRow, e: &StoreError) -> Option<RepoId> {
    let id: Option<RepoId> = row
        .try_get::<&str, _>("id")
        .ok()
        .and_then(|id| id.parse().ok());
    let key = id.map(|id| id.to_string()).unwrap_or_default();
    if store.unreadable_repos().first_sight(&key, MAX_WARNED_ROWS) {
        tracing::warn!(
            repo_id = id.map(tracing::field::display),
            class = e.class(),
            "a stored repository cannot be read: it is left out where the repositories \
             are read, and its agents answer no working copy"
        );
    }
    id
}

/// The repositories of `store` whose disks the limits read: those
/// [`RepoRows::readable_repos`] reads.
pub fn repo_folders(store: &Store) -> Arc<dyn RepoFolders> {
    Arc::new(StoreRepoFolders(store.clone()))
}

/// The store, read as the limits' [`RepoFolders`].
struct StoreRepoFolders(Store);

#[async_trait]
impl RepoFolders for StoreRepoFolders {
    async fn readable_repos(&self) -> Result<Vec<Repo>, StoreError> {
        Ok(RepoRows::readable_repos(&self.0).await?.repos)
    }
}

/// For a test of a row that cannot be read: the row of `id` written as
/// a later build could, with a kind of source control this build does
/// not read.
#[cfg(any(test, feature = "test-util"))]
pub async fn write_repo_unreadable(store: &Store, id: RepoId) {
    sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
        .bind(r#"{"jj":{"default_branch":"main"}}"#)
        .bind(id.to_string())
        .execute(store.writer())
        .await
        .unwrap_or_else(|e| panic!("the repository's row was not written: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_kernel::store::fixtures::repo;

    #[tokio::test]
    async fn duplicate_repo_path_is_rejected() {
        let store = Store::open_in_memory().await.unwrap();
        store.insert_repo(&repo("/repos/a")).await.unwrap();
        let err = store.insert_repo(&repo("/repos/a")).await.unwrap_err();
        assert!(matches!(err, StoreError::DuplicateRepoPath), "got {err:?}");
    }

    #[tokio::test]
    async fn the_repositories_are_read_past_a_row_that_cannot_be_read() {
        let (log, _capturing) = helmsmith_kernel::test_log::Log::capture();
        let store = Store::open_in_memory().await.unwrap();
        let fine = repo("/repos/shop-web");
        let unreadable = repo("/repos/shop-private");
        store.insert_repo(&fine).await.unwrap();
        store.insert_repo(&unreadable).await.unwrap();
        // Written as a later build could: a kind of source control this build does not read.
        sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
            .bind(r#"{"jj":{"default_branch":"main"}}"#)
            .bind(unreadable.id.to_string())
            .execute(store.writer())
            .await
            .unwrap();
        assert!(store.list_repos().await.is_err());

        for _ in 0..2 {
            let read = store.readable_repos().await.unwrap();
            assert_eq!(read.repos, std::slice::from_ref(&fine));
            assert_eq!(read.unreadable, [Some(unreadable.id)]);
            assert!(read.cannot_read(unreadable.id) && !read.cannot_read(fine.id));
        }
        // By its id and the failure's class, once while the store is open: never its folder,
        // nor what the row holds.
        let lines = log.lines("a stored repository cannot be read");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains(&unreadable.id.to_string()) && lines[0].contains("unreadable"),
            "{}",
            lines[0]
        );
        assert!(log.lines("shop-private").is_empty());
        assert!(log.lines("jj").is_empty());
    }

    /// While `spoiled`, the repositories' table is not there under its
    /// name, so listing the repositories fails, as with a damaged database.
    /// (A row that cannot be read fails no listing: [`RepoRows::readable_repos`]
    /// reads past it.)
    async fn spoil_repos(store: &Store, spoiled: bool) {
        let sql = if spoiled {
            "ALTER TABLE repos RENAME TO repos_spoiled"
        } else {
            "ALTER TABLE repos_spoiled RENAME TO repos"
        };
        sqlx::query(sql).execute(store.writer()).await.unwrap();
    }

    #[tokio::test]
    async fn repositories_that_cannot_be_listed_are_logged_once_and_once_when_they_can() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open_in_memory().await.unwrap();
        let clock = Arc::new(helmsmith_kernel::clock::FixedClock::new(
            chrono::Utc::now(),
            chrono::FixedOffset::west_opt(5 * 3600).unwrap(),
        ));
        // The limits monitor lists the repositories through this file's
        // adapter, over the store.
        let monitor = helmsmith_limits_service::LimitsMonitor::new(
            store.clone(),
            repo_folders(&store),
            helmsmith_kernel::events::EventBus::new(256),
            tmp.path().to_path_buf(),
            Arc::new(helmsmith_kernel::probe::ScriptedProbe::plenty()),
            clock,
            None,
        )
        .with_disk_timeout(std::time::Duration::from_secs(120));
        let (log, _logging) = helmsmith_kernel::test_log::Log::capture();
        let not_read = || log.lines("the repositories' disks are not read").len();
        let read_again = || log.lines("the repositories' disks are read again").len();
        spoil_repos(&store, true).await;
        for _ in 0..3 {
            monitor.sample_now().await;
        }
        assert_eq!((not_read(), read_again()), (1, 0), "logged once");

        spoil_repos(&store, false).await;
        monitor.sample_now().await;
        monitor.sample_now().await;
        assert_eq!((not_read(), read_again()), (1, 1));
    }
}
