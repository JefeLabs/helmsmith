//! Flows: the flow-spec flows a runtime keeps. With META, they are files in
//! its `flows/` folder, read from its default branch (or `origin`'s, once
//! fetched) and from a branch `flows/<id>` of each flow's own while that is
//! not merged, through git plumbing alone: the person's checkout and index
//! are never read or written, and no hook, filter or attribute runs.
//! Without META, they are files in the runtime's own folder. Each flow is
//! checked alone, with flow-spec's checks.

mod assess;
mod changes;
mod deliver;
pub mod engine;
pub mod error;
mod fetch;
pub mod id;
mod meta;
mod plumbing;
mod pull_request;
pub mod rows;
pub mod runs;
mod runtime_folder;
mod save;
pub mod steps;

/// The flows' routes.
pub mod routes {
    pub mod flows;
    pub mod runs;
}

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use helmsmith_feedback_service::{meta_repo, FeedbackService};
use helmsmith_flow_spec::run_table::{Program, Programs};
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::paths::{ensure_private_real_dir, Paths};
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::flow::{
    FlowList, FlowPlace, FlowRecord, FlowSummary, FlowsKept, UnreadableFlow, LISTED_STEPS,
};
use helmsmith_repositories_service::rows::repos::RepoRows;
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use crate::assess::{assess, Assessed};
use crate::changes::{Changes, Seen};
use crate::error::{NOTHING_TO_FETCH, NO_ORIGIN};
use crate::meta::{FileAt, Version};
use crate::plumbing::{MetaGit, Refs};
use crate::runtime_folder::{runtime_revision, RuntimeFile, RuntimeFolder};
use crate::save::{file_of, meta_holds, require_revision, write_in_folder, write_in_meta, Change};

pub use crate::error::{BranchBlock, FlowsError, META_HOOK_SENTENCE};
pub use crate::id::FlowId;

/// The `unreadable` line of a META git cannot read.
pub const META_UNREADABLE: &str =
    "git could not read META. Check that its folder is still a git repository.";
/// Why a runtime folder's copy of a flow META also keeps is not shown.
pub const KEPT_IN_META_TOO: &str = "A flow of this id is kept in META too, and META's is used.";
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

    /// The models `program` offers here, when known. The daemon's answer is
    /// the ids of its program status's models, read from the program
    /// service's kept status: no program is run.
    async fn models(&self, _program: Program) -> Option<Vec<String>> {
        None
    }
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
    /// What the last read read from.
    changes: Arc<Changes>,
}

