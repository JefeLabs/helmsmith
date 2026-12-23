use std::future::Future;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::Uri;
use axum::routing::get;
use axum::{Json, Router};
use helmsmith_contracts::secret::agent_env::AgentEnv;
use helmsmith_kernel::mask::Masker;
use helmsmith_protocol::agent::{Agent, Isolation, Repo};
use helmsmith_protocol::agent_files::{
    AgentChanges, FileDiff, FileText, FolderListing, MAX_FILE_TEXT,
};
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::intent::Intent;
use std::sync::Arc;

use super::agents::AgentRoutes;
use crate::agent_files::{
    changes_of, diff_sides, invalid_path, list_folder_of, open_text, text_of, CopyToRead, CopyWork,
    FilesRefusal, OpenedFile,
};
use crate::ServiceError;
use helmsmith_kernel::git;
use helmsmith_kernel::http::{agent_id, once, query_pairs, ApiError, ApiPath};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use helmsmith_protocol::ids::RepoId;

use crate::rows::agents::AgentRows as _;
use crate::rows::working_copies::{unit_of, CopyRow, WorkingCopyRows};
use helmsmith_kernel::git::{ContentGit, CopyRecord, GitError};
use helmsmith_kernel::paths::{repo_folder_name, UnitKey};
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_repositories_service::rows::repos::RepoRows;

/// The intents' rows an agent's folder's routes read: the intent an agent
/// works on, for its base branch. The runtime gives them from the store.
#[async_trait]
pub trait AgentIntents: Send + Sync {
    /// The intent of `id`, when it is stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn get_intent(&self, id: IntentId) -> Result<Option<Intent>, StoreError>;
}

/// What an agent's folder's reads ask: the store, and the intents' rows.
pub struct FolderReads<'a> {
    pub store: &'a Store,
    pub intents: &'a dyn AgentIntents,
}

impl AgentRoutes {
    /// What this state's reads of an agent's folder ask.
    fn reads(&self) -> FolderReads<'_> {
        FolderReads {
            store: &self.store,
            intents: &*self.intents,
        }
    }
}

/// What an agent's copies hold that is not pushed or merged, open or closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentWork {
    /// A copy has an uncommitted change, or a commit reachable neither from a remote-tracking
    /// ref nor from its base's tip.
    Waiting,
    /// Every copy is neither, or gone; or a container agent that delivered.
    Clean,
    /// A copy could not be read, or not in its time; or the daemon does not read the agent's
    /// folder (a sandbox the changes route refuses, a container agent that did not deliver).
    Unread,
    /// A repository added without source control: its work is in the person's own folder.
    LeftOut,
}

/// What agent `id`'s copies hold that is not pushed or merged, open or closed, read as the
/// changes route reads them (the same copies, bases, guard rules and time per copy), from
/// local refs only. An agent or repository the store no longer has, or a store that cannot
/// answer, reads `Unread`. Nothing is logged but the agent's id and the answer's class.
pub async fn work_of(reads: &FolderReads<'_>, id: AgentId) -> AgentWork {
    let work = work_read(reads, id).await;
    tracing::debug!(agent_id = %id, work = ?work, "an agent's work read");
    work
}

async fn work_read(reads: &FolderReads<'_>, id: AgentId) -> AgentWork {
    let Ok(Some(agent)) = reads.store.get_agent(id).await else {
        return AgentWork::Unread;
    };
    let Ok(Some(repo)) = reads.store.get_repo(agent.repo_id).await else {
        return AgentWork::Unread;
    };
    if agent.isolation == Isolation::Container {
        return if agent.delivery.is_some() {
            AgentWork::Clean
        } else {
            AgentWork::Unread
        };
    }
    if repo.is_plain() && !agent.has_set {
        return AgentWork::LeftOut;
    }
    if !agent.folder_is_readable() {
        return AgentWork::Unread;
    }
    let copies = if agent.has_set {
        set_copies(reads, &agent).await
    } else {
        own_copy(reads, &agent, &repo).await.map(|copy| vec![copy])
    };
    let Ok(copies) = copies else {
        return AgentWork::Unread;
    };
    let read = futures::future::join_all(copies.iter().map(crate::agent_files::copy_work)).await;
    if read.contains(&CopyWork::Waiting) {
        AgentWork::Waiting
    } else if read.contains(&CopyWork::Unread) {
        AgentWork::Unread
    } else {
        AgentWork::Clean
    }
}

