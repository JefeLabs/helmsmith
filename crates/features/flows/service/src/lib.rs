//! Flows: the flow-spec flows a runtime keeps. With META, they are files in
//! its `flows/` folder, read from its default branch (or `origin`'s, once
//! fetched) and from a branch `flows/<id>` of each flow's own while that is
//! not merged, through git plumbing alone: the person's checkout and index
//! are never read or written, and no hook, filter or attribute runs.
//! Without META, they are files in the runtime's own folder. Each flow is
//! checked alone, with flow-spec's checks.

mod assess;
pub mod error;
mod fetch;
pub mod id;
mod meta;
mod plumbing;
mod save;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use helmsmith_feedback_service::{meta_repo, FeedbackService};
use helmsmith_flow_spec::run_table::Programs;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::paths::{ensure_private_real_dir, Paths};
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::flow::{FlowList, FlowRecord, FlowSummary, FlowsKept, UnreadableFlow};
use helmsmith_repositories_service::rows::repos::RepoRows;
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use crate::assess::{assess, Assessed};
use crate::error::{NOTHING_TO_FETCH, NO_ORIGIN};
use crate::meta::{FileAt, Version};
use crate::plumbing::MetaGit;
use crate::save::{file_of, require_revision, write_in_meta, Change};

pub use crate::error::{BranchBlock, FlowsError};
pub use crate::id::FlowId;

/// The `unreadable` line of a META git cannot read.
pub const META_UNREADABLE: &str =
    "git could not read META. Check that its folder is still a git repository.";
/// The longest a fetch may take.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(120);
/// The folder under the runtime's home where a save's temporary index is
/// made.
const TMP_FOLDER: &str = "flows-tmp";

/// The agent programs this runtime has, for what of a flow will not run
/// here.
#[async_trait::async_trait]
pub trait ProgramsHere: Send + Sync {
    async fn programs(&self) -> Programs;
}

/// A runtime with no agent program.
pub struct NoPrograms;

#[async_trait::async_trait]
impl ProgramsHere for NoPrograms {
    async fn programs(&self) -> Programs {
        Programs::default()
    }
}

/// What the flows' service is made of. `feedback` is used only by a flow's
/// pull request; `None` answers that route `flows_unavailable`.
pub struct FlowsParts {
    pub store: Store,
    pub paths: Paths,
    pub bus: EventBus,
    pub tasks: TaskScope,
    pub feedback: Option<FeedbackService>,
    pub programs: Arc<dyn ProgramsHere>,
}

/// The flows a runtime keeps: listed, read, checked, fetched, saved and
/// deleted.
#[derive(Clone)]
pub struct FlowsService {
    parts: Arc<FlowsParts>,
    /// One lock per flow id while it is written.
    writing: Arc<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
}

impl FlowsService {
    pub fn new(parts: FlowsParts) -> Self {
        Self {
            parts: Arc::new(parts),
            writing: Arc::default(),
        }
    }

    /// Waits until no other write of `id` runs, and holds its lock.
    async fn lock(&self, id: &FlowId) -> OwnedMutexGuard<()> {
        let lock = Arc::clone(
            self.writing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(id.to_string())
                .or_default(),
        );
        lock.lock_owned().await
    }

    /// Where a save's temporary index is made.
    fn tmp(&self) -> PathBuf {
        self.parts.paths.home.join(TMP_FOLDER)
    }

    /// Saves `flow` as the flow `id`: in META, one commit on its branch
    /// `flows/<id>`; `base_revision` is the revision it was read at, `None`
    /// for a new flow. A save of what is already there makes no commit.
    /// Saving over a flow that is not valid is refused
    /// ([`FlowsService::save_replacing`] does it).
    ///
    /// # Errors
    ///
    /// `InvalidFlow` (with the problem), `FlowTooLarge`, `FlowChanged`,
    /// `GitIdentityMissing`, `BranchBlocked`, `FlowBranchCheckedOut`,
    /// `BranchOutOfScope`, `BranchAtCommitLimit`, `FolderBlocked`,
    /// `DefaultBranchMissing`, `MadeByNewerHelmsmith`, `ReplaceNeeded`, `Git`,
    /// `Io`.
    pub async fn save(
        &self,
        id: &FlowId,
        flow: Value,
        base_revision: Option<&str>,
    ) -> Result<FlowRecord, FlowsError> {
        self.save_with(id, &flow, base_revision, false).await
    }

    /// [`FlowsService::save`] over a flow that is not valid too, as a person
    /// confirmed: what it held is replaced. A flow this build does not
    /// understand is still never changed.
    ///
    /// # Errors
    ///
    /// As [`FlowsService::save`], never `ReplaceNeeded`.
    pub async fn save_replacing(
        &self,
        id: &FlowId,
        flow: Value,
        base_revision: Option<&str>,
    ) -> Result<FlowRecord, FlowsError> {
        self.save_with(id, &flow, base_revision, true).await
    }

