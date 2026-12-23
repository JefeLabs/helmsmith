//! The queue's groups and caps: `queue_groups` and `queue_caps`.

use async_trait::async_trait;
use helmsmith_kernel::store::{corrupt, parse_id, Store, StoreError};
use helmsmith_protocol::ids::{AgentId, GroupId};
use helmsmith_protocol::queue::{QueueCap, QueueGroup};
use sqlx::Row;

/// The store's queue groups and caps.
#[async_trait]
pub trait QueueGroupRows {
    /// Every group, by rank then id; a row that does not read is left out,
    /// warned about by class.
    async fn queue_group_rows(&self) -> Result<Vec<QueueGroup>, StoreError>;
    /// Every cap, by name.
    async fn queue_cap_rows(&self) -> Result<Vec<QueueCap>, StoreError>;
    /// Writes `group`, replacing a row of its id, when the groups stay at
    /// most `max`: `false` when a new one would pass it, and nothing is
    /// written.
    async fn put_queue_group_row(&self, group: &QueueGroup, max: usize)
        -> Result<bool, StoreError>;
    /// Removes group `id`'s row.
    async fn remove_queue_group_row(&self, id: GroupId) -> Result<(), StoreError>;
    /// Writes `cap`, replacing a row of its name, when the caps stay at most
    /// `max`: `false` when a new one would pass it.
    async fn put_queue_cap_row(&self, cap: &QueueCap, max: usize) -> Result<bool, StoreError>;
    /// Removes cap `name`'s row; groups that name it are left uncapped.
    async fn remove_queue_cap_row(&self, name: &str) -> Result<(), StoreError>;
    /// The agent and group of every intent that has both.
    async fn grouped_agents(&self) -> Result<Vec<(AgentId, GroupId)>, StoreError>;
}

#[async_trait]
impl QueueGroupRows for Store {
    async fn queue_group_rows(&self) -> Result<Vec<QueueGroup>, StoreError> {
        let rows = sqlx::query("SELECT id, rank, cap, hold FROM queue_groups ORDER BY rank, id")
            .fetch_all(self.reader())
            .await?;
        let mut groups = Vec::with_capacity(rows.len());
        for r in rows {
            let id: String = r.try_get("id")?;
            let Ok(id) = parse_id(&id) else {
                tracing::warn!("a queue group's row does not read; it is left out");
                continue;
            };
            let rank: i64 = r.try_get("rank")?;
            groups.push(QueueGroup {
                id,
                rank: u32::try_from(rank).map_err(corrupt)?,
                cap: r.try_get("cap")?,
                hold: r.try_get("hold")?,
            });
        }
        Ok(groups)
    }

    async fn queue_cap_rows(&self) -> Result<Vec<QueueCap>, StoreError> {
        let rows = sqlx::query("SELECT name, max, label FROM queue_caps ORDER BY name")
            .fetch_all(self.reader())
            .await?;
        rows.into_iter()
            .map(|r| {
                let max: i64 = r.try_get("max")?;
                Ok(QueueCap {
                    name: r.try_get("name")?,
                    max: u32::try_from(max).map_err(corrupt)?,
                    label: r.try_get("label")?,
                })
            })
            .collect()
    }

    async fn put_queue_group_row(
        &self,
        group: &QueueGroup,
        max: usize,
    ) -> Result<bool, StoreError> {
        let mut tx = self.begin_write().await?;
        let id = group.id.to_string();
        let there: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM queue_groups WHERE id = ?")
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM queue_groups")
            .fetch_one(&mut *tx)
            .await?;
        if there == 0 && usize::try_from(count).unwrap_or(usize::MAX) >= max {
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO queue_groups (id, rank, cap, hold) VALUES (?, ?, ?, ?) \
             ON CONFLICT (id) DO UPDATE SET rank = excluded.rank, cap = excluded.cap, \
             hold = excluded.hold",
        )
        .bind(&id)
        .bind(i64::from(group.rank))
        .bind(group.cap.as_deref())
        .bind(group.hold.as_deref())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn remove_queue_group_row(&self, id: GroupId) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM queue_groups WHERE id = ?")
            .bind(id.to_string())
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn put_queue_cap_row(&self, cap: &QueueCap, max: usize) -> Result<bool, StoreError> {
        let mut tx = self.begin_write().await?;
        let there: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM queue_caps WHERE name = ?")
            .bind(&cap.name)
            .fetch_one(&mut *tx)
            .await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM queue_caps")
            .fetch_one(&mut *tx)
            .await?;
        if there == 0 && usize::try_from(count).unwrap_or(usize::MAX) >= max {
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO queue_caps (name, max, label) VALUES (?, ?, ?) \
             ON CONFLICT (name) DO UPDATE SET max = excluded.max, label = excluded.label",
        )
        .bind(&cap.name)
        .bind(i64::from(cap.max))
        .bind(&cap.label)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn remove_queue_cap_row(&self, name: &str) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM queue_caps WHERE name = ?")
            .bind(name)
            .execute(self.writer())
            .await?;
        Ok(())
    }

    async fn grouped_agents(&self) -> Result<Vec<(AgentId, GroupId)>, StoreError> {
        let rows = sqlx::query(
            "SELECT agent_id, group_id FROM intents \
             WHERE agent_id IS NOT NULL AND group_id IS NOT NULL",
        )
        .fetch_all(self.reader())
        .await?;
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let agent: String = r.try_get("agent_id").ok()?;
                let group: String = r.try_get("group_id").ok()?;
                Some((parse_id(&agent).ok()?, parse_id(&group).ok()?))
            })
            .collect())
    }
}