/// An agent's folder's routes.
pub fn routes(state: AgentRoutes) -> Router {
    Router::new()
        .route("/v1/agents/{id}/files", get(agent_files))
        .route("/v1/agents/{id}/file", get(agent_file))
        .route("/v1/agents/{id}/diff", get(agent_diff))
        .route("/v1/agents/{id}/changes", get(agent_changes))
        .with_state(state)
}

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
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<FolderListing>, ApiError> {
    let (agent, repo) = readable_agent(&s, &id).await?;
    let path = folder_path(&uri)?;
    let content = folder_content(&s.reads(), &agent, &path).await?;
    in_time(list_folder_of(&agent, &repo, &path, &content))
        .await
        .map(Json)
}

/// `GET /v1/agents/{id}/file?path=<rel>`: one file of the agent's folder, `path` given once
/// and not empty. Opened first, never through a link and only a regular file; a file whose
/// first bytes hold a NUL answers its size alone, and nothing of the agent's environment is
/// read for it, nor for a path refused. Then the agent's masker ([`AgentService::masker_of`],
/// outside the read's time, as a turn's start resolves it), and the file's start read with
/// room for a value cut by [`MAX_FILE_TEXT`]: masked whole, then cut. No log line holds the
/// path.
///
/// [`AgentService::masker_of`]: crate::AgentService::masker_of
pub(super) async fn agent_file(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<FileText>, ApiError> {
    let (agent, _) = readable_agent(&s, &id).await?;
    let path = folder_path(&uri)?;
    if path.is_empty() {
        return Err(invalid_path().into());
    }
    let open = match in_time(open_text(&agent, &path)).await? {
        OpenedFile::Binary { size } => return Ok(Json(FileText::Binary { size })),
        OpenedFile::Text(open) => open,
    };
    let masker = s.service.masker_of(&agent).await?;
    let limit = MAX_FILE_TEXT.saturating_add(masker.longest());
    let asked = u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX);
    let read = in_time(open.read(asked)).await?;
    let whole = read.len() <= limit;
    let read = read.get(..limit).unwrap_or(&read);
    Ok(Json(text_of(read, whole, &masker)))
}

