//! A step agent closed at its run's end, only when its work is merged: every
//! live copy of its unit settled and its branch tip in the run's branch.

use helmsmith_kernel::git::{self, CopyRecord};
use helmsmith_kernel::paths::UnitKey;
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::parts::NoticeSeverity;
use helmsmith_repositories_service::rows::repos::RepoRows;

use super::{AgentService, ServiceError};
use crate::rows::working_copies::{CopyRow, WorkingCopyRows};

/// What [`AgentService::close_if_merged`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAnswer {
    Closed,
    /// Its work is not all merged, or could not be read: it stays open.
    Kept,
}

impl AgentService {
    /// Closes `agent` when every live copy of its unit is settled (no change
    /// that is not committed, no merge under way, by the guarded status) and
    /// its branch tip is in `into` in its repository; then its chat gains the
    /// line `line`. Otherwise `Kept`, and nothing changes.
    ///
    /// # Errors
    ///
    /// `agent_not_found`, `agent_closed`, `turn_in_progress`; the store's.
    pub async fn close_if_merged(
        &self,
        agent: AgentId,
        into: &str,
        line: &str,
    ) -> Result<CloseAnswer, ServiceError> {
        let read = self.open_agent(agent).await?;
        if self.turn_in_flight(agent) {
            return Err(ServiceError::TurnInProgress);
        }
        let Some(intent) = read.intent_id else {
            return Ok(CloseAnswer::Kept);
        };
        for copy in self
            .inner
            .store
            .live_copies(UnitKey::Intent(intent))
            .await?
        {
            if !self.merged(&copy, into).await? {
                return Ok(CloseAnswer::Kept);
            }
        }
        self.close_agent(agent).await?;
        self.append_notice(agent, MessageId::new(), line, NoticeSeverity::Info, "flow")
            .await?;
        Ok(CloseAnswer::Closed)
    }

    /// Whether `copy` is settled and its branch's tip is in `into`, read under
    /// its repository's git lock; a copy that cannot be read is not.
    async fn merged(&self, copy: &CopyRow, into: &str) -> Result<bool, ServiceError> {
        let (Some(repo), Some(work_tree)) = (
            self.inner.store.get_repo(copy.repo_id).await?,
            copy.path.clone(),
        ) else {
            return Ok(false);
        };
        let record = CopyRecord {
            repository: Some(repo.path.clone()),
            entry: copy.git_entry.clone(),
            work_tree,
        };
        let _git = self.inner.repo_coord.git_lock_of(&repo).await;
        let root = repo.path.as_path();
        let read = async {
            if !git::copy_settled(&record).await? {
                return Ok(false);
            }
            match git::branch_tip(root, &copy.branch).await? {
                Some(tip) => git::is_merged_into(root, &tip, into).await,
                None => Ok(false),
            }
        };
        Ok(read.await.unwrap_or_else(|e: git::GitError| {
            let logged = ServiceError::Git(e).logged().into_owned();
            tracing::warn!(working_copy = %copy.id, "a working copy could not be checked: {logged}");
            false
        }))
    }
}