    async fn save_with(
        &self,
        id: &FlowId,
        flow: &Value,
        base: Option<&str>,
        replace: bool,
    ) -> Result<FlowRecord, FlowsError> {
        let bytes = file_of(id, flow)?;
        if let Some(base) = base {
            require_revision(base)?;
        }
        let programs = self.parts.programs.programs().await;
        let Some(repo) = self.meta().await? else {
            return Err(FlowsError::Unavailable);
        };
        let _writing = self.lock(id).await;
        let change = Change::Save {
            bytes: &bytes,
            replace,
        };
        let record = write_in_meta(
            &repo.path,
            default_of(&repo),
            id,
            change,
            base,
            &programs,
            &self.tmp(),
        )
        .await?;
        record.ok_or(FlowsError::Panicked)
    }

    /// Deletes the flow `id`, read at `base_revision`: in META, one commit
    /// on its branch that removes its file.
    ///
    /// # Errors
    ///
    /// `FlowNotFound`, `FlowChanged`, `MadeByNewerHelmsmith`, and
    /// [`FlowsService::save`]'s git refusals.
    pub async fn delete(&self, id: &FlowId, base_revision: &str) -> Result<(), FlowsError> {
        require_revision(base_revision)?;
        let programs = self.parts.programs.programs().await;
        let Some(repo) = self.meta().await? else {
            return Err(FlowsError::FlowNotFound(id.to_string()));
        };
        let _writing = self.lock(id).await;
        write_in_meta(
            &repo.path,
            default_of(&repo),
            id,
            Change::Delete,
            Some(base_revision),
            &programs,
            &self.tmp(),
        )
        .await?;
        Ok(())
    }

    /// The task scope detached requests run in.
    pub fn tasks(&self) -> &TaskScope {
        &self.parts.tasks
    }

    /// META's repository, when the runtime has one.
    async fn meta(&self) -> Result<Option<Repo>, FlowsError> {
        let repos = self.parts.store.list_repos().await?;
        let id = meta_repo(&self.parts.store, &repos).await?;
        Ok(id.and_then(|id| repos.into_iter().find(|repo| repo.id == id)))
    }

    /// Every flow, by id, at most [`id::MAX_FLOWS`]; a file or branch that
    /// is not a flow is a line in `unreadable`. A META git cannot read is
    /// one such line, logged, never a failure.
    ///
    /// # Errors
    ///
    /// `Store`, when the repositories cannot be read.
    pub async fn list(&self) -> Result<FlowList, FlowsError> {
        let programs = self.parts.programs.programs().await;
        let Some(repo) = self.meta().await? else {
            return Ok(FlowList {
                flows: Vec::new(),
                left_out: 0,
                unreadable: Vec::new(),
                kept: FlowsKept::Runtime,
            });
        };
        match list_meta(&repo, &programs).await {
            Ok(list) => Ok(list),
            Err(e @ FlowsError::Git { .. }) => {
                tracing::warn!(
                    code = e.code(),
                    "the flows could not be read from META: {e}"
                );
                Ok(FlowList {
                    flows: Vec::new(),
                    left_out: 0,
                    unreadable: vec![UnreadableFlow {
                        file: "META".to_owned(),
                        reason: META_UNREADABLE.to_owned(),
                    }],
                    kept: FlowsKept::Meta,
                })
            }
            Err(e) => Err(e),
        }
    }

    /// One flow, as its file holds it.
    ///
    /// # Errors
    ///
    /// `FlowNotFound`; `Git` when META cannot be read.
    pub async fn get(&self, id: &FlowId) -> Result<FlowRecord, FlowsError> {
        let programs = self.parts.programs.programs().await;
        let Some(repo) = self.meta().await? else {
            return Err(FlowsError::FlowNotFound(id.to_string()));
        };
        let git = MetaGit::open(&repo.path).await;
        let read = meta::read(&git, default_of(&repo), Some(id)).await?;
        let version = read.version_of(&git, id).await?;
        let Some((version, assessed)) = read_one(&git, id, version, &programs).await? else {
            return Err(FlowsError::FlowNotFound(id.to_string()));
        };
        Ok(record(version, assessed))
    }

    /// Fetches META's `origin`, then lists.
    ///
    /// # Errors
    ///
    /// `NoRemote` (no META, or no `origin`), `FetchFailed` with git's line
    /// cleaned of credentials and paths, `Git`.
    pub async fn fetch(&self) -> Result<FlowList, FlowsError> {
        let Some(repo) = self.meta().await? else {
            return Err(FlowsError::NoRemote(NOTHING_TO_FETCH));
        };
        let git = MetaGit::open(&repo.path).await;
        if !git.has_origin().await? {
            return Err(FlowsError::NoRemote(NO_ORIGIN));
        }
        if let Err(failure) = git.fetch(FETCH_TIMEOUT).await {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let mut paths: Vec<&Path> = vec![&repo.path, &self.parts.paths.home];
            paths.extend(home.as_deref());
            let e = failure.into_error(|said| fetch::failure_line(said, &paths));
            tracing::warn!(step = "fetch", code = e.code(), "the flows' fetch failed");
            return Err(e);
        }
        self.list().await
    }

