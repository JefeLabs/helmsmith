//! A step's work merged into a run's integration copy: the step branch's tip,
//! checked to hold no commit that is not the run's own, then merged under
//! the repository's git lock with the kernel's guarded merge.

use std::sync::atomic::Ordering;

use helmsmith_kernel::git::{self, CopyRecord, MergeOutcome};
use helmsmith_kernel::paths::UnitKey;
use helmsmith_protocol::ids::RepoId;
use helmsmith_repositories_service::rows::repos::RepoRows;

use super::{AgentService, ServiceError};
use crate::rows::working_copies::WorkingCopyRows;

/// What [`AgentService::merge_step_branch`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeAnswer {
    /// The merge commit made.
    Merged,
    /// The commit was in the run's branch already: nothing to do.
    Nothing,
    /// The same lines changed: aborted, the copy as it was.
    Conflict,
    /// The integration copy has changes that are not committed.
    NotClean,
    /// A merge the daemon did not start is in progress in the copy.
    Unfinished,
    /// The step's branch holds a commit `origin` has not got that is not the
    /// run's own.
    NotOwn,
    /// The guard refused, or there is no copy to merge into.
    NotGuarded,
    /// The repository has no git identity for the merge commit.
    NoIdentity,
}

impl AgentService {
    /// Merges `from` (a full commit id: the step branch's tip, read with
    /// `branch_tip`) into the live copy of `into`'s unit in `repo`, under
    /// `repo`'s git lock: first `unpublished_not_own(root, from, <the copy's
    /// branch tip>, own, own_copies)` (`NotOwn`; `own_copies` the git entry
    /// and folder of each of the run's own live copies, as recorded), then `merge_into_copy`. A merge left
    /// unfinished is aborted, and the merge made again, only when it is a
    /// merge of this very commit on the run's tip read under the lock (a
    /// merge cut short); any other is left as it is (`Unfinished`).
    ///
    /// # Errors
    ///
    /// The store's; git's `TimedOut`, `NotInstalled`, `Io`, `Failed`.
    pub async fn merge_step_branch(
        &self,
        into: UnitKey,
        repo: RepoId,
        from: &str,
        message: &str,
        own: &[String],
        own_copies: &[(String, std::path::PathBuf)],
    ) -> Result<MergeAnswer, ServiceError> {
        let store = &self.inner.store;
        let Some(copy) = store
            .live_copies(into)
            .await?
            .into_iter()
            .find(|copy| copy.repo_id == repo)
        else {
            return Ok(MergeAnswer::NotGuarded);
        };
        let (Some(registered), Some(work_tree)) = (store.get_repo(repo).await?, copy.path.clone())
        else {
            return Ok(MergeAnswer::NotGuarded);
        };
        let record = CopyRecord {
            repository: Some(registered.path.clone()),
            entry: copy.git_entry.clone(),
            work_tree,
        };
        let lock = self.inner.repo_coord.git_lock_of(&registered);
        tokio::pin!(lock);
        let _git = tokio::select! {
            biased;
            held = &mut lock => held,
            () = std::future::ready(()) => {
                self.inner.git_lock_waits.fetch_add(1, Ordering::SeqCst);
                lock.await
            }
        };
        let root = registered.path.as_path();
        let Some(run_tip) = git::branch_tip(root, &copy.branch).await? else {
            return Ok(MergeAnswer::NotGuarded);
        };
        let own: Vec<&str> = own.iter().map(String::as_str).collect();
        let own_copies: Vec<(&str, &std::path::Path)> = own_copies
            .iter()
            .map(|(entry, folder)| (entry.as_str(), folder.as_path()))
            .collect();
        if git::unpublished_not_own(root, from, Some(&run_tip), &own, &own_copies).await? {
            return Ok(MergeAnswer::NotOwn);
        }
        let mut outcome = git::merge_into_copy(&record, from, message).await?;
        if outcome == MergeOutcome::Unfinished && git::abort_merge(&record, &run_tip, from).await? {
            outcome = git::merge_into_copy(&record, from, message).await?;
        }
        Ok(match outcome {
            MergeOutcome::Merged { .. } => MergeAnswer::Merged,
            MergeOutcome::AlreadyIn => MergeAnswer::Nothing,
            MergeOutcome::Conflict => MergeAnswer::Conflict,
            MergeOutcome::NotClean => MergeAnswer::NotClean,
            MergeOutcome::Unfinished => MergeAnswer::Unfinished,
            MergeOutcome::NotGuarded => MergeAnswer::NotGuarded,
            MergeOutcome::NoIdentity => MergeAnswer::NoIdentity,
        })
    }

    /// Holds `repo`'s git lock, as a merge or a working copy's making does,
    /// until the guard is dropped.
    #[cfg(feature = "test-util")]
    pub async fn hold_git_lock(
        &self,
        repo: &helmsmith_protocol::agent::Repo,
    ) -> Option<helmsmith_kernel::repo_lock::RepoGuard> {
        self.inner.repo_coord.git_lock_of(repo).await
    }

    /// How many `merge_step_branch` calls found the repository's git lock
    /// held and waited for it.
    #[cfg(feature = "test-util")]
    pub fn git_lock_waits(&self) -> usize {
        self.inner.git_lock_waits.load(Ordering::SeqCst)
    }
}
