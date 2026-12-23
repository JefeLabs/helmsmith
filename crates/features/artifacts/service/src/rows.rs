//! The artifacts' rows. Each holds the wire record and what the commit's
//! checks read: its owner, its source key, its content's hash and its bytes.
//!
//! Every function here is the crate's own: no other crate writes a row past
//! the commit's checks.

use std::collections::HashSet;

use async_trait::async_trait;
use helmsmith_kernel::store::{corrupt, ts, Store, StoreError};
use helmsmith_protocol::artifacts::{Artifact, ArtifactKind, ArtifactUse, ArtifactsQuery};
use helmsmith_protocol::ids::{AgentId, ArtifactId};
use sqlx::{Row, SqliteConnection};

use crate::{Owner, SourceKey};

/// What a row holds beside the wire record.
pub(crate) struct RowKey {
    pub key: Option<SourceKey>,
    pub hash: String,
    pub data_bytes: u64,
}

/// A record read back. Serde's text is never kept: it can quote a title or
/// a name.
fn artifact_of(json: &str) -> Result<Artifact, StoreError> {
    serde_json::from_str(json).map_err(|_| corrupt("an artifact's record"))
}

fn json_of(artifact: &Artifact) -> Result<String, StoreError> {
    serde_json::to_string(artifact).map_err(|_| corrupt("an artifact's record"))
}