    /// Removes what a save that did not finish left under the runtime's
    /// `flows-tmp` folder: each folder's files, then the folder, never
    /// recursively. Called at the daemon's start.
    pub async fn remove_leftovers(&self) {
        let root = self.tmp();
        if let Err(e) = ensure_private_real_dir(&root) {
            tracing::warn!("the flows' temporary folder cannot be used: {e}");
            return;
        }
        let Ok(mut folders) = tokio::fs::read_dir(&root).await else {
            tracing::warn!("the flows' temporary folder cannot be read");
            return;
        };
        while let Ok(Some(folder)) = folders.next_entry().await {
            remove_tmp_folder(&folder.path()).await;
        }
    }
}

/// The default branch a META repository names; a plain folder is never
/// META.
fn default_of(repo: &Repo) -> &str {
    repo.default_branch().unwrap_or_default()
}

/// The list as META holds it.
async fn list_meta(repo: &Repo, programs: &Programs) -> Result<FlowList, FlowsError> {
    let git = MetaGit::open(&repo.path).await;
    let read = meta::read(&git, default_of(repo), None).await?;
    let (versions, mut lines) = read.versions(&git).await?;
    let mut shown = Vec::new();
    for (id, version) in versions {
        match version.file {
            FileAt::Bad(reason) => lines.push(UnreadableFlow {
                file: version.line,
                reason: reason.to_owned(),
            }),
            _ => shown.push((FlowId::parse(&id)?, version)),
        }
    }
    let left_out = shown.len().saturating_sub(id::MAX_FLOWS);
    shown.truncate(id::MAX_FLOWS);
    let blobs: Vec<(String, u64)> = shown
        .iter()
        .filter_map(|(_, version)| match &version.file {
            FileAt::Blob { object, size } => Some((object.clone(), *size)),
            _ => None,
        })
        .collect();
    let mut bytes = git.read_blobs(&blobs).await?.into_iter();
    let mut flows = Vec::new();
    for (id, version) in shown {
        if version.file == FileAt::Deleted {
            flows.push(deleted(&id, version));
            continue;
        }
        let read = bytes.next().unwrap_or_default();
        match assess(&id, &read, programs) {
            Ok(assessed) => flows.push(summary(&id, version, &assessed)),
            Err(reason) => lines.push(UnreadableFlow {
                file: version.line,
                reason,
            }),
        }
    }
    lines.sort_by(|a, b| a.file.as_bytes().cmp(b.file.as_bytes()));
    Ok(FlowList {
        flows,
        left_out: u32::try_from(left_out).unwrap_or(u32::MAX),
        unreadable: lines,
        kept: FlowsKept::Meta,
    })
}

/// `version` of `id` read and assessed; `None` when it is not a flow (no
/// file, a deleted one, or one that cannot be read as a flow).
async fn read_one(
    git: &MetaGit,
    id: &FlowId,
    version: Option<Version>,
    programs: &Programs,
) -> Result<Option<(Version, Assessed)>, FlowsError> {
    let Some(version) = version else {
        return Ok(None);
    };
    let FileAt::Blob { object, .. } = &version.file else {
        return Ok(None);
    };
    let bytes = git.read_blob(object, id::MAX_FILE_BYTES).await?;
    Ok(assess(id, &bytes, programs)
        .ok()
        .map(|assessed| (version, assessed)))
}

fn summary(id: &FlowId, version: Version, assessed: &Assessed) -> FlowSummary {
    FlowSummary {
        id: id.to_string(),
        description: assessed.description.clone(),
        place: version.place,
        branch: version.branch,
        revision: version.revision,
        valid: assessed.problem.is_none(),
        problem: assessed.problem.as_ref().map(|p| p.message.clone()),
        not_run: u32::try_from(assessed.not_run.len()).unwrap_or(u32::MAX),
        deleted: false,
        read_only: assessed.read_only,
    }
}

fn deleted(id: &FlowId, version: Version) -> FlowSummary {
    FlowSummary {
        id: id.to_string(),
        description: None,
        place: version.place,
        branch: version.branch,
        revision: version.revision,
        valid: false,
        problem: None,
        not_run: 0,
        deleted: true,
        read_only: false,
    }
}

fn record(version: Version, assessed: Assessed) -> FlowRecord {
    FlowRecord {
        flow: assessed.flow,
        place: version.place,
        branch: version.branch,
        revision: version.revision,
        problem: assessed.problem,
        not_run: assessed.not_run,
        read_only: assessed.read_only,
    }
}

/// Removes `folder`'s files, then `folder`; a link is removed, never
/// followed.
async fn remove_tmp_folder(folder: &Path) {
    let Ok(meta) = tokio::fs::symlink_metadata(folder).await else {
        return;
    };
    if !meta.is_dir() {
        let _ = tokio::fs::remove_file(folder).await;
        return;
    }
    if let Ok(mut files) = tokio::fs::read_dir(folder).await {
        while let Ok(Some(file)) = files.next_entry().await {
            if let Err(e) = tokio::fs::remove_file(file.path()).await {
                tracing::warn!("a flows' leftover could not be removed: {e}");
            }
        }
    }
    if let Err(e) = tokio::fs::remove_dir(folder).await {
        tracing::warn!("a flows' leftover folder could not be removed: {e}");
    }
}
