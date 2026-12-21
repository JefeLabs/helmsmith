//! Saving and deleting a flow in META: one commit on the branch
//! `flows/<id>`, made through a temporary index and moved with a
//! compare-and-swap. The checkout, its index and the default branch are
//! never written, nothing is pushed, and every refusal comes before any
//! object is written.

use std::path::{Path, PathBuf};

use helmsmith_flow_spec::check::check_flow;
use helmsmith_flow_spec::run_table::Programs;
use helmsmith_kernel::git::{self, GitError};
use helmsmith_kernel::paths::ensure_private_real_dir;
use helmsmith_protocol::flow::{FlowPlace, FlowProblem, FlowRecord};
use serde_json::Value;

use crate::assess::{assess, Assessed};
use crate::error::{BranchBlock, FlowsError, READ_META};
use crate::id::{FlowId, MAX_FILE_BYTES};
use crate::meta::{self, BranchState, FileAt, Folder, Version};
use crate::plumbing::{Identity, MetaGit};
use crate::runtime_folder::{runtime_revision, RuntimeFolder};

/// What a save or a delete writes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Change<'a> {
    /// The flow's file, as it is written.
    Save {
        bytes: &'a [u8],
        replace: bool,
    },
    Delete,
}

/// The file a flow `flow` saved as `id` is: checked whole by flow-spec, its
/// id the one it is saved as, then written as two-space JSON with a final
/// newline, at most 512 KiB.
///
/// # Errors
///
/// `InvalidFlow` with the first problem, or `FlowTooLarge`.
pub(crate) fn file_of(id: &FlowId, flow: &Value) -> Result<Vec<u8>, FlowsError> {
    check_flow(flow, &id.file_name()).map_err(|e| {
        FlowsError::InvalidFlow(FlowProblem {
            path: e.path,
            message: e.message,
        })
    })?;
    if flow.get("id").and_then(Value::as_str) != Some(id.as_str()) {
        return Err(FlowsError::InvalidFlow(FlowProblem {
            path: "flows[0].id".to_owned(),
            message: format!("The flow's id must be {id}, the name it is saved as."),
        }));
    }
    let mut text = serde_json::to_string_pretty(flow).map_err(|e| FlowsError::Io {
        what: "write the flow",
        source: std::io::Error::other(e),
    })?;
    text.push('\n');
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(FlowsError::FlowTooLarge);
    }
    Ok(text.into_bytes())
}