fn stored_bytes(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

fn read_bytes(sum: Option<i64>) -> u64 {
    sum.map_or(0, |s| u64::try_from(s).unwrap_or(0))
}

/// The id an owner's rows are matched by, and whether it is a group's: an
/// owner with a group is its group's rows, one without its intent's with no
/// group.
fn owner_id(owner: &Owner) -> (bool, String) {
    match (owner.group(), owner.intent()) {
        (Some(group), _) => (true, group.to_string()),
        (None, Some(intent)) => (false, intent.to_string()),
        // An owner always has one of the two; this id matches no row.
        (None, None) => (false, String::new()),
    }
}

#[async_trait]
pub(crate) trait ArtifactRows {
    /// The artifact `id`.
    async fn artifact(&self, id: ArtifactId) -> Result<Option<Artifact>, StoreError>;
    /// The artifacts of the query's group, else of its intent, newest first.
    async fn artifacts_of(
        &self,
        query: &ArtifactsQuery,
        limit: u32,
    ) -> Result<Vec<Artifact>, StoreError>;
    /// Every artifact's id.
    async fn artifact_ids(&self) -> Result<HashSet<ArtifactId>, StoreError>;
}

#[async_trait]
impl ArtifactRows for Store {
    async fn artifact(&self, id: ArtifactId) -> Result<Option<Artifact>, StoreError> {
        let row = sqlx::query("SELECT artifact_json FROM artifacts WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.reader())
            .await?;
        row.map(|r| artifact_of(&r.try_get::<String, _>("artifact_json")?))
            .transpose()
    }

    async fn artifacts_of(
        &self,
        query: &ArtifactsQuery,
        limit: u32,
    ) -> Result<Vec<Artifact>, StoreError> {
        let (sql, id) = match (query.group, query.intent) {
            (Some(group), _) => (
                "SELECT artifact_json FROM artifacts WHERE group_id = ? \
                 ORDER BY made_at DESC, rowid DESC LIMIT ?",
                group.to_string(),
            ),
            (None, Some(intent)) => (
                "SELECT artifact_json FROM artifacts WHERE intent_id = ? \
                 ORDER BY made_at DESC, rowid DESC LIMIT ?",
                intent.to_string(),
            ),
            (None, None) => return Ok(Vec::new()),
        };
        let rows = sqlx::query(sql)
            .bind(id)
            .bind(i64::from(limit))
            .fetch_all(self.reader())
            .await?;
        rows.iter()
            .map(|r| artifact_of(&r.try_get::<String, _>("artifact_json")?))
            .collect()
    }

    async fn artifact_ids(&self) -> Result<HashSet<ArtifactId>, StoreError> {
        let rows = sqlx::query("SELECT id FROM artifacts")
            .fetch_all(self.reader())
            .await?;
        rows.iter()
            .map(|r| {
                r.try_get::<String, _>("id")?
                    .parse()
                    .map_err(|_| corrupt("an artifact's id"))
            })
            .collect()
    }
}

/// The newest artifact of `owner` from `key`: its id, its content's hash, the agent that made
/// it (none for one no agent made) and its mark. Both owner columns match exactly, so two
/// intents of one group never share a source.
pub(crate) async fn newest_from_in(
    tx: &mut SqliteConnection,
    owner: &Owner,
    key: &SourceKey,
) -> Result<Option<Newest>, StoreError> {
    let row = sqlx::query(
        "SELECT id, content_hash, agent_id, artifact_json FROM artifacts \
         WHERE intent_id IS ? AND group_id IS ? AND source = ? \
         ORDER BY made_at DESC, rowid DESC LIMIT 1",
    )
    .bind(owner.intent().map(|i| i.to_string()))
    .bind(owner.group().map(|g| g.to_string()))
    .bind(key.stored())
    .fetch_optional(&mut *tx)
    .await?;
    row.map(|r| {
        let id = r
            .try_get::<String, _>("id")?
            .parse()
            .map_err(|_| corrupt("an artifact's id"))?;
        let maker = r
            .try_get::<Option<String>, _>("agent_id")?
            .map(|text| text.parse().map_err(|_| corrupt("an artifact's agent")))
            .transpose()?;
        let use_ = artifact_of(&r.try_get::<String, _>("artifact_json")?)?.use_;
        Ok(Newest {
            id,
            hash: r.try_get::<String, _>("content_hash")?,
            maker,
            use_,
        })
    })
    .transpose()
}

/// The bytes `owner`'s artifacts hold.
pub(crate) async fn owner_bytes_in(
    tx: &mut SqliteConnection,
    owner: &Owner,
) -> Result<u64, StoreError> {
    let sql = match owner_id(owner) {
        (true, _) => "SELECT SUM(data_bytes) AS total FROM artifacts WHERE group_id = ?",
        (false, _) => {
            "SELECT SUM(data_bytes) AS total FROM artifacts \
             WHERE group_id IS NULL AND intent_id = ?"
        }
    };
    let row = sqlx::query(sql)
        .bind(owner_id(owner).1)
        .fetch_one(&mut *tx)
        .await?;
    Ok(read_bytes(row.try_get("total")?))
}

/// The bytes every artifact of the runtime holds.
pub(crate) async fn total_bytes_in(tx: &mut SqliteConnection) -> Result<u64, StoreError> {
    let row = sqlx::query("SELECT SUM(data_bytes) AS total FROM artifacts")
        .fetch_one(&mut *tx)
        .await?;
    Ok(read_bytes(row.try_get("total")?))
}

/// `owner`'s walkthroughs, oldest first.
pub(crate) async fn oldest_walkthroughs_in(
    tx: &mut SqliteConnection,
    owner: &Owner,
) -> Result<Vec<Artifact>, StoreError> {
    let (of_group, id) = owner_id(owner);
    let sql = if of_group {
        "SELECT artifact_json FROM artifacts WHERE kind = ? AND group_id = ? \
         ORDER BY made_at, rowid"
    } else {
        "SELECT artifact_json FROM artifacts WHERE kind = ? AND group_id IS NULL \
         AND intent_id = ? ORDER BY made_at, rowid"
    };
    let rows = sqlx::query(sql)
        .bind(ArtifactKind::Walkthrough.word())
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    rows.iter()
        .map(|r| artifact_of(&r.try_get::<String, _>("artifact_json")?))
        .collect()
}

/// Writes `artifact`'s record and bytes over its row.
pub(crate) async fn replace_artifact_in(
    tx: &mut SqliteConnection,
    artifact: &Artifact,
    data_bytes: u64,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE artifacts SET artifact_json = ?, data_bytes = ? WHERE id = ?")
        .bind(json_of(artifact)?)
        .bind(stored_bytes(data_bytes))
        .bind(artifact.id.to_string())
        .execute(&mut *tx)
        .await?;
    Ok(())
}

/// A key's newest artifact, as [`newest_from_in`] reads it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Newest {
    pub id: ArtifactId,
    pub hash: String,
    pub maker: Option<AgentId>,
    pub use_: ArtifactUse,
}

/// The artifacts of `owner` from `key` with the content hash `hash` kept after `after`
/// (its id), oldest first: the same content filed again since.
pub(crate) async fn same_content_after_in(
    tx: &mut SqliteConnection,
    after: ArtifactId,
) -> Result<Vec<ArtifactId>, StoreError> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT later.id FROM artifacts AS named \
         JOIN artifacts AS later \
           ON later.intent_id IS named.intent_id AND later.group_id IS named.group_id \
          AND later.source = named.source AND later.content_hash = named.content_hash \
          AND (later.made_at > named.made_at \
               OR (later.made_at = named.made_at AND later.rowid > named.rowid)) \
         WHERE named.id = ? AND named.source IS NOT NULL \
         ORDER BY later.made_at, later.rowid",
    )
    .bind(after.to_string())
    .fetch_all(&mut *tx)
    .await?;
    rows.iter()
        .map(|id| id.parse().map_err(|_| corrupt("an artifact's id")))
        .collect()
}

