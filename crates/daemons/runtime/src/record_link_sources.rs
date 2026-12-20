//! What a record's links are read from in the daemon: its store, which
//! holds the operations', intents', agents' and repositories' rows.

use async_trait::async_trait;
use helmsmith_protocol::agent::{Agent, Repo};
use helmsmith_protocol::ids::{AgentId, IntentId, RepoId};
use helmsmith_protocol::plugin::RecordRef;

use crate::agents::rows::agents::AgentRows;
use crate::intents::rows::intents::IntentRows;
use crate::operations::rows::operations::OperationRows;
use crate::record_links::RecordLinkSources;
use crate::repositories::rows::repos::RepoRows;
use crate::store::{Store, StoreError};

/// The daemon's store, read as a record's [`RecordLinkSources`].
#[derive(Clone)]
pub struct StoreLinkSources(pub Store);

#[async_trait]
impl RecordLinkSources for StoreLinkSources {
    async fn calls_on_record(
        &self,
        record: &RecordRef,
        limit: u32,
    ) -> Result<(Vec<AgentId>, Vec<IntentId>), StoreError> {
        self.0.calls_on_record(record, limit).await
    }

    async fn intents_from_record(
        &self,
        record: &RecordRef,
        limit: u32,
    ) -> Result<Vec<IntentId>, StoreError> {
        self.0.intents_from_record(record, limit).await
    }

    async fn newest_intents(
        &self,
        ids: &[IntentId],
        limit: u32,
    ) -> Result<Vec<IntentId>, StoreError> {
        IntentRows::newest_intents(&self.0, ids, limit).await
    }

    async fn list_agents(&self, include_closed: bool) -> Result<Vec<Agent>, StoreError> {
        self.0.list_agents(include_closed).await
    }

    async fn get_repo(&self, id: RepoId) -> Result<Option<Repo>, StoreError> {
        self.0.get_repo(id).await
    }
}
