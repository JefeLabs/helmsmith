use smithagents_core::agent_files::{
    AgentChanges, ChangesListing, CopyChanges, CopyState, FolderListing,
};

use super::*;
use crate::agent_files::{list_changes_of, list_folder_of, FilesRefusal};
use crate::git::GitError;
use crate::paths::repo_folder_name;

// ------------------------------------------------------- the agent's folder
//
// One folder of an agent's folder, and what its branch changes, read by the daemon the agent
// runs on. These handlers log nothing: a path, a name, a branch and what a folder holds are
// the person's own. A refusal answered with a 5xx is logged by its code alone, as every one
// is.

/// `GET /v1/agents/{id}/files?path=<rel>`: one folder of the agent's folder; `path` empty or
/// absent is the agent's folder itself. The whole read, git included, answers within the time
/// of a local git command; past it 504 `agent_files_timeout`, and a git still running is
/// killed with the read.
pub(super) async fn agent_files(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<FolderListing>, ApiError> {
    let (agent, repo) = readable_agent(&s, &id).await?;
    let path = folder_path(&uri)?;
    in_time(list_folder_of(&agent, &repo, &path))
        .await
        .map(Json)
}

/// `GET /v1/agents/{id}/changes`: what each of the agent's working copies changes since it
/// left its base, in the order of its `working_copies`. The one copy of an agent with no set
/// is its folder, counted against its intent's base branch, else the repository's default
/// branch. A repository added without source control answers `git: false` and runs no git. In
/// time as [`agent_files`].
pub(super) async fn agent_changes(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<AgentChanges>, ApiError> {
    let (agent, repo) = readable_agent(&s, &id).await?;
    let listing = if repo.is_plain() {
        ChangesListing::plain()
    } else {
        // An intent the store no longer has reads as no intent.
        let intent = match agent.intent_id {
            Some(intent) => s.store.get_intent(intent).await?,
            None => None,
        };
        let base = crate::hosts::base_branch(intent.as_ref(), &repo);
        in_time(list_changes_of(&agent, &repo, &base)).await?
    };
    let name = agent
        .working_copies
        .first()
        .map_or_else(|| repo_folder_name(&repo.path), |copy| copy.name.clone());
    Ok(Json(AgentChanges {
        copies: vec![CopyChanges {
            name,
            repo_id: agent.repo_id,
            git: listing.git,
            base: listing.base,
            files: listing.files,
            truncated: listing.truncated,
            state: CopyState::Read,
        }],
    }))
}

/// Open agent `id`, whose folder the daemon reads, and its repository: an unknown agent is
/// 404 `agent_not_found`, a closed one 409 `agent_closed`, one in a container or a sandbox
/// 409 `agent_files_unavailable`.
async fn readable_agent(s: &AppState, id: &str) -> Result<(Agent, Repo), ApiError> {
    let id = agent_id(id)?;
    let agent = s.service.open_agent(id).await?;
    if !agent.folder_is_readable() {
        return Err(ServiceError::AgentFiles(FilesRefusal::Unavailable).into());
    }
    let repo = s
        .store
        .get_repo(agent.repo_id)
        .await?
        .ok_or(ServiceError::RepoNotFound)?;
    Ok((agent, repo))
}

/// `read`'s answer within the time of a local git command. Past it, or when git itself ran
/// out of time, 504 `agent_files_timeout`; the read is dropped, and a git still running with
/// it.
async fn in_time<T>(read: impl Future<Output = Result<T, ServiceError>>) -> Result<T, ApiError> {
    match tokio::time::timeout(git::local_timeout(), read).await {
        Ok(Ok(answer)) => Ok(answer),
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
