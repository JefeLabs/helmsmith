//! Repository persistence and plain-folder hold queries.

use std::collections::HashSet;
use std::path::Path;

use async_trait::async_trait;
use helmsmith_protocol::agent::{Repo, SourceControl};
use helmsmith_protocol::ids::RepoId;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use super::{corrupt, parse_id, parse_ts, ts, Store, StoreError};

pub(super) fn repo_from_row(r: &SqliteRow) -> Result<Repo, StoreError> {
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
pub(super) fn source_control_json(
    to: Option<&SourceControl>,
) -> Result<Option<String>, StoreError> {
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
    /// and warned about ([`Self::warn_unreadable_repo`]), and the others are
    /// read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    async fn readable_repos(&self) -> Result<ReadableRepos, StoreError>;

    /// Warns that the repository of `row` cannot be read, by its id when
    /// that reads as one and by `e`'s class, never its folder or what the row
    /// holds, once while the store is open; answers that id.
    fn warn_unreadable_repo(&self, row: &SqliteRow, e: &StoreError) -> Option<RepoId>;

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
    async fn held_plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError>;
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
        .execute(self.state.writer())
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
            .execute(self.state.writer())
            .await?;
        Ok(())
    }

    async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.state.reader())
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    async fn list_repos(&self) -> Result<Vec<Repo>, StoreError> {
        let rows = sqlx::query("SELECT * FROM repos ORDER BY created_at, id")
            .fetch_all(self.state.reader())
            .await?;
        rows.iter().map(repo_from_row).collect()
    }

    async fn readable_repos(&self) -> Result<ReadableRepos, StoreError> {
        let rows = sqlx::query("SELECT * FROM repos ORDER BY created_at, id")
            .fetch_all(self.state.reader())
            .await?;
        let mut read = ReadableRepos::default();
        for row in &rows {
            match repo_from_row(row) {
                Ok(repo) => read.repos.push(repo),
                Err(e) => read.unreadable.push(self.warn_unreadable_repo(row, &e)),
            }
        }
        Ok(read)
    }

    fn warn_unreadable_repo(&self, row: &SqliteRow, e: &StoreError) -> Option<RepoId> {
        let id: Option<RepoId> = row
            .try_get::<&str, _>("id")
            .ok()
            .and_then(|id| id.parse().ok());
        let key = id.map(|id| id.to_string()).unwrap_or_default();
        if self.unreadable_repos.first_sight(&key) {
            tracing::warn!(
                repo_id = id.map(tracing::field::display),
                class = e.class(),
                "a stored repository cannot be read: it is left out where the repositories \
                 are read, and its agents answer no working copy"
            );
        }
        id
    }

    async fn repo_by_path(&self, path: &Path) -> Result<Option<Repo>, StoreError> {
        let row = sqlx::query("SELECT * FROM repos WHERE path = ?")
            .bind(path.to_string_lossy().into_owned())
            .fetch_optional(self.state.reader())
            .await?;
        row.as_ref().map(repo_from_row).transpose()
    }

    async fn plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError> {
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM repos WHERE source_control IS NULL")
                .fetch_all(self.state.reader())
                .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }

    async fn held_plain_repo_ids(&self) -> Result<HashSet<RepoId>, StoreError> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT i.repo_id \
             FROM intents i \
             JOIN repos r ON r.id = i.repo_id \
             JOIN agents a ON a.id = i.agent_id \
             WHERE r.source_control IS NULL \
               AND i.state = 'sent' \
               AND a.closed_at IS NULL",
        )
        .fetch_all(self.state.reader())
        .await?;
        ids.iter().map(|id| parse_id(id)).collect()
    }
}

#[cfg(test)]
impl Store {
    /// For a test of what a failed listing does: while `spoiled`, the
    /// repositories' table is not there under its name, so listing the
    /// repositories fails, as with a damaged database. (A row that cannot be
    /// read fails no listing: [`Self::readable_repos`] reads past it.)
    pub(crate) async fn spoil_repos(&self, spoiled: bool) {
        let sql = if spoiled {
            "ALTER TABLE repos RENAME TO repos_spoiled"
        } else {
            "ALTER TABLE repos_spoiled RENAME TO repos"
        };
        sqlx::query(sql).execute(self.state.writer()).await.unwrap();
    }

