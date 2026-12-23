//! The routines' runs as the shared gate counts them: in the slot of 3, the
//! automatic runs starting, started with their intent still queued, or with
//! a turn in flight; in the queue limit and the spacing, every run starting;
//! in the day, every run started, by hand included.

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_kernel::store::StoreError;
use helmsmith_operations_service::OtherAutomatic;

use crate::rows::RoutineRows;
use crate::service::RoutineService;

#[async_trait]
impl OtherAutomatic for RoutineService {
    async fn in_slot(&self) -> Result<u32, StoreError> {
        let store = self.store();
        let starting = store.automatic_starting().await?;
        let queued = u32::try_from(store.started_and_queued(true).await?.len()).unwrap_or(u32::MAX);
        let mut working = 0u32;
        if let Some(parts) = self.run_parts() {
            let since = self.now() - TimeDelta::hours(24);
            for intent in store.automatic_started_intents(since).await? {
                let agent = parts.solo.intent_of(intent).await?.and_then(|i| i.agent);
                if agent.is_some_and(|a| parts.solo.turn_in_flight(a)) {
                    working = working.saturating_add(1);
                }
            }
        }
        Ok(starting.saturating_add(queued).saturating_add(working))
    }

    async fn starting(&self) -> Result<u32, StoreError> {
        self.store().runs_starting().await
    }

    async fn started_since(&self, since: DateTime<Utc>) -> Result<u32, StoreError> {
        self.store().started_since(None, since).await
    }
}