/// A base revision as a client may send one: a full commit id, or
/// `runtime:` and 12 lowercase hex digits. Anything else never reaches git.
///
/// # Errors
///
/// `FlowChanged` for anything else.
pub(crate) fn require_revision(base: &str) -> Result<(), FlowsError> {
    let runtime = base.strip_prefix("runtime:").is_some_and(|hex| {
        hex.len() == 12
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    if git::is_commit_id(base) || runtime {
        Ok(())
    } else {
        Err(FlowsError::FlowChanged)
    }
}

/// Who commits in `root`: its `user.name` and `user.email`, never one git
/// would make up.
async fn identity(root: &Path) -> Result<Identity, FlowsError> {
    match git::commit_identity(root).await {
        Ok((Some(name), Some(email))) => Ok(Identity { name, email }),
        Ok(_) => Err(FlowsError::GitIdentityMissing),
        Err(GitError::Failed { status }) => Err(FlowsError::git(READ_META, status)),
        Err(_) => Err(FlowsError::git(READ_META, None)),
    }
}

/// The flow as it is now, read again for a write.
struct Current {
    version: Option<Version>,
    /// The object at the flow's path in the version's commit.
    object: Option<String>,
    /// Its bytes, when it is a file that could be read.
    bytes: Option<Vec<u8>>,
    assessed: Option<Assessed>,
}

impl Current {
    /// Whether there is a flow (a deleted one is none).
    fn exists(&self) -> bool {
        self.version
            .as_ref()
            .is_some_and(|v| v.file != FileAt::Deleted)
    }

    /// Whether it is a flow this build reads as valid.
    fn valid(&self) -> bool {
        self.assessed.as_ref().is_some_and(|a| a.problem.is_none())
    }

    /// Whether it is read as a flow at all, as the list reads it: a file
    /// that is not (a link, a submodule, too large, not JSON) is a line in
    /// its `unreadable`.
    fn readable(&self) -> bool {
        self.assessed.is_some()
    }
}

/// Whether `change` may go ahead with no base revision over what is there
/// (`exists`, `valid`, `readable`): a save of a new flow; a replace over a
/// version that is not a valid flow; a delete of a file that is not a flow
/// at all, which has no revision. The person's confirmation is the act.
fn without_base(change: Change<'_>, exists: bool, valid: bool, readable: bool) -> bool {
    match change {
        Change::Save { replace, .. } => !exists || (replace && !valid),
        Change::Delete => exists && !readable,
    }
}

/// Writes `change` to the flow `id` in META at `root` (its default branch
/// `default`), from `base`, through a temporary index under `tmp`. Answers
/// the new record, or for a save of what is already there the record as
/// it is; `None` for a delete.
pub(crate) async fn write_in_meta(
    root: &Path,
    default: &str,
    id: &FlowId,
    change: Change<'_>,
    base: Option<&str>,
    programs: &Programs,
    tmp: &Path,
) -> Result<Option<FlowRecord>, FlowsError> {
    let git = MetaGit::open(root).await?;
    let read = meta::read(&git, default, Some(id)).await?;
    let who = identity(root).await?;
    let refs = &read.refs;
    if refs.branches.iter().any(|b| b.name.is_empty()) {
        return Err(FlowsError::BranchBlocked(BranchBlock::NamedFlows));
    }
    let below = format!("{id}/");
    if refs.branches.iter().any(|b| b.name.starts_with(&below)) {
        return Err(FlowsError::BranchBlocked(BranchBlock::Below(
            id.to_string(),
        )));
    }
    let branch = read.branches.get(id.as_str());
    if branch.is_some_and(|b| b.state == BranchState::Link) {
        return Err(FlowsError::BranchBlocked(BranchBlock::Link));
    }
    if branch.is_some_and(|b| b.checked_out) {
        return Err(FlowsError::FlowBranchCheckedOut(id.to_string()));
    }
    let Some(d) = &read.d else {
        return Err(FlowsError::DefaultBranchMissing(default.to_owned()));
    };
    if read.folder == Folder::Blocked {
        return Err(FlowsError::FolderBlocked(default.to_owned()));
    }
    match branch.map(|b| &b.state) {
        Some(BranchState::OutOfScope) => return Err(FlowsError::BranchOutOfScope(id.to_string())),
        Some(BranchState::AtCommitLimit) => {
            return Err(FlowsError::BranchAtCommitLimit(id.to_string()))
        }
        _ => {}
    }
    let current = current(&git, &read, id, programs).await?;
    if matches!(change, Change::Delete) && !current.exists() {
        return Err(FlowsError::FlowNotFound(id.to_string()));
    }
    if current.assessed.as_ref().is_some_and(|a| a.read_only) {
        return Err(FlowsError::MadeByNewerHelmsmith);
    }
    if let Change::Save { replace: false, .. } = change {
        if current.exists() && !current.valid() {
            return Err(FlowsError::ReplaceNeeded);
        }
    }
    compare(&git, &current, id, change, base).await?;
    if let (Change::Save { bytes, .. }, Some(now)) = (change, &current.bytes) {
        if now.as_slice() == bytes {
            if let (Some(version), Some(assessed)) = (current.version, current.assessed) {
                return Ok(Some(crate::record(version, assessed)));
            }
        }
    }
    let unmerged = branch.filter(|b| b.state == BranchState::Unmerged);
    let parent = unmerged.map_or(d.commit.as_str(), |b| b.tip.as_str());
    let old = match branch {
        Some(b) => b.tip.clone(),
        None => git.object_format_zero().await?,
    };
    let (bytes, message) = match change {
        Change::Save { bytes, .. } => (Some(bytes), format!("flows: save {id}")),
        Change::Delete => (None, format!("flows: delete {id}")),
    };
    let index_dir = IndexDir::make(tmp)?;
    let made = git
        .commit_one_path(
            parent,
            &id.path(),
            bytes,
            &format!("{message}\n"),
            &who,
            index_dir.path(),
        )
        .await;
    index_dir.remove().await;
    let new = made?;
    git.update_ref(&id.branch(), &new, &old, &message).await?;
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let assessed = assess(id, bytes, programs).map_err(|_| FlowsError::git(READ_META, None))?;
    let version = Version {
        place: FlowPlace::Branch,
        branch: Some(id.branch()),
        revision: new,
        file: FileAt::Deleted,
        line: String::new(),
    };
    Ok(Some(crate::record(version, assessed)))
}

/// The flow `id` as META holds it now, its bytes read and assessed.
async fn current(
    git: &MetaGit,
    read: &meta::MetaRead,
    id: &FlowId,
    programs: &Programs,
) -> Result<Current, FlowsError> {
    let version = read.version_of(git, id).await?;
    let object = match &version {
        Some(v) => git.blob_at(&v.revision, &id.path()).await?,
        None => None,
    };
    let mut bytes = None;
    let mut assessed = None;
    if let Some(Version {
        file: FileAt::Blob { object, .. },
        ..
    }) = &version
    {
        let read = git.read_blob(object, MAX_FILE_BYTES).await?;
        assessed = assess(id, &read, programs).ok();
        bytes = Some(read);
    }
    Ok(Current {
        version,
        object,
        bytes,
        assessed,
    })
}

/// Whether a write from `base` may go ahead: `base` is the current
/// revision, or a commit of META whose file is the current one (both absent
/// counts as equal), so an unrelated commit never refuses it. With no base,
/// as [`without_base`] allows.
async fn compare(
    git: &MetaGit,
    current: &Current,
    id: &FlowId,
    change: Change<'_>,
    base: Option<&str>,
) -> Result<(), FlowsError> {
    let Some(base) = base else {
        let (exists, valid, readable) = (current.exists(), current.valid(), current.readable());
        return if without_base(change, exists, valid, readable) {
            Ok(())
        } else {
            Err(FlowsError::FlowChanged)
        };
    };
    if current.version.as_ref().is_some_and(|v| v.revision == base) {
        return Ok(());
    }
    if !git::is_commit_id(base) || git.commit_of(base).await?.is_none() {
        return Err(FlowsError::FlowChanged);
    }
    if git.blob_at(base, &id.path()).await? == current.object {
        Ok(())
    } else {
        Err(FlowsError::FlowChanged)
    }
}

/// A folder of its own for one temporary index, removed after use: its
/// files first, then the folder, never recursively.
pub(crate) struct IndexDir(PathBuf);

impl IndexDir {
    pub(crate) fn make(tmp: &Path) -> Result<IndexDir, FlowsError> {
        let io = |source| FlowsError::Io {
            what: "prepare the flow's temporary index",
            source,
        };
        ensure_private_real_dir(tmp).map_err(io)?;
        let dir = tmp.join(uuid::Uuid::new_v4().to_string());
        ensure_private_real_dir(&dir).map_err(io)?;
        Ok(IndexDir(dir))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) async fn remove(self) {
        crate::remove_tmp_folder(&self.0).await;
    }
}

/// Writes `change` to the flow `id` in the runtime's own folder, from
/// `base`: the same refusals as in META where they apply (not found, read
/// only, not valid without a replace, changed since read), then the file is
/// replaced whole, or removed; a link there is replaced or removed itself,
/// never followed.
pub(crate) async fn write_in_folder(
    folder: &RuntimeFolder,
    id: &FlowId,
    change: Change<'_>,
    base: Option<&str>,
    programs: &Programs,
) -> Result<Option<FlowRecord>, FlowsError> {
    let current = folder.read(id).await?;
    let exists = current.is_some();
    if matches!(change, Change::Delete) && !exists {
        return Err(FlowsError::FlowNotFound(id.to_string()));
    }
    let bytes_now = current.as_ref().and_then(|file| file.read.as_ref().ok());
    let assessed = bytes_now.and_then(|bytes| assess(id, bytes, programs).ok());
    if assessed.as_ref().is_some_and(|a| a.read_only) {
        return Err(FlowsError::MadeByNewerHelmsmith);
    }
    let valid = assessed.as_ref().is_some_and(|a| a.problem.is_none());
    if let Change::Save { replace: false, .. } = change {
        if exists && !valid {
            return Err(FlowsError::ReplaceNeeded);
        }
    }
    let revision_now = bytes_now.map(|bytes| runtime_revision(bytes));
    let unchanged = match base {
        None => without_base(change, exists, valid, assessed.is_some()),
        Some(base) => revision_now.as_deref() == Some(base),
    };
    if !unchanged {
        return Err(FlowsError::FlowChanged);
    }
    let Change::Save { bytes, .. } = change else {
        folder.remove(id).await?;
        return Ok(None);
    };
    let revision = if bytes_now.is_some_and(|now| now.as_slice() == bytes) {
        runtime_revision(bytes)
    } else {
        folder.write(id, bytes).await?
    };
    let assessed = assess(id, bytes, programs).map_err(|_| FlowsError::Panicked)?;
    let version = Version {
        place: FlowPlace::Runtime,
        branch: None,
        revision,
        file: FileAt::Deleted,
        line: String::new(),
    };
    Ok(Some(crate::record(version, assessed)))
}

/// Whether META at `root` holds a version of the flow `id`.
pub(crate) async fn meta_holds(
    root: &Path,
    default: &str,
    id: &FlowId,
) -> Result<bool, FlowsError> {
    let git = MetaGit::open(root).await?;
    let read = meta::read(&git, default, Some(id)).await?;
    Ok(read.version_of(&git, id).await?.is_some())
}
