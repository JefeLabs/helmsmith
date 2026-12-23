//! The group of an intent, as the artifacts service asks for it: that
//! service sits below intents, so the daemon answers for them.

use async_trait::async_trait;
use helmsmith_artifacts_service::{IntentGroup, IntentGroups};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_protocol::ids::IntentId;

/// Reads an intent's group from the store's intents. No intent carries a
/// group yet, so an intent that exists belongs to none.
pub struct RuntimeIntentGroups {
    pub store: Store,
}

#[async_trait]
impl IntentGroups for RuntimeIntentGroups {
    async fn group_of(&self, intent: IntentId) -> Result<IntentGroup, StoreError> {
        Ok(match self.store.get_intent(intent).await? {
            Some(_) => IntentGroup::NoGroup,
            None => IntentGroup::Missing,
        })
    }
}