/// `GET /v1/agents/{id}/diff?copy=<name>&path=<rel>[&from=<rel>]`: both sides of one changed
/// file of one working copy, each key given once. `copy` names one of the copies the changes
/// route reads, under source control; `path` (and `from`, a renamed file's path before) is
/// relative to it. Both sides are checked and probed first; the agent's masker
/// ([`AgentService::masker_of`]) is asked only when a side is text, outside the read's time.
/// Each text side is masked whole, then cut. No log line holds a path or a copy's name.
///
/// [`AgentService::masker_of`]: crate::AgentService::masker_of
pub(super) async fn agent_diff(
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<FileDiff>, ApiError> {
    let (agent, repo) = readable_agent(&s, &id).await?;
    let asked = diff_query(&uri)?;
    let copies = if agent.has_set {
        set_copies(&s.reads(), &agent).await?
    } else {
        vec![own_copy(&s.reads(), &agent, &repo).await?]
    };
    let copy = copies
        .into_iter()
        .find(|copy| copy.name == asked.copy)
        .ok_or_else(invalid_path)?;
    let sides = in_time(diff_sides(copy, &asked.path, asked.from.as_deref())).await?;
    let masker = if sides.needs_masker() {
        s.service.masker_of(&agent).await?
    } else {
        Arc::new(Masker::new(&AgentEnv::default()))
    };
    in_time(sides.read(&masker)).await.map(Json)
}

/// The diff route's query: each key at most once, `copy` and `path` empty when absent (and so
/// refused), and a key it does not know passed over.
struct DiffQuery {
    copy: String,
    path: String,
    from: Option<String>,
}

fn diff_query(uri: &Uri) -> Result<DiffQuery, ApiError> {
    let (mut copy, mut path, mut from) = (None, None, None);
    for (key, value) in query_pairs(uri, "")? {
        match key.as_str() {
            "copy" => once(&mut copy, value)?,
            "path" => once(&mut path, value)?,
            "from" => once(&mut from, value)?,
            _ => {}
        }
    }
    Ok(DiffQuery {
        copy: copy.unwrap_or_default(),
        path: path.unwrap_or_default(),
        from,
    })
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
    State(s): State<AgentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<AgentChanges>, ApiError> {
    let (agent, repo) = readable_agent(&s, &id).await?;
    let copies = if agent.has_set {
        set_copies(&s.reads(), &agent).await?
    } else {
        vec![own_copy(&s.reads(), &agent, &repo).await?]
    };
    Ok(Json(changes_of(agent.id, copies).await?))
}

/// The unit of `agent` when the daemon's git guards its copies: an agent with a set whose
/// unit any agent row that ran in a sandbox (of any kind) or in a container belongs to, open
/// or closed, or any of whose copy rows is marked as cut from, or checked out on, a branch
/// such an agent may have written (either may have planted what git would run,
/// [`Store::unit_worked_in_sandbox_or_container`](helmsmith_kernel::store::Store::unit_worked_in_sandbox_or_container)).
/// `None` for any other, whose copies are `Trusted`. Asked once per request; a store that
/// cannot answer fails the request.
///
/// A sandboxed agent is never read `Trusted`: one with a set whose row names no unit (no
/// record could guard its copies) answers 409 `agent_files_unavailable`, and no git runs.
async fn guarded_unit(s: &FolderReads<'_>, agent: &Agent) -> Result<Option<UnitKey>, ApiError> {
    let Some(unit) = unit_of(agent).filter(|_| agent.has_set) else {
        if agent.sandbox.is_some() {
            return Err(ServiceError::AgentFiles(FilesRefusal::Unavailable).into());
        }
        return Ok(None);
    };
    Ok(s.store
        .unit_worked_in_sandbox_or_container(unit)
        .await?
        .then_some(unit))
}

/// How the daemon's git treats the folder `path` names for Files: `Trusted`, or, in a guarded
/// unit ([`guarded_unit`]), `Guarded` with the record of the live copy the path's first part
/// names. When no such copy has a folder here, the record names no repository and no entry,
/// so git never runs guarded there. The record's folders are found only when git runs.
async fn folder_content(
    s: &FolderReads<'_>,
    agent: &Agent,
    path: &str,
) -> Result<ContentGit, ApiError> {
    let Some(unit) = guarded_unit(s, agent).await? else {
        return Ok(ContentGit::Trusted);
    };
    let name = path.split('/').next().unwrap_or_default();
    let copy = s
        .store
        .live_copies(unit)
        .await?
        .into_iter()
        .filter(|row| row.name == name)
        .find_map(|row| Some((row.path?, row.repo_id, row.git_entry)));
    let Some((work_tree, repo_id, entry)) = copy else {
        return Ok(ContentGit::Guarded(CopyRecord {
            repository: None,
            entry: None,
            work_tree: agent.worktree_path.join(name),
        }));
    };
    let repository = s.store.get_repo(repo_id).await?.map(|repo| repo.path);
    Ok(ContentGit::Guarded(CopyRecord {
        repository,
        entry,
        work_tree,
    }))
}

/// The live copies of the unit of `agent`, which has working copies, in the set's order, each
/// against its own base, and guarded when its unit is ([`guarded_unit`]). A copy with no
/// folder of its own here (inside a sandbox) is left out, and an agent with no unit has none
/// (a sandboxed one is refused).
async fn set_copies(s: &FolderReads<'_>, agent: &Agent) -> Result<Vec<CopyToRead>, ApiError> {
    // Asked first, so a sandboxed agent with no unit is refused ([`guarded_unit`]).
    let guarded = guarded_unit(s, agent).await?.is_some();
    let Some(unit) = unit_of(agent) else {
        return Ok(Vec::new());
    };
    let rows = s.store.live_copies(unit).await?;
    let repositories = if guarded {
        Some(repositories_of(s, &rows).await?)
    } else {
        None
    };
    Ok(copies_to_read(
        &agent.worktree_path,
        rows,
        repositories.as_ref(),
    ))
}

/// The folder each repository of `rows` is registered at, by its id; one the store no longer
/// has is left out.
async fn repositories_of(
    s: &FolderReads<'_>,
    rows: &[CopyRow],
) -> Result<HashMap<RepoId, PathBuf>, ApiError> {
    let mut folders = HashMap::new();
    for row in rows {
        if folders.contains_key(&row.repo_id) {
            continue;
        }
        if let Some(repo) = s.store.get_repo(row.repo_id).await? {
            folders.insert(row.repo_id, repo.path);
        }
    }
    Ok(folders)
}

/// The copies of `rows`, the live copies of a unit whose agent's folder is `agent_folder`, to
/// read: in their order, each opened from that folder by its name, against its own base, and
/// with no row that has no folder of its own here. With `repositories` (the folder each
/// repository is registered at), each is `Guarded` with its row's record; else `Trusted`.
fn copies_to_read(
    agent_folder: &Path,
    rows: Vec<CopyRow>,
    repositories: Option<&HashMap<RepoId, PathBuf>>,
) -> Vec<CopyToRead> {
    rows.into_iter()
        .filter_map(|row| {
            let folder = row.path?;
            let content = match repositories {
                Some(repositories) => ContentGit::Guarded(CopyRecord {
                    repository: repositories.get(&row.repo_id).cloned(),
                    entry: row.git_entry,
                    work_tree: folder.clone(),
                }),
                None => ContentGit::Trusted,
            };
            Some(CopyToRead {
                folder,
                within: Some(agent_folder.to_path_buf()),
                name: row.name,
                repo_id: row.repo_id,
                base: Some(row.base),
                git: true,
                content,
            })
        })
        .collect()
}

/// The one copy of `agent`, which has no working copies: its folder, named as its
/// `working_copies` names it, counted against its intent's base branch, else the
/// repository's default branch; with no base and no git for a repository added without
/// source control.
async fn own_copy(s: &FolderReads<'_>, agent: &Agent, repo: &Repo) -> Result<CopyToRead, ApiError> {
    let base = if repo.is_plain() {
        None
    } else {
        // An intent the store no longer has reads as no intent.
        let intent = match agent.intent_id {
            Some(intent) => s.intents.get_intent(intent).await?,
            None => None,
        };
        Some(helmsmith_repositories_service::base_branch(
            intent.as_ref(),
            repo,
        ))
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
        content: ContentGit::Trusted,
    })
}

/// Open agent `id`, whose folder the daemon reads, and its repository: an unknown agent is
/// 404 `agent_not_found`, a closed one 409 `agent_closed`, one whose folder the daemon does
/// not read ([`Agent::folder_is_readable`]: one in a container, or in a sandbox unless it is
/// a Strands Box worktree agent with a set) 409 `agent_files_unavailable`. A Strands Box
/// agent's own row guards its unit ([`guarded_unit`]), so its copies are read `Guarded`.
async fn readable_agent(s: &AgentRoutes, id: &str) -> Result<(Agent, Repo), ApiError> {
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
    use chrono::Utc;
    use helmsmith_protocol::ids::{WorkSessionId, WorkingCopyId};

    use super::*;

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
            kept: None,
            start_commit: None,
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

        let copies = copies_to_read(folder, rows, None);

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
        assert!(copies
            .iter()
            .all(|copy| copy.content == ContentGit::Trusted));
    }

    #[test]
    fn a_guarded_copy_is_read_with_its_own_row_s_record() {
        let folder = Path::new("/path/to/worktree");
        let web = CopyRow {
            git_entry: Some("shop-web1".into()),
            ..row("shop-web", Some(folder.join("shop-web")), 0)
        };
        let api = row("shop-api", Some(folder.join("shop-api")), 1);
        let registered = PathBuf::from("/path/to/shop-web");
        let repositories = HashMap::from([(web.repo_id, registered.clone())]);

        let copies = copies_to_read(folder, vec![web, api], Some(&repositories));

        let records: Vec<&ContentGit> = copies.iter().map(|copy| &copy.content).collect();
        assert_eq!(
            records,
            [
                &ContentGit::Guarded(CopyRecord {
                    repository: Some(registered),
                    entry: Some("shop-web1".into()),
                    work_tree: folder.join("shop-web"),
                }),
                // A repository the store no longer has, and no entry: never read.
                &ContentGit::Guarded(CopyRecord {
                    repository: None,
                    entry: None,
                    work_tree: folder.join("shop-api"),
                }),
            ]
        );
    }
}