    /// For a test of a row that cannot be read: the row of `id` written as
    /// a later build could, with a kind of source control this build does
    /// not read.
    pub(crate) async fn write_repo_unreadable(&self, id: RepoId) {
        sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
            .bind(r#"{"jj":{"default_branch":"main"}}"#)
            .bind(id.to_string())
            .execute(self.state.writer())
            .await
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use helmsmith_protocol::agent::Repo;
    use helmsmith_protocol::intent::IntentState;

    use super::super::agents::AgentRows;
    use super::super::intents::IntentRows;
    use super::super::tests::{agent, git, intent, repo, version};
    use super::*;

    #[tokio::test]
    async fn duplicate_repo_path_is_rejected() {
        let store = Store::open_in_memory().await.unwrap();
        store.insert_repo(&repo("/repos/a")).await.unwrap();
        let err = store.insert_repo(&repo("/repos/a")).await.unwrap_err();
        assert!(matches!(err, StoreError::DuplicateRepoPath), "got {err:?}");
    }

    #[tokio::test]
    async fn plain_and_held_plain_repo_ids_match_state() {
        let store = Store::open_in_memory().await.unwrap();
        let plain1 = Repo {
            source_control: None,
            ..repo("/repos/plain1")
        };
        let plain2 = Repo {
            source_control: None,
            ..repo("/repos/plain2")
        };
        let git_repo = repo("/repos/git");
        for r in [&plain1, &plain2, &git_repo] {
            store.insert_repo(r).await.unwrap();
        }
        assert_eq!(
            store.plain_repo_ids().await.unwrap(),
            HashSet::from([plain1.id, plain2.id])
        );
        assert!(store.held_plain_repo_ids().await.unwrap().is_empty());

        // Sent intent on plain1 with an open agent holds plain1.
        let a1 = agent(plain1.id, "Mercury");
        store.insert_agent(&a1).await.unwrap();
        let mut i1 = intent(plain1.id, "sent-open");
        i1.state = IntentState::Sent;
        i1.agent_id = Some(a1.id);
        store.insert_intent(&i1, &version(&i1, 1)).await.unwrap();

        // Sent intent on plain2 with a closed agent does NOT hold plain2.
        let mut a2 = agent(plain2.id, "Venus");
        a2.closed_at = Some(Utc::now());
        store.insert_agent(&a2).await.unwrap();
        let mut i2 = intent(plain2.id, "sent-closed");
        i2.state = IntentState::Sent;
        i2.agent_id = Some(a2.id);
        store.insert_intent(&i2, &version(&i2, 1)).await.unwrap();

        // Sent intent on git_repo with an open agent does NOT show in held_plain_repo_ids.
        let a3 = agent(git_repo.id, "Earth");
        store.insert_agent(&a3).await.unwrap();
        let mut i3 = intent(git_repo.id, "sent-git");
        i3.state = IntentState::Sent;
        i3.agent_id = Some(a3.id);
        store.insert_intent(&i3, &version(&i3, 1)).await.unwrap();

        assert_eq!(
            store.held_plain_repo_ids().await.unwrap(),
            HashSet::from([plain1.id])
        );

        // Switching plain1 to git clears it from both plain_repo_ids and held_plain_repo_ids.
        store
            .set_repo_source_control(plain1.id, Some(&git("main")))
            .await
            .unwrap();
        assert_eq!(
            store.plain_repo_ids().await.unwrap(),
            HashSet::from([plain2.id])
        );
        assert!(store.held_plain_repo_ids().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_repositories_are_read_past_a_row_that_cannot_be_read() {
        let (log, _capturing) = crate::test_log::Log::capture();
        let store = Store::open_in_memory().await.unwrap();
        let fine = repo("/repos/shop-web");
        let unreadable = repo("/repos/shop-private");
        store.insert_repo(&fine).await.unwrap();
        store.insert_repo(&unreadable).await.unwrap();
        // Written as a later build could: a kind of source control this build does not read.
        sqlx::query("UPDATE repos SET source_control = ? WHERE id = ?")
            .bind(r#"{"jj":{"default_branch":"main"}}"#)
            .bind(unreadable.id.to_string())
            .execute(store.state.writer())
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
}
