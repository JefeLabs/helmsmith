//! Skill pack endpoints.

use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::skill_packs::{
    FetchSkillPacksRequest, PackTags, PackTagsRequest, PutSkillPacksRequest, SkillCatalog,
    SkillPackChoice, SkillPacks,
};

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

    /// Gives the person's answer to the fetch question, for the exact pins
    /// it showed. The daemon answers at once; each fetch ends later, with
    /// `skill_packs_updated`.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 409 `not_approved` (the list changed
    /// since the question was shown), 503 `skill_packs_unavailable`, or the
    /// client's own.
    pub async fn answer_skill_packs(
        &self,
        req: &FetchSkillPacksRequest,
    ) -> Result<SkillPacks, ClientError> {
        self.fetch_mutation(self.http.post(self.url("/v1/skill-packs/fetch")).json(req))
            .await
    }

    /// The tags at a pack's address that a pin can take, newest first.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 422 `invalid` (a refused address),
    /// 502 `tags_failed`, 503 `skill_packs_unavailable`, or the client's own.
    pub async fn skill_pack_tags(&self, address: &str) -> Result<PackTags, ClientError> {
        let body = PackTagsRequest {
            address: address.to_owned(),
        };
        self.fetch_mutation(self.http.post(self.url("/v1/skill-packs/tags")).json(&body))
            .await
    }

    /// Every pack of the list, in order, with what it holds: its
    /// description and its skills' names, descriptions and the roles whose
    /// skills resolve to each. A pack that is off or not fetched here is
    /// answered unread.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 503 `skill_packs_unavailable`, 504
    /// `skill_packs_timeout`, a 404 from a daemon older than the route, or
    /// the client's own.
    pub async fn skill_catalog(&self) -> Result<SkillCatalog, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/skill-packs/skills")))
            .await
    }

    /// The `SKILL.md` of skill `skill` in pack `pack`, as the catalogue
    /// lists both: each value of the runtime's Claude Code agent environment
    /// masked and cut as an agent's document is, or a binary file's size.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 400 `bad_request`, 404
    /// `skill_not_found`, 409 `agent_env_unresolved` or `program_held`, 503
    /// `skill_packs_unavailable`, 504 `skill_packs_timeout`, or the client's
    /// own.
    pub async fn skill_text(&self, pack: &str, skill: &str) -> Result<FileText, ClientError> {
        let url = self.segments_url(
            "/v1/skill-packs/skill-text",
            &[],
            &[("pack", pack), ("skill", skill)],
        )?;
        self.fetch_read(self.http.get(url)).await
    }
}