/// The strictest mark of every artifact of `owner` from `key` with the content hash `hash`;
/// none when there is none.
pub(crate) async fn strictest_mark_in(
    tx: &mut SqliteConnection,
    owner: &Owner,
    key: &SourceKey,
    hash: &str,
) -> Result<Option<ArtifactUse>, StoreError> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT artifact_json FROM artifacts \
         WHERE intent_id IS ? AND group_id IS ? AND source = ? AND content_hash = ?",
    )
    .bind(owner.intent().map(|i| i.to_string()))
    .bind(owner.group().map(|g| g.to_string()))
    .bind(key.stored())
    .bind(hash)
    .fetch_all(&mut *tx)
    .await?;
    let mut strictest = None;
    for json in &rows {
        let use_ = artifact_of(json)?.use_;
        if strictest.is_none_or(|kept| crate::mark_rank(use_) > crate::mark_rank(kept)) {
            strictest = Some(use_);
        }
    }
    Ok(strictest)
}

/// Writes `artifact`'s record over its row, its bytes and hash as they are.
pub(crate) async fn rewrite_artifact_in(
    tx: &mut SqliteConnection,
    artifact: &Artifact,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE artifacts SET artifact_json = ? WHERE id = ?")
        .bind(json_of(artifact)?)
        .bind(artifact.id.to_string())
        .execute(&mut *tx)
        .await?;
    Ok(())
}

/// The ids of every artifact agent `agent` made.
pub(crate) async fn ids_made_by_in(
    tx: &mut SqliteConnection,
    agent: AgentId,
) -> Result<Vec<ArtifactId>, StoreError> {
    let rows: Vec<String> = sqlx::query_scalar("SELECT id FROM artifacts WHERE agent_id = ?")
        .bind(agent.to_string())
        .fetch_all(&mut *tx)
        .await?;
    rows.iter()
        .map(|id| id.parse().map_err(|_| corrupt("an artifact's id")))
        .collect()
}

