use smithagents_core::agent_files::FolderListing;

use super::*;
use crate::agent_files::{list_folder_of, FilesRefusal};
use crate::git::GitError;

// ------------------------------------------------------- the agent's folder
//
// One folder of an agent's folder, read by the daemon the agent runs on. This handler logs
// nothing: a path, a name and what a folder holds are the person's own. A refusal answered
// with a 5xx is logged by its code alone, as every one is.

/// `GET /v1/agents/{id}/files?path=<rel>`: one folder of the agent's folder; `path` empty or
/// absent is the agent's folder itself. The whole read, git included, answers within the time
/// of a local git command; past it 504 `agent_files_timeout`, and a git still running is
/// killed with the read.
pub(super) async fn agent_files(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<FolderListing>, ApiError> {
    let id = agent_id(&id)?;
    let agent = s.service.open_agent(id).await?;
    if !agent.folder_is_readable() {
        return Err(ServiceError::AgentFiles(FilesRefusal::Unavailable).into());
    }
    let repo = s
        .store
        .get_repo(agent.repo_id)
        .await?
        .ok_or(ServiceError::RepoNotFound)?;
    let path = folder_path(&uri)?;
    match tokio::time::timeout(git::local_timeout(), list_folder_of(&agent, &repo, &path)).await {
        Ok(Ok(listing)) => Ok(Json(listing)),
        Ok(Err(ServiceError::Git(GitError::TimedOut))) | Err(_) => {
            Err(ServiceError::AgentFiles(FilesRefusal::TimedOut).into())
        }
        Ok(Err(e)) => Err(e.into()),
    }
}

/// The query's `path`, at most once; empty when it is absent. A key it does not know is
/// passed over.
fn folder_path(uri: &Uri) -> Result<String, ApiError> {
    let mut path = None;
    for (key, value) in query_pairs(uri, "")? {
        if key == "path" {
            once(&mut path, value)?;
        }
    }
    Ok(path.unwrap_or_default())
}