impl FlowsService {
    pub fn new(parts: FlowsParts) -> Self {
        Self {
            parts: Arc::new(parts),
            writing: Arc::default(),
            changes: Arc::default(),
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

    /// The runtime's own flows folder.
    fn folder(&self) -> RuntimeFolder {
        RuntimeFolder::of(&self.parts.paths)
    }

    /// META, when a write of `id` goes there: always with META, except for
    /// a flow kept in the runtime's folder that META does not hold, which
    /// stays where it is.
    async fn meta_for(&self, id: &FlowId) -> Result<Option<Repo>, FlowsError> {
        let Some(repo) = self.meta().await? else {
            return Ok(None);
        };
        if self.folder().read(id).await?.is_some()
            && !meta_holds(&repo.path, default_of(&repo), id).await?
        {
            return Ok(None);
        }
        Ok(Some(repo))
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
    /// confirmed: what it held is replaced, and `base_revision` may be `None`
    /// over it (a file that is not a flow at all has no revision). A flow
    /// this build does not understand is still never changed.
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
        let _writing = self.lock(id).await;
        let change = Change::Save {
            bytes: &bytes,
            replace,
        };
        let record = match self.meta_for(id).await? {
            Some(repo) => {
                write_in_meta(
                    &repo.path,
                    default_of(&repo),
                    id,
                    change,
                    base,
                    &programs,
                    &self.tmp(),
                )
                .await?
            }
            None => write_in_folder(&self.folder(), id, change, base, &programs).await?,
        };
        self.changes
            .after_write(self.seen_now().await, &self.parts.bus);
        record.ok_or(FlowsError::Panicked)
    }

    /// Deletes the flow `id`, read at `base_revision`: in META, one commit
    /// on its branch that removes its file. `None` deletes a file that is
    /// not a flow at all (too large, not JSON, not a file), which has no
    /// revision; a flow is never deleted without one. A link is removed,
    /// never followed.
    ///
    /// # Errors
    ///
    /// `FlowNotFound`, `FlowChanged`, `MadeByNewerHelmsmith`, and
    /// [`FlowsService::save`]'s git refusals.
    pub async fn delete(&self, id: &FlowId, base_revision: Option<&str>) -> Result<(), FlowsError> {
        if let Some(base) = base_revision {
            require_revision(base)?;
        }
        let programs = self.parts.programs.programs().await;
        let _writing = self.lock(id).await;
        let base = base_revision;
        match self.meta_for(id).await? {
            Some(repo) => {
                let (root, default) = (&repo.path, default_of(&repo));
                write_in_meta(
                    root,
                    default,
                    id,
                    Change::Delete,
                    base,
                    &programs,
                    &self.tmp(),
                )
                .await?;
            }
            None => {
                write_in_folder(&self.folder(), id, Change::Delete, base, &programs).await?;
            }
        }
        self.changes
            .after_write(self.seen_now().await, &self.parts.bus);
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

    /// Every flow, by id, at most [`id::MAX_FLOWS`]: META's, and those kept
    /// in the runtime's folder (META's when an id is in both). A file or
    /// branch that is not a flow is a line in `unreadable`. A META git
    /// cannot read is one such line, logged, never a failure, and the
    /// folder's flows are still listed.
    ///
    /// # Errors
    ///
    /// `Store`, when the repositories cannot be read; `Io`, when the
    /// runtime's folder cannot be read.
    pub async fn list(&self) -> Result<FlowList, FlowsError> {
        let programs = self.parts.programs.programs().await;
        let mut lines = Vec::new();
        let (seen, meta) = self.meta_for_list(&mut lines).await?;
        let files = self.folder().read_all().await?;
        let seen = seen.with_files(&files);
        let kept = seen.kept();
        self.changes.after_read(seen, &self.parts.bus);
        let shown = shown_of(meta.as_ref().map(|(_, v)| v), files, &mut lines)?;
        let left_out = shown.len().saturating_sub(id::MAX_FLOWS);
        let shown: Vec<(FlowId, Shown)> = shown.into_iter().take(id::MAX_FLOWS).collect();
        let git = meta.as_ref().map(|(git, _)| git);
        let flows = summaries(git, shown, &programs, &mut lines).await?;
        lines.sort_by(|a, b| a.file.as_bytes().cmp(b.file.as_bytes()));
        Ok(FlowList {
            flows,
            left_out: u32::try_from(left_out).unwrap_or(u32::MAX),
            unreadable: lines,
            kept,
        })
    }

    /// Where flows are kept, and META's versions of them when it is named
    /// and git can read it; a META git cannot read is a line, logged.
    async fn meta_for_list(
        &self,
        lines: &mut Vec<UnreadableFlow>,
    ) -> Result<(Seen, Option<(MetaGit, BTreeMap<String, Version>)>), FlowsError> {
        let Some(repo) = self.meta().await? else {
            return Ok((Seen::new(FlowsKept::Runtime), None));
        };
        let read = match MetaGit::open(&repo.path).await {
            Ok(git) => meta_versions(&git, &repo)
                .await
                .map(|versions| (git, versions)),
            Err(e) => Err(e),
        };
        match read {
            Ok((git, (versions, meta_lines, refs))) => {
                lines.extend(meta_lines);
                let seen = Seen::new(FlowsKept::Meta).with_refs(default_of(&repo), &refs);
                Ok((seen, Some((git, versions))))
            }
            Err(e @ (FlowsError::Git { .. } | FlowsError::MetaHookNotSwitchable)) => {
                tracing::warn!(
                    code = e.code(),
                    "the flows could not be read from META: {e}"
                );
                let reason = match e {
                    FlowsError::MetaHookNotSwitchable => META_HOOK_SENTENCE,
                    _ => META_UNREADABLE,
                };
                lines.push(UnreadableFlow {
                    file: "META".to_owned(),
                    reason: reason.to_owned(),
                });
                Ok((Seen::new(FlowsKept::Meta), None))
            }
            Err(e) => Err(e),
        }
    }

    /// One flow, as its file holds it: META's, else the runtime folder's.
    ///
    /// # Errors
    ///
    /// `FlowNotFound`; `Git` when META cannot be read; `Io`.
    pub async fn get(&self, id: &FlowId) -> Result<FlowRecord, FlowsError> {
        let programs = self.parts.programs.programs().await;
        let files = self.folder().read_all().await?;
        let in_meta = match self.meta().await? {
            Some(repo) => {
                let git = MetaGit::open(&repo.path).await?;
                let read = meta::read(&git, default_of(&repo), Some(id)).await?;
                let seen = Seen::new(FlowsKept::Meta)
                    .with_refs(default_of(&repo), &read.refs)
                    .with_files(&files);
                self.changes.after_read(seen, &self.parts.bus);
                match read.version_of(&git, id).await? {
                    Some(version) => Some(meta_record(&git, id, version, &programs).await?),
                    None => None,
                }
            }
            None => {
                let seen = Seen::new(FlowsKept::Runtime).with_files(&files);
                self.changes.after_read(seen, &self.parts.bus);
                None
            }
        };
        let not_found = || FlowsError::FlowNotFound(id.to_string());
        if let Some(record) = in_meta {
            return record.ok_or_else(not_found);
        }
        let name = id.file_name();
        let Some(file) = files.into_iter().find(|f| f.name == name) else {
            return Err(not_found());
        };
        let Ok(bytes) = &file.read else {
            return Err(not_found());
        };
        match assess(id, bytes, &programs) {
            Ok(assessed) => Ok(record(runtime_version(&file, bytes), assessed)),
            Err(_) => Err(not_found()),
        }
    }

    /// The flow `id` for a run: its current record, refused `FlowChanged`
    /// when `revision` is given and names neither the current revision nor
    /// a commit of META whose file equals it.
    ///
    /// # Errors
    ///
    /// `FlowNotFound`; `FlowChanged`; git's and the store's.
    pub async fn for_run(
        &self,
        id: &FlowId,
        revision: Option<&str>,
    ) -> Result<FlowRecord, FlowsError> {
        let record = self.get(id).await?;
        let Some(revision) = revision else {
            return Ok(record);
        };
        if record.revision == revision {
            return Ok(record);
        }
        let Some(repo) = self.meta().await? else {
            return Err(FlowsError::FlowChanged);
        };
        if !helmsmith_kernel::git::is_commit_id(revision) || record.place == FlowPlace::Runtime {
            return Err(FlowsError::FlowChanged);
        }
        let git = MetaGit::open(&repo.path).await?;
        if git.commit_of(revision).await?.is_none() {
            return Err(FlowsError::FlowChanged);
        }
        let then = git.blob_at(revision, &id.path()).await?;
        let now = git.blob_at(&record.revision, &id.path()).await?;
        if then.is_some() && then == now {
            Ok(record)
        } else {
            Err(FlowsError::FlowChanged)
        }
    }

    /// What the flows are kept from now, read whole, for after a write: the
    /// refs and the folder as they are. What cannot be read counts as none.
    async fn seen_now(&self) -> Seen {
        let files = self.folder().read_all().await.unwrap_or_default();
        let seen = match self.meta().await {
            Ok(Some(repo)) => {
                let refs = match MetaGit::open(&repo.path).await {
                    Ok(git) => git.read_refs(default_of(&repo)).await.unwrap_or_default(),
                    Err(_) => Refs::default(),
                };
                Seen::new(FlowsKept::Meta).with_refs(default_of(&repo), &refs)
            }
            _ => Seen::new(FlowsKept::Runtime),
        };
        seen.with_files(&files)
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
        let git = MetaGit::open(&repo.path).await?;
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

/// What a list shows for one id: META's version, or the runtime folder's
/// file.
enum Shown {
    Meta(Version),
    Runtime(RuntimeFile),
}

/// META's versions of every flow, and the lines its branches and folder
/// give.
async fn meta_versions(git: &MetaGit, repo: &Repo) -> Result<MetaVersions, FlowsError> {
    let read = meta::read(git, default_of(repo), None).await?;
    let (versions, lines) = read.versions(git).await?;
    Ok((versions, lines, read.refs))
}

/// META's versions of every flow, the lines its branches and folder give,
/// and the refs they were read from.
type MetaVersions = (BTreeMap<String, Version>, Vec<UnreadableFlow>, Refs);

/// META's `version` of `id` as a record; `None` when it is not a flow (a
/// deleted one, a file that is not one).
async fn meta_record(
    git: &MetaGit,
    id: &FlowId,
    version: Version,
    programs: &Programs,
) -> Result<Option<FlowRecord>, FlowsError> {
    let FileAt::Blob { object, .. } = &version.file else {
        return Ok(None);
    };
    let bytes = git.read_blob(object, id::MAX_FILE_BYTES).await?;
    Ok(assess(id, &bytes, programs)
        .ok()
        .map(|assessed| record(version, assessed)))
}

/// A runtime folder file's version.
fn runtime_version(file: &RuntimeFile, bytes: &[u8]) -> Version {
    Version {
        place: FlowPlace::Runtime,
        branch: None,
        revision: runtime_revision(bytes),
        file: FileAt::Deleted,
        line: file.line(),
    }
}

/// What shows for each id: META's version, else the runtime folder's file
/// (a copy META also holds is a line). Files and versions that are not
/// flows are lines.
fn shown_of(
    meta: Option<&BTreeMap<String, Version>>,
    files: Vec<RuntimeFile>,
    lines: &mut Vec<UnreadableFlow>,
) -> Result<BTreeMap<FlowId, Shown>, FlowsError> {
    let mut shown = BTreeMap::new();
    for (id, version) in meta.into_iter().flatten() {
        match &version.file {
            FileAt::Bad(reason) => lines.push(UnreadableFlow {
                file: version.line.clone(),
                reason: (*reason).to_owned(),
            }),
            _ => {
                shown.insert(FlowId::parse(id)?, Shown::Meta(version.clone()));
            }
        }
    }
    for file in files {
        let (Some(id), Ok(_)) = (file.id(), &file.read) else {
            if let Err(reason) = &file.read {
                lines.push(UnreadableFlow {
                    file: file.line(),
                    reason: (*reason).to_owned(),
                });
            }
            continue;
        };
        if meta.is_some_and(|versions| versions.contains_key(id.as_str())) {
            lines.push(UnreadableFlow {
                file: file.line(),
                reason: KEPT_IN_META_TOO.to_owned(),
            });
        } else {
            shown.insert(id, Shown::Runtime(file));
        }
    }
    Ok(shown)
}

/// Each shown flow read and assessed, META's blobs with one read; one that
/// is not a flow after all is a line.
async fn summaries(
    git: Option<&MetaGit>,
    shown: Vec<(FlowId, Shown)>,
    programs: &Programs,
    lines: &mut Vec<UnreadableFlow>,
) -> Result<Vec<FlowSummary>, FlowsError> {
    let blobs: Vec<(String, u64)> = shown
        .iter()
        .filter_map(|(_, shown)| match shown {
            Shown::Meta(Version {
                file: FileAt::Blob { object, size },
                ..
            }) => Some((object.clone(), *size)),
            _ => None,
        })
        .collect();
    let mut bytes = match git {
        Some(git) => git.read_blobs(&blobs).await?,
        None => Vec::new(),
    }
    .into_iter();
    let mut flows = Vec::new();
    for (id, shown) in shown {
        let (version, read) = match shown {
            Shown::Meta(version) if version.file == FileAt::Deleted => {
                flows.push(deleted(&id, version));
                continue;
            }
            Shown::Meta(version) => (version, bytes.next().unwrap_or_default()),
            Shown::Runtime(file) => {
                let read = file.read.clone().unwrap_or_default();
                (runtime_version(&file, &read), read)
            }
        };
        match assess(&id, &read, programs) {
            Ok(assessed) => flows.push(summary(&id, version, &assessed)),
            Err(reason) => lines.push(UnreadableFlow {
                file: version.line,
                reason,
            }),
        }
    }
    Ok(flows)
}

fn summary(id: &FlowId, version: Version, assessed: &Assessed) -> FlowSummary {
    let (steps, step_count) = listed_steps(&assessed.flow);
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
        steps,
        step_count,
    }
}

/// The ids of `flow`'s first [`LISTED_STEPS`] steps, in the file's order, and
/// how many steps it has. A step without a string id is counted, not listed.
fn listed_steps(flow: &Value) -> (Vec<String>, u32) {
    let nodes = flow
        .get("nodes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let steps = nodes
        .iter()
        .filter_map(|node| node.get("id").and_then(Value::as_str))
        .take(LISTED_STEPS)
        .map(str::to_owned)
        .collect();
    (steps, u32::try_from(nodes.len()).unwrap_or(u32::MAX))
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
        steps: Vec::new(),
        step_count: 0,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_listed_steps_are_the_first_ids_and_every_step_is_counted() {
        let nodes: Vec<Value> = (1..=8).map(|n| json!({"id": format!("s{n}")})).collect();
        let (steps, count) = listed_steps(&json!({"nodes": nodes}));
        assert_eq!((steps.len(), steps[5].as_str(), count), (6, "s6", 8));
        let nameless = json!({"nodes": [{"id": "a"}, {"kind": "gate"}, {"id": 7}, {"id": "b"}]});
        assert_eq!(
            listed_steps(&nameless),
            (vec!["a".to_owned(), "b".to_owned()], 4)
        );
        assert_eq!(listed_steps(&json!({})), (Vec::new(), 0));
    }
}