/// The record of artifact `id`, when there is one.
pub(crate) async fn artifact_in(
    tx: &mut SqliteConnection,
    id: ArtifactId,
) -> Result<Option<Artifact>, StoreError> {
    let row = sqlx::query("SELECT artifact_json FROM artifacts WHERE id = ?")
        .bind(id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
    row.map(|r| artifact_of(&r.try_get::<String, _>("artifact_json")?))
        .transpose()
}

/// Inserts `artifact`'s row.
pub(crate) async fn insert_artifact_in(
    tx: &mut SqliteConnection,
    artifact: &Artifact,
    key: &RowKey,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO artifacts (id, kind, group_id, intent_id, agent_id, source, content_hash, \
         data_bytes, made_at, artifact_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(artifact.id.to_string())
    .bind(artifact.kind.word())
    .bind(artifact.group.map(|g| g.to_string()))
    .bind(artifact.intent.map(|i| i.to_string()))
    .bind(artifact.made_by.agent.map(|a| a.to_string()))
    .bind(key.key.as_ref().map(SourceKey::stored))
    .bind(&key.hash)
    .bind(stored_bytes(key.data_bytes))
    .bind(ts(artifact.made_at))
    .bind(json_of(artifact)?)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};
    use helmsmith_kernel::store::Store;
    use helmsmith_protocol::artifacts::{
        Artifact, ArtifactFile, ArtifactKind, ArtifactSource, ArtifactsQuery, MadeBy, Media, Stored,
    };
    use helmsmith_protocol::ids::{AgentId, ArtifactId, GroupId, IntentId};

    use super::*;
    use crate::{Owner, SourceKey};

    pub(crate) fn an_artifact(
        intent: Option<IntentId>,
        group: Option<GroupId>,
        bytes: u64,
    ) -> Artifact {
        Artifact {
            id: ArtifactId::new(),
            kind: ArtifactKind::Design,
            group,
            intent,
            step: None,
            criterion: None,
            made_by: MadeBy {
                agent: Some(AgentId::new()),
                role: None,
            },
            made_at: Utc::now(),
            title: "Flow list".into(),
            files: vec![ArtifactFile {
                name: "design.md".into(),
                media: Media::Markdown,
                bytes,
                stored: Stored::Data,
            }],
            refused: Vec::new(),
            supersedes: None,
            body: None,
            made_from: ArtifactSource::Folder,
            use_: Default::default(),
        }
    }

    async fn insert(store: &Store, artifact: &Artifact) {
        let mut tx = store.begin_write().await.unwrap();
        let key = RowKey {
            key: Some(SourceKey::Doc("design.md".into())),
            hash: "h".into(),
            data_bytes: artifact.files.iter().map(|f| f.bytes).sum(),
        };
        insert_artifact_in(&mut tx, artifact, &key).await.unwrap();
        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn an_artifact_reads_back_as_written_and_lists_by_its_owner_newest_first() {
        let store = Store::open_in_memory().await.unwrap();
        let intent = IntentId::new();
        let mut older = an_artifact(Some(intent), None, 10);
        older.made_at = Utc::now() - Duration::seconds(5);
        let newer = an_artifact(Some(intent), None, 20);
        let other = an_artifact(Some(IntentId::new()), None, 30);
        for a in [&older, &newer, &other] {
            insert(&store, a).await;
        }
        assert_eq!(store.artifact(newer.id).await.unwrap(), Some(newer.clone()));
        assert_eq!(store.artifact(ArtifactId::new()).await.unwrap(), None);
        let query = ArtifactsQuery {
            intent: Some(intent),
            group: None,
        };
        let listed = store.artifacts_of(&query, 1000).await.unwrap();
        assert_eq!(listed, [newer.clone(), older.clone()]);
        assert_eq!(
            store.artifacts_of(&query, 1).await.unwrap(),
            std::slice::from_ref(&newer)
        );
        let ids = store.artifact_ids().await.unwrap();
        assert!(ids.contains(&older.id) && ids.contains(&other.id) && ids.len() == 3);
    }

    #[tokio::test]
    async fn an_owner_with_a_group_is_counted_by_its_group_and_one_without_by_its_intent() {
        let store = Store::open_in_memory().await.unwrap();
        let group = GroupId::new();
        let (first, second, alone) = (IntentId::new(), IntentId::new(), IntentId::new());
        insert(&store, &an_artifact(Some(first), Some(group), 10)).await;
        insert(&store, &an_artifact(Some(second), Some(group), 20)).await;
        insert(&store, &an_artifact(Some(alone), None, 40)).await;
        insert(&store, &an_artifact(None, Some(GroupId::new()), 80)).await;

        let mut tx = store.begin_write().await.unwrap();
        let of_group = Owner::of(Some(first), Some(group)).unwrap();
        assert_eq!(owner_bytes_in(&mut tx, &of_group).await.unwrap(), 30);
        let of_alone = Owner::of(Some(alone), None).unwrap();
        assert_eq!(owner_bytes_in(&mut tx, &of_alone).await.unwrap(), 40);
        // An intent of the group has no bytes of its own outside the group.
        let first_alone = Owner::of(Some(first), None).unwrap();
        assert_eq!(owner_bytes_in(&mut tx, &first_alone).await.unwrap(), 0);
        assert_eq!(total_bytes_in(&mut tx).await.unwrap(), 150);
        tx.rollback().await.unwrap();

        let by_group = ArtifactsQuery {
            intent: None,
            group: Some(group),
        };
        assert_eq!(store.artifacts_of(&by_group, 1000).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn the_newest_of_a_source_is_matched_by_its_owner_and_key() {
        let store = Store::open_in_memory().await.unwrap();
        let group = GroupId::new();
        let (first, second) = (IntentId::new(), IntentId::new());
        let a = an_artifact(Some(first), Some(group), 10);
        insert(&store, &a).await;
        let mut tx = store.begin_write().await.unwrap();
        let doc = SourceKey::Doc("design.md".into());
        let mine = Owner::of(Some(first), Some(group)).unwrap();
        assert_eq!(
            newest_from_in(&mut tx, &mine, &doc).await.unwrap(),
            Some(Newest {
                id: a.id,
                hash: "h".to_owned(),
                maker: a.made_by.agent,
                use_: ArtifactUse::Used,
            })
        );
        let theirs = Owner::of(Some(second), Some(group)).unwrap();
        assert_eq!(newest_from_in(&mut tx, &theirs, &doc).await.unwrap(), None);
        let folder = SourceKey::Folder("design.md".into());
        assert_eq!(newest_from_in(&mut tx, &mine, &folder).await.unwrap(), None);
        tx.rollback().await.unwrap();
    }
}
