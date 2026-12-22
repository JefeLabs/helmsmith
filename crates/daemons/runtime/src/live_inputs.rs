//! What the daemon's own live sources read from the rest of the daemon: the
//! store's agents and queue, and the limits monitor's status.

use async_trait::async_trait;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::limits::LimitsStatus;

use crate::agents::rows::agents::AgentRows;
use crate::intents::rows::intents::IntentRows;
use crate::limits::LimitsMonitor;
use crate::live::own::{InputError, RuntimeInputs};
use crate::store::Store;

/// The daemon's store and limits, as the own sources read them.
pub struct DaemonLiveInputs {
    pub store: Store,
    /// `None`: the daemon runs no limits.
    pub limits: Option<LimitsMonitor>,
}

#[async_trait]
impl RuntimeInputs for DaemonLiveInputs {
    async fn open_agents(&self) -> Result<Vec<Agent>, InputError> {
        self.store
            .list_agents(false)
            .await
            .map_err(|_| InputError("the agents could not be read"))
    }

    async fn queued(&self) -> Result<Vec<IntentId>, InputError> {
        self.store
            .queued_intents()
            .await
            .map(|intents| intents.into_iter().map(|i| i.id).collect())
            .map_err(|_| InputError("the queue could not be read"))
    }

    async fn limits(&self) -> Option<LimitsStatus> {
        match &self.limits {
            Some(limits) => limits.status().await.ok(),
            None => None,
        }
    }
}
