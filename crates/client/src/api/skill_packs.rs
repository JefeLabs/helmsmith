//! Skill pack endpoints.

use helmsmith_protocol::skill_packs::{PutSkillPacksRequest, SkillPackChoice, SkillPacks};

use super::Client;
use crate::error::ClientError;

impl Client {
    /// The runtime's skill packs and where each stands: the default
    /// catalogue until a list is sent.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 503 `skill_packs_unavailable`, or the
    /// client's own.
    pub async fn skill_packs(&self) -> Result<SkillPacks, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/skill-packs")))
            .await
    }

    /// Sends the whole list, in order, and answers it as the runtime holds
    /// it. A pack whose pin changed is not asked about yet.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 422 `invalid` (the list's first
    /// problem), 503 `skill_packs_unavailable`, or the client's own.
    pub async fn put_skill_packs(
        &self,
        packs: &[SkillPackChoice],
    ) -> Result<SkillPacks, ClientError> {
        let body = PutSkillPacksRequest {
            packs: packs.to_vec(),
        };
        self.fetch_mutation(self.http.put(self.url("/v1/skill-packs")).json(&body))
            .await
    }
}
