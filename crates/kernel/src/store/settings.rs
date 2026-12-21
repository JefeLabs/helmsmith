//! Key-value settings persistence.

use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::prompt_operation::{OperationCaps, DEFAULT_RECORD_CAP, DEFAULT_RUN_CAP};

use super::{corrupt, Store, StoreError};

/// Settings key of this daemon's [`OperationCaps`].
pub(crate) const OPERATION_CAPS_KEY: &str = "operation_caps";

/// Settings key of [`AgentDefaults`].
pub const AGENT_DEFAULTS_KEY: &str = "agent_defaults";

/// Settings key of the count of closes that left a container agent's volumes
/// to the start's sweep.
pub(crate) const CONTAINER_SWEEP_OWED_KEY: &str = "container_sweep_owed";

/// Stores `json` under `key`, replacing what was there: the one statement of
/// [`Store::set_setting`] and of the agents' store's
/// `set_setting_forgetting_sessions`, which runs it inside its
/// transaction.
///
/// # Errors
///
/// Returns [`StoreError::Sqlx`] if the statement fails.
pub async fn upsert_setting_in(
    conn: &mut sqlx::SqliteConnection,
    key: &str,
    json: String,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO settings (key, value_json) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
    )
    .bind(key)
    .bind(json)
    .execute(conn)
    .await?;
    Ok(())
}

impl Store {
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] if reading or
    /// deserializing fails.
    pub async fn get_setting<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, StoreError> {
        let v: Option<String> = sqlx::query_scalar("SELECT value_json FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(self.state.reader())
            .await?;
        v.map(|s| serde_json::from_str(&s).map_err(corrupt))
            .transpose()
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] if serializing
    /// or writing fails.
    pub async fn set_setting<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> Result<(), StoreError> {
        let json = serde_json::to_string(value).map_err(corrupt)?;
        let mut conn = self.state.writer().acquire().await?;
        upsert_setting_in(&mut conn, key, json).await
    }

    /// A close of a container agent could not remove its volumes: the next
    /// start's sweep is owed. A count, so a close that happens while a sweep
    /// runs is not forgotten when that sweep clears what it read.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] if writing fails.
    pub async fn owe_container_sweep(&self) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO settings (key, value_json) VALUES (?, '1') \
             ON CONFLICT(key) DO UPDATE SET value_json = CAST(value_json AS INTEGER) + 1",
        )
        .bind(CONTAINER_SWEEP_OWED_KEY)
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    /// How many closes owe the start's sweep; 0 when none does.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] if reading or
    /// deserializing fails.
    pub async fn container_sweep_owed(&self) -> Result<u64, StoreError> {
        Ok(self
            .get_setting::<u64>(CONTAINER_SWEEP_OWED_KEY)
            .await?
            .unwrap_or(0))
    }

    /// Clears what a full sweep read, in one statement: nothing when a close
    /// owed again since (the count is no longer `read`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] if writing fails.
    pub async fn clear_container_sweep_owed(&self, read: u64) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM settings WHERE key = ? AND value_json = ?")
            .bind(CONTAINER_SWEEP_OWED_KEY)
            .bind(read.to_string())
            .execute(self.state.writer())
            .await?;
        Ok(())
    }

    /// The caps' defaults of this daemon: 2,000 records and 5 runs with
    /// nothing stored. A stored zero reads as no limit, as the queue limit's
    /// does.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] if reading or
    /// deserializing fails.
    pub async fn operation_caps(&self) -> Result<OperationCaps, StoreError> {
        let stored: Option<OperationCaps> = self.get_setting(OPERATION_CAPS_KEY).await?;
        Ok(stored.map_or(
            OperationCaps {
                record_cap: Some(DEFAULT_RECORD_CAP),
                run_cap: Some(DEFAULT_RUN_CAP),
            },
            |caps| OperationCaps {
                record_cap: caps.record_cap.filter(|&n| n > 0),
                run_cap: caps.run_cap.filter(|&n| n > 0),
            },
        ))
    }

    /// Stores the caps' defaults as given; the bounds are the route's to
    /// check.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] if serializing
    /// or writing fails.
    pub async fn set_operation_caps(&self, caps: &OperationCaps) -> Result<(), StoreError> {
        self.set_setting(OPERATION_CAPS_KEY, caps).await
    }

    /// Reads the stored [`AgentDefaults`], normalizing zero limits/queue_limit to off.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] if reading or
    /// deserializing fails.
    pub async fn agent_defaults(&self) -> Result<AgentDefaults, StoreError> {
        let stored: Option<AgentDefaults> = self.get_setting(AGENT_DEFAULTS_KEY).await?;
        let stored = stored.unwrap_or_default();
        Ok(AgentDefaults {
            queue_limit: stored.queue_limit.filter(|&n| n > 0),
            limits: stored.limits.without_zeros(),
            program: stored.program,
            programs: stored.programs,
            isolation: stored.isolation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn settings_round_trip() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), None);
        store.set_setting("limit", &3u32).await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), Some(3));
        store.set_setting("limit", &5u32).await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), Some(5));
    }

    #[tokio::test]
    async fn a_sweep_owed_is_counted_and_cleared_only_at_the_number_it_read() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(store.container_sweep_owed().await.unwrap(), 0);
        store.owe_container_sweep().await.unwrap();
        let read = store.container_sweep_owed().await.unwrap();
        assert_eq!(read, 1);
        // A close owes again while the sweep runs: its clear must not forget that.
        store.owe_container_sweep().await.unwrap();
        store.clear_container_sweep_owed(read).await.unwrap();
        assert_eq!(store.container_sweep_owed().await.unwrap(), 2);
        store.clear_container_sweep_owed(2).await.unwrap();
        assert_eq!(store.container_sweep_owed().await.unwrap(), 0);
        // A mark that is not a number reads as an error, not as "not owed".
        store
            .set_setting(CONTAINER_SWEEP_OWED_KEY, &"x")
            .await
            .unwrap();
        assert!(store.container_sweep_owed().await.is_err());
    }
}
