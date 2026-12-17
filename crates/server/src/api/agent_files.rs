use smithagents_core::agent_files::{AgentChanges, FolderListing};

use super::*;
use crate::agent_files::{changes_of, list_folder_of, CopyToRead, FilesRefusal};
use crate::git::{ContentGit, GitError};
use crate::paths::repo_folder_name;
use crate::store::{unit_of, CopyRow};

// ------------------------------------------------------- the agent's folder
//
// One folder of an agent's folder, and what each of its working copies changes, read by the
// daemon the agent runs on. Nothing here logs a path, a name, a branch or what a folder
// holds: they are the person's own. A refusal answered with a 5xx is logged by its code
// alone, as every one is, and a copy git could not read by the error's kind alone
// (`changes_of`).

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
    let content = content_git(&s, &agent).await?;
    in_time(list_folder_of(&agent, &repo, &path, content))
        .await
        .map(Json)
}

/// `GET /v1/agents/{id}/changes`: what each of the agent's working copies changes since it
/// left its base, in the order of its `working_copies`: for an agent with working copies, each
/// live copy of its unit, counted against the copy's own base; for any other, its one copy,
/// its folder, counted against its intent's base branch, else the repository's default
/// branch. A repository added without source control answers `git: false` and runs no git.
/// The copies are read at once, each within its own time ([`changes_of`]): one past it
/// answers `timed_out`, one whose folder is gone answers `gone`, one that is there but that
/// git cannot read as a working copy answers `unreadable`, and the others are still answered.
/// Only git that is not installed, or a fault of the daemon or the machine, refuses the whole
/// answer.
pub(super) async fn agent_changes(
    State(s): State<AppState>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<AgentChanges>, ApiError> {
    let (agent, repo) = readable_agent(&s, &id).await?;
    let content = content_git(&s, &agent).await?;
    let copies = if agent.has_set {
        set_copies(&s, &agent).await?
    } else {
        vec![own_copy(&s, &agent, &repo).await?]
    };
    Ok(Json(changes_of(agent.id, copies, content).await?))
}

/// How the daemon's git treats the content of `agent`'s copies: `Guarded` for an agent with
/// a set whose unit any container or Strands Box agent row belongs to, open or closed (such
/// an agent may have planted what git would run); `Trusted` for any other. Asked once per
/// request; a store that cannot answer fails the request.
async fn content_git(s: &AppState, agent: &Agent) -> Result<ContentGit, ApiError> {
    let Some(unit) = unit_of(agent).filter(|_| agent.has_set) else {
        return Ok(ContentGit::Trusted);
    };
    Ok(if s.store.unit_worked_by_boxed_agent(unit).await? {
        ContentGit::Guarded
    } else {
        ContentGit::Trusted
    })
}

/// The live copies of the unit of `agent`, which has working copies, in the set's order, each
/// against its own base. A copy with no folder of its own here (inside a sandbox) is left
/// out, and an agent with no unit has none.
async fn set_copies(s: &AppState, agent: &Agent) -> Result<Vec<CopyToRead>, ApiError> {
    let Some(unit) = unit_of(agent) else {
        return Ok(Vec::new());
    };
    let rows = s.store.live_copies(unit).await?;
    Ok(copies_to_read(&agent.worktree_path, rows))
}

/// The copies of `rows`, the live copies of a unit whose agent's folder is `agent_folder`, to
/// read: in their order, each opened from that folder by its name, against its own base, and
/// with no row that has no folder of its own here.
fn copies_to_read(agent_folder: &std::path::Path, rows: Vec<CopyRow>) -> Vec<CopyToRead> {
    rows.into_iter()
        .filter_map(|row| {
            Some(CopyToRead {
                folder: row.path?,
                within: Some(agent_folder.to_path_buf()),
                name: row.name,
                repo_id: row.repo_id,
                base: Some(row.base),
                git: true,
            })
        })
        .collect()
}

/// The one copy of `agent`, which has no working copies: its folder, named as its
/// `working_copies` names it, counted against its intent's base branch, else the
/// repository's default branch; with no base and no git for a repository added without
/// source control.
async fn own_copy(s: &AppState, agent: &Agent, repo: &Repo) -> Result<CopyToRead, ApiError> {
    let base = if repo.is_plain() {
        None
    } else {
        // An intent the store no longer has reads as no intent.
        let intent = match agent.intent_id {
            Some(intent) => s.store.get_intent(intent).await?,
            None => None,
        };
        Some(crate::hosts::base_branch(intent.as_ref(), repo))
    };
    let name = agent
        .working_copies
        .first()
        .map_or_else(|| repo_folder_name(&repo.path), |copy| copy.name.clone());
    Ok(CopyToRead {
        name,
        repo_id: agent.repo_id,
        folder: agent.worktree_path.clone(),
        within: None,
        base,
        git: !repo.is_plain(),
    })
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

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use chrono::Utc;
    use smithagents_core::ids::{RepoId, WorkSessionId, WorkingCopyId};

    use super::*;
    use crate::store::UnitKey;

    /// A live copy of a session named `name`, at `path`.
    fn row(name: &str, path: Option<PathBuf>, ord: i64) -> CopyRow {
        CopyRow {
            id: WorkingCopyId::new(),
            unit: UnitKey::Session(WorkSessionId::new()),
            repo_id: RepoId::new(),
            name: name.into(),
            path,
            branch: "agent/mercury-1a2b3c4d".into(),
            base: "main".into(),
            created_at: Utc::now(),
            last_used_at: Utc::now(),
            git_entry: None,
            ord,
            removed_at: None,
        }
    }

    #[test]
    fn a_copy_with_no_folder_here_is_left_out_and_the_others_are_read_from_the_agent_s_folder() {
        let folder = Path::new("/path/to/worktree");
        let rows = vec![
            row("shop-web", Some(folder.join("shop-web")), 0),
            row("shop-api", None, 1),
            row("shop-meta", Some(folder.join("shop-meta")), 2),
        ];

        let copies = copies_to_read(folder, rows);

        let names: Vec<&str> = copies.iter().map(|copy| copy.name.as_str()).collect();
        assert_eq!(names, ["shop-web", "shop-meta"]);
        assert!(copies
            .iter()
            .all(|copy| copy.git && copy.base.as_deref() == Some("main")));
        assert!(
            copies
                .iter()
                .all(|copy| copy.within.as_deref() == Some(folder)),
            "a copy of a set is opened from the agent's folder"
        );
    }
}
