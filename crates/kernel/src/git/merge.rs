//! A step's work merged into a run's working copy, under the guarded read of
//! [`super::agent_folder`]: the copy's folders from its record, no hook, no
//! attribute, filter or merge driver of the repository, nothing fetched.

use super::agent_folder::{without_gitlinks, ContentGit, CopyRecord};
use super::GitError;

/// Whether the index of the copy `record` names holds a gitlink (a nested
/// repository), listed under the guard from the record's folders. A copy
/// the guard will not read, or whose index cannot be listed, is taken as
/// holding one: nothing of it could be merged safely.
///
/// # Errors
///
/// `TimedOut`, `NotInstalled`, `Io`.
pub async fn has_gitlinks(record: &CopyRecord) -> Result<bool, GitError> {
    let content = ContentGit::Guarded(record.clone());
    let guard = match content.guard(&record.work_tree, &record.work_tree).await {
        Ok(Some(guard)) => guard,
        Err(e @ (GitError::TimedOut | GitError::NotInstalled | GitError::Io(_))) => return Err(e),
        Ok(None) | Err(_) => return Ok(true),
    };
    Ok(!without_gitlinks(record, &guard).await?)
}
