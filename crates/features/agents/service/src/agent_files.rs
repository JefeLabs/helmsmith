//! One folder of an agent's folder, read for `GET /v1/agents/{id}/files`, one file of it, for
//! `GET /v1/agents/{id}/file`, and what each of its working copies changes, for
//! `GET /v1/agents/{id}/changes`. A path is relative to the
//! agent's folder (or a copy's) and never leaves it; a link is listed and never followed.
//! The folder itself is found by its path, so a folder that is itself a link is followed to
//! its target (git runs there too); below it, nothing is followed. It is opened once, and
//! everything in it is read through that handle, one folder at a time and never through a
//! link, so a folder inside it that the agent swaps for a link meanwhile is never read.
//! Nothing here logs a path, a name, a branch or what a folder holds: they are the person's
//! own. A copy git could not read is logged by the error's kind and the agent's id alone.

use std::fmt;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use helmsmith_protocol::agent::{Agent, Repo};
use helmsmith_protocol::agent_files::{
    AgentChanges, ChangeStatus, ChangedFile, ChangesListing, CopyChanges, CopyState, DiffSide,
    EntryKind, FileDiff, FileText, FolderEntry, FolderListing, MAX_CHANGED_FILES, MAX_FILE_TEXT,
    MAX_FOLDER_ENTRIES,
};
use std::collections::HashMap;

use helmsmith_protocol::ids::{AgentId, RepoId};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use tokio::io::AsyncReadExt;

use crate::rows::agents::AgentRows;
use crate::rows::working_copies::{unit_of, CopyRow, WorkingCopyRows};
use crate::{AgentService, ServiceError};
use helmsmith_kernel::git::{self, ContentGit, CopyRecord, GitError};
use helmsmith_kernel::mask::Masker;
use helmsmith_kernel::paths::UnitKey;
use helmsmith_kernel::store::Store;
use helmsmith_repositories_service::rows::repos::RepoRows;

/// Why the agent's folder is not read: answered with its code, and logged by it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesRefusal {
    /// The path is not relative, plain and inside the agent's folder, or names no folder
    /// there that the daemon may read (HTTP 400).
    InvalidPath,
    /// The agent is in a container or a sandbox (HTTP 409).
    Unavailable,
    /// The read did not finish in its time (HTTP 504).
    TimedOut,
    /// The copy's repository includes settings by condition, so a guarded read refuses it
    /// (HTTP 409).
    ConditionalSettings,
}

/// Why a guarded copy whose repository includes settings by condition is not read: the
/// Files refusal's sentence and the copy's note in its changes.
pub const CONDITIONAL_SETTINGS_SENTENCE: &str = "This repository's git settings include other \
     settings by condition, so Helmsmith does not read it in an agent's copy.";

impl FilesRefusal {
    /// The stable code the refusal is answered and logged with.
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidPath => "invalid_path",
            Self::Unavailable => "agent_files_unavailable",
            Self::TimedOut => "agent_files_timeout",
            Self::ConditionalSettings => "agent_files_conditional_settings",
        }
    }
}

impl fmt::Display for FilesRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidPath => {
                "a path is relative to the agent's folder, separated by /, and stays inside it"
            }
            Self::Unavailable => {
                "the daemon does not read the folder of an agent in a container or a sandbox"
            }
            Self::TimedOut => "reading the agent's folder took too long",
            Self::ConditionalSettings => CONDITIONAL_SETTINGS_SENTENCE,
        })
    }
}

/// The most bytes of one untracked file read to count its lines: past it, no counts.
const FILE_READ_MAX: u64 = 16 * 1024 * 1024;

/// The most bytes of all the untracked files of one answer read to count their lines: a
/// file past it has no counts.
const ANSWER_READ_MAX: u64 = 64 * 1024 * 1024;

/// The folder `path` names in the agent's folder, its entries sorted and cut at
/// [`MAX_FOLDER_ENTRIES`]. Git's own folder is left out at every level, and what git ignores
/// there when [`reads_ignores`] says git is read (a plain folder runs no git), its content
/// treated as `content`, that of the copy the path's first part names, says. A guarded folder
/// whose git fails (one that cannot be guarded included) is not read:
/// `agent_files_unavailable`.
pub(crate) async fn list_folder_of(
    agent: &Agent,
    repo: &Repo,
    path: &str,
    content: &ContentGit,
) -> Result<FolderListing, ServiceError> {
    let segments = segments(path)?;
    let folder = open_folder(&agent.worktree_path, &segments).await?;
    let handle = Arc::clone(&folder.handle);
    let mut entries = blocking(move || read_entries(&handle))
        .await?
        .map_err(refused)?;
    if reads_ignores(agent, repo, &segments) {
        let names: Vec<String> = entries.iter().map(|entry| entry.name.clone()).collect();
        let top = repository_top(agent, &folder.root, &segments);
        let ignored = git::ignored_names(&folder.path, &top, &names, content)
            .await
            .map_err(|e| match (content, e) {
                (ContentGit::Guarded(_), GitError::Failed { .. }) => {
                    ServiceError::AgentFiles(FilesRefusal::Unavailable)
                }
                (ContentGit::Guarded(_), GitError::ConditionalSettings) => {
                    ServiceError::AgentFiles(FilesRefusal::ConditionalSettings)
                }
                (_, e) => git_refused(e),
            })?;
        entries.retain(|entry| !ignored.contains(&entry.name));
    }
    let mut listing = sorted_and_cut(entries);
    let (handle, kept) = (
        Arc::clone(&folder.handle),
        std::mem::take(&mut listing.entries),
    );
    listing.entries = blocking(move || with_sizes(&handle, kept)).await?;
    Ok(listing)
}

/// Whether git's ignores are read in the folder `segments` names. For an agent with working
/// copies, only in a copy's folder or below it (the path's first part is a copy's name): the
/// folder that holds the copies, and anything the agent left beside them, runs no git. For
/// any other agent, when its repository is under source control.
fn reads_ignores(agent: &Agent, repo: &Repo, segments: &[&str]) -> bool {
    if !agent.has_set {
        return !repo.is_plain();
    }
    segments
        .first()
        .is_some_and(|first| agent.working_copies.iter().any(|copy| copy.name == *first))
}

/// The folder whose repository git reads for the folder `segments` names, which git never
/// looks above: for an agent with working copies, the copy the first segment names; for any
/// other, the agent's folder. `root` is the agent's folder, canonical.
fn repository_top(agent: &Agent, root: &Path, segments: &[&str]) -> PathBuf {
    match segments.first() {
        Some(copy) if agent.has_set => root.join(copy),
        _ => root.to_path_buf(),
    }
}

/// The most time one copy's changes may take: under the client's 30-second read, so the
/// others are still answered.
pub(crate) const COPY_READ_TIME: Duration = Duration::from_secs(20);

/// One copy to read: its name, repository, folder, base, whether it has source control, and
/// how its git is run.
pub(crate) struct CopyToRead {
    pub name: String,
    pub repo_id: RepoId,
    pub folder: PathBuf,
    /// For a copy of a set, the agent's folder: the copy is opened from it by `name`, so a
    /// link in the copy's place is never read through. `None` for an agent's own folder,
    /// opened where it is found (a repository registered through a link included).
    pub within: Option<PathBuf>,
    pub base: Option<String>,
    /// The commit the copy's branch was cut from, as the daemon recorded it when it made the
    /// copy; `None` when it did not cut it.
    pub start_commit: Option<String>,
    /// The daemon's record of the copy (its repository's registered folder, its entry and its
    /// folder), from which a reviewer's check finds its git folders in either mode; `None`
    /// for a copy no row describes.
    pub record: Option<CopyRecord>,
    /// The copy as recorded right after its checkout, for a reviewer's or checker's agent
    /// ([`git::record_baseline`]); `None` when none was recorded.
    pub baseline: Option<Vec<u8>>,
    pub git: bool,
    /// How the daemon's git treats the copy ([`ContentGit`]).
    pub content: ContentGit,
}

impl CopyToRead {
    /// The folder the copy is opened from, and the names to walk from it to the copy.
    fn opened_as(&self) -> (&Path, Vec<&str>) {
        match &self.within {
            Some(agent_folder) => (agent_folder, vec![self.name.as_str()]),
            None => (&self.folder, Vec::new()),
        }
    }
}

/// The unit of `agent`, which has working copies, when its copies must be read `Guarded`: an
/// agent of the unit ran in a sandbox or a container, open or closed, or any of its copy
/// rows is marked as cut from, or checked out on, a branch such an agent may have written
/// (either may have planted what git would run). `None` for any other, whose copies are
/// `Trusted`. The one place this is decided, for every reader of a unit's copies.
///
/// A sandboxed agent is never read `Trusted`: one with a set whose row names no unit (no
/// record could guard its copies) is refused, and no git runs.
///
/// # Errors
///
/// `AgentFiles(Unavailable)` for that agent; the store's.
pub(crate) async fn guarded_unit(
    store: &Store,
    agent: &Agent,
) -> Result<Option<UnitKey>, ServiceError> {
    let Some(unit) = unit_of(agent).filter(|_| agent.has_set) else {
        if agent.sandbox.is_some() {
            return Err(ServiceError::AgentFiles(FilesRefusal::Unavailable));
        }
        return Ok(None);
    };
    Ok(store
        .unit_worked_in_sandbox_or_container(unit)
        .await?
        .then_some(unit))
}

/// The live copies of the unit of `agent`, which has working copies, to read: in the set's
/// order, each against its own base, `Guarded` with the registered repositories' folders when
/// [`guarded_unit`] says so, else `Trusted`. A copy with no folder of its own here (inside a
/// sandbox) is left out, and an agent with no unit has none. No caller chooses how they are
/// read.
///
/// # Errors
///
/// As [`guarded_unit`]; the store's.
pub(crate) async fn unit_copies_to_read(
    store: &Store,
    agent: &Agent,
) -> Result<Vec<CopyToRead>, ServiceError> {
    let guarded = guarded_unit(store, agent).await?.is_some();
    let Some(unit) = unit_of(agent) else {
        return Ok(Vec::new());
    };
    let rows = store.live_copies(unit).await?;
    let mut repositories = HashMap::new();
    for row in &rows {
        if repositories.contains_key(&row.repo_id) {
            continue;
        }
        if let Some(repo) = store.get_repo(row.repo_id).await? {
            repositories.insert(row.repo_id, repo.path);
        }
    }
    Ok(copies_to_read(
        &agent.worktree_path,
        rows,
        &repositories,
        guarded,
    ))
}

/// The copies of `rows`, the live copies of a unit whose agent's folder is `agent_folder`, to
/// read: in their order, each opened from that folder by its name, against its own base, and
/// with no row that has no folder of its own here. Each carries its row's record, with the
/// folder its repository is registered at (`repositories`); when `guarded`, each is
/// `Guarded` with that record, else `Trusted`. Only [`unit_copies_to_read`] decides which.
fn copies_to_read(
    agent_folder: &Path,
    rows: Vec<CopyRow>,
    repositories: &HashMap<RepoId, PathBuf>,
    guarded: bool,
) -> Vec<CopyToRead> {
    rows.into_iter()
        .filter_map(|row| {
            let folder = row.path?;
            let record = CopyRecord {
                repository: repositories.get(&row.repo_id).cloned(),
                entry: row.git_entry,
                work_tree: folder.clone(),
            };
            let content = if guarded {
                ContentGit::Guarded(record.clone())
            } else {
                ContentGit::Trusted
            };
            Some(CopyToRead {
                folder,
                within: Some(agent_folder.to_path_buf()),
                name: row.name,
                repo_id: row.repo_id,
                base: Some(row.base),
                start_commit: row.start_commit,
                record: Some(record),
                baseline: row.review_baseline,
                git: true,
                content,
            })
        })
        .collect()
}

/// Each copy's changes of `agent`, all read at once in this task, each within
/// `min(local_timeout(), COPY_READ_TIME)`, in the given order. A copy without source control
/// answers `git: false` and runs nothing; one whose folder is not a folder answers `gone` and
/// runs no git; one whose read runs past its time answers `timed_out`, with no files; one
/// whose read fails otherwise answers as [`state_after`] says (a guarded copy that cannot be
/// guarded is `unreadable`). The untracked files of all the copies are read from
/// [`ANSWER_READ_MAX`], shared evenly. Each copy's git is run as its `content` says.
pub(crate) async fn changes_of(
    agent: AgentId,
    copies: Vec<CopyToRead>,
) -> Result<AgentChanges, ServiceError> {
    let shares = u64::try_from(copies.len()).unwrap_or(u64::MAX).max(1);
    let read_max = ANSWER_READ_MAX / shares;
    let time = git::local_timeout().min(COPY_READ_TIME);
    // In this task, not spawned: each read keeps the task's git and its time.
    let reads = copies
        .into_iter()
        .map(|copy| copy_changes(agent, copy, read_max, time));
    let copies = futures::future::join_all(reads)
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    Ok(AgentChanges { copies })
}

/// One copy's changes, as [`changes_of`] reads it: its untracked files from at most
/// `read_max` bytes, and within `time` (its guard's git included), its git run as its
/// `content` says.
async fn copy_changes(
    agent: AgentId,
    copy: CopyToRead,
    read_max: u64,
    time: Duration,
) -> Result<CopyChanges, ServiceError> {
    let mut note = None;
    let (listing, state) = if !copy.git {
        (ChangesListing::plain(), CopyState::Read)
    } else if !is_folder(&copy.folder).await {
        (unread(&copy), CopyState::Gone)
    } else {
        let base = copy.base.as_deref().unwrap_or_default();
        let (from, segments) = copy.opened_as();
        let read = list_changes_in(from, &segments, base, read_max, &copy.content);
        match tokio::time::timeout(time, read).await {
            Ok(Ok((listing, from_head))) => {
                if from_head {
                    note = Some(FROM_HEAD_SENTENCE.to_owned());
                }
                (listing, CopyState::Read)
            }
            Ok(Err(ServiceError::Git(GitError::TimedOut))) | Err(_) => {
                (unread(&copy), CopyState::TimedOut)
            }
            Ok(Err(e)) => {
                let conditional = matches!(e, ServiceError::Git(GitError::ConditionalSettings));
                let state = state_after(agent, &copy.folder, e).await?;
                if conditional && state == CopyState::Unreadable {
                    note = Some(CONDITIONAL_SETTINGS_SENTENCE.to_owned());
                }
                (unread(&copy), state)
            }
        }
    };
    Ok(CopyChanges {
        name: copy.name,
        repo_id: copy.repo_id,
        git: listing.git,
        base: listing.base,
        files: listing.files,
        truncated: listing.truncated,
        state,
        note,
    })
}

/// What one copy holds that is not pushed or merged, as [`copy_work`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyWork {
    /// An uncommitted change, or a commit reachable neither from a remote-tracking ref nor
    /// from the copy's base.
    Waiting,
    /// Neither, or the copy is gone.
    Clean,
    /// Not read: past its time, or git could not read it.
    Unread,
}

/// What `copy` holds that is not pushed or merged, within `min(local_timeout(),
/// COPY_READ_TIME)`, its git run as its `content` says, from local refs only: an uncommitted
/// change (a tracked change against `HEAD`, or an untracked file, as the changes route lists
/// them), else a commit [`git::commits_not_pushed`] counts. A copy without source control
/// holds none; one that is gone is `Clean`.
pub(crate) async fn copy_work(copy: &CopyToRead) -> CopyWork {
    if !copy.git {
        return CopyWork::Clean;
    }
    if !is_folder(&copy.folder).await {
        return CopyWork::Clean;
    }
    let time = git::local_timeout().min(COPY_READ_TIME);
    let read = async {
        let (from, segments) = copy.opened_as();
        let folder = open_folder(from, &segments).await?;
        let content = &copy.content;
        let changed = !git::tracked_changes(&folder.path, "HEAD", content)
            .await
            .map_err(git_refused)?
            .is_empty();
        let untracked = !git::untracked_paths(&folder.path, content)
            .await
            .map_err(git_refused)?
            .is_empty();
        if changed || untracked {
            return Ok::<_, ServiceError>(CopyWork::Waiting);
        }
        let base = copy.base.as_deref().unwrap_or_default();
        let ahead = git::commits_not_pushed(&folder.path, base, content)
            .await
            .map_err(git_refused)?;
        Ok(if ahead > 0 {
            CopyWork::Waiting
        } else {
            CopyWork::Clean
        })
    };
    match tokio::time::timeout(time, read).await {
        Ok(Ok(work)) => work,
        Ok(Err(_)) | Err(_) => CopyWork::Unread,
    }
}

/// The state of a copy of `agent` in `folder` whose read failed with `e` (not its time): one
/// copy's trouble is its own, and the others are still answered. In this order: `gone` when
/// its place is no longer a folder; `unreadable` when it is there but git could not read it
/// as a working copy, logged by the error's kind and the agent's id alone; and any other
/// error (git not installed, or a fault of the daemon or the machine) fails the whole answer.
/// Of what [`list_changes_in`] answers with the folder still there, `Git(Failed)` and
/// `invalid_path` (git that could not start there, or a folder that cannot be listed) are
/// `unreadable`, and `Git(NotInstalled)`, `Git(UnsafeArgument)` and any other `Git(Io)` fail
/// the answer.
async fn state_after(
    agent: AgentId,
    folder: &Path,
    e: ServiceError,
) -> Result<CopyState, ServiceError> {
    if !is_folder(folder).await {
        return Ok(CopyState::Gone);
    }
    let Some(kind) = unreadable_kind(&e) else {
        return Err(e);
    };
    tracing::warn!(agent_id = %agent, "copy unreadable: {kind}");
    Ok(CopyState::Unreadable)
}

/// The kind of `e` when it says that git could not read a copy that is there as a working
/// copy; `None` for any other error. Named here, never formatted from `e`: a path and git's
/// words are the person's own.
fn unreadable_kind(e: &ServiceError) -> Option<&'static str> {
    let ServiceError::Git(e) = e else {
        return match e {
            // git could not start in the copy's folder, as if it were gone, or the folder
            // cannot be listed; and it is there.
            ServiceError::AgentFiles(FilesRefusal::InvalidPath) => Some("InvalidPath"),
            _ => None,
        };
    };
    Some(match e {
        GitError::NotAGitRepo => "NotAGitRepo",
        GitError::NotRepoRoot => "NotRepoRoot",
        GitError::BareRepo => "BareRepo",
        GitError::PathNotFound(_) => "PathNotFound",
        GitError::NoDefaultBranch => "NoDefaultBranch",
        GitError::Command { .. } => "Command",
        GitError::Failed { .. } => "Failed",
        GitError::ConditionalSettings => "ConditionalSettings",
        _ => return None,
    })
}

/// Whether `folder` is a folder now, a link to one included, as [`open_folder`] follows it.
async fn is_folder(folder: &Path) -> bool {
    tokio::fs::metadata(folder)
        .await
        .is_ok_and(|meta| meta.is_dir())
}

/// The answer of a copy under source control that was not read: no files.
fn unread(copy: &CopyToRead) -> ChangesListing {
    ChangesListing {
        git: true,
        base: copy.base.clone(),
        files: Vec::new(),
        truncated: false,
    }
}

/// What the copy in the folder `segments` names in `root` (`root` itself with none) changes
/// since its branch left `base`, against the folder as it is now: the committed, uncommitted
/// and untracked files (not those git ignores), by path in byte order, cut at
/// [`MAX_CHANGED_FILES`]. When `base` does not resolve there, or shares no commit with the
/// folder's `HEAD`, they are counted from `HEAD`, and `base` is still named. Only the
/// untracked files kept after the cut are read, to count their lines: at most
/// [`FILE_READ_MAX`] bytes of one and `read_max` of all. Only for a copy under source control.
/// Its content is treated as `content` says ([`ContentGit`]).
pub(crate) async fn list_changes_in(
    root: &Path,
    segments: &[&str],
    base: &str,
    read_max: u64,
    content: &ContentGit,
) -> Result<(ChangesListing, bool), ServiceError> {
    // The folder is opened before git runs there: one that is gone, a file in its place, or
    // a link where a segment names it, is refused first.
    let folder = open_folder(root, segments).await?;
    let git::Start {
        commit: start,
        from_head,
    } = git::start_from(&folder.path, base, content)
        .await
        .map_err(git_refused)?;
    let mut changes: Vec<Change> = git::tracked_changes(&folder.path, &start, content)
        .await
        .map_err(git_refused)?
        .into_iter()
        .map(Change::Tracked)
        .collect();
    changes.extend(
        git::untracked_paths(&folder.path, content)
            .await
            .map_err(git_refused)?
            .into_iter()
            .map(Change::untracked),
    );
    changes.sort_by(|a, b| a.path().cmp(b.path()));
    let truncated = changes.len() > MAX_CHANGED_FILES;
    changes.truncate(MAX_CHANGED_FILES);
    let mut left = read_max;
    let mut files = Vec::with_capacity(changes.len());
    for change in changes {
        files.push(match change {
            Change::Tracked(file) => file,
            Change::Untracked(path) => {
                let (adds, read) = adds_of(&folder.handle, &path, left.min(FILE_READ_MAX)).await;
                left = left.saturating_sub(read);
                added_as(path, adds)
            }
            Change::Repository(path) => added(path, None),
        });
    }
    Ok((
        ChangesListing {
            git: true,
            base: Some(base.to_owned()),
            files,
            truncated,
        },
        from_head,
    ))
}

/// Said of a copy whose changes are counted from its `HEAD`, since its base was not found in
/// it or shares no commit with it.
pub(crate) const FROM_HEAD_SENTENCE: &str =
    "Counted from its last commit: its base was not found in it.";

/// A change before the untracked files are read.
enum Change {
    Tracked(ChangedFile),
    /// An untracked file, its lines not yet counted.
    Untracked(String),
    /// A repository of its own inside the agent's folder, which git lists as `sub/`.
    Repository(String),
}

impl Change {
    fn untracked(path: String) -> Change {
        match path.strip_suffix('/') {
            Some(folder) => Change::Repository(folder.to_owned()),
            None => Change::Untracked(path),
        }
    }

    fn path(&self) -> &str {
        match self {
            Change::Tracked(file) => &file.path,
            Change::Untracked(path) | Change::Repository(path) => path,
        }
    }
}

/// Where a file whose first bytes hold a NUL is binary.
const BINARY_PROBE: u64 = 8 * 1024;

/// What an untracked file adds.
enum Adds {
    Lines(u64),
    Binary,
    /// Not counted: it went away meanwhile, cannot be opened, is not a file, or is longer
    /// than may be read.
    Uncounted,
}

/// An untracked file as found through the agent's folder's handle.
enum Found {
    /// A link: one line (where it points), never opened.
    Link,
    /// A file, opened, and its length.
    File(std::fs::File, u64),
    /// Gone, not a file, or not reached without passing a link.
    Other,
}

/// What the untracked file at `path` adds, and how many of its bytes were read to say so:
/// at most `limit`.
async fn adds_of(root: &Arc<OwnedFd>, path: &str, limit: u64) -> (Adds, u64) {
    let (root, at) = (Arc::clone(root), path.to_owned());
    match blocking(move || open_untracked(&root, &at)).await {
        Ok(Found::Link) => (Adds::Lines(1), 0),
        Ok(Found::File(file, size)) => lines_of(tokio::fs::File::from_std(file), size, limit).await,
        Ok(Found::Other) | Err(_) => (Adds::Uncounted, 0),
    }
}

/// Opens `path` in `root`: each folder on the way from the one before it, never through a
/// link; the file itself without following a link, without waiting (a pipe in its place
/// answers at once) and never as a controlling terminal, then checked through its own
/// handle to be a file.
fn open_untracked(root: &OwnedFd, path: &str) -> Found {
    let mut parts: Vec<&str> = path.split('/').collect();
    let Some(name) = parts.pop() else {
        return Found::Other;
    };
    if parts
        .iter()
        .chain([&name])
        .any(|part| matches!(*part, "" | "." | ".."))
    {
        return Found::Other;
    }
    let mut walked: Option<OwnedFd> = None;
    for part in parts {
        let from = walked.as_ref().unwrap_or(root);
        match rustix::fs::openat(from, part, folder_flags(), Mode::empty()) {
            Ok(folder) => walked = Some(folder),
            Err(_) => return Found::Other,
        }
    }
    let folder = walked.as_ref().unwrap_or(root);
    match rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink => {
            return Found::Link;
        }
        Ok(_) => {}
        Err(_) => return Found::Other,
    }
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let Ok(file) = rustix::fs::openat(folder, name, flags, Mode::empty()) else {
        return Found::Other;
    };
    match rustix::fs::fstat(&file) {
        Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile => {
            Found::File(file.into(), u64::try_from(stat.st_size).unwrap_or(0))
        }
        _ => Found::Other,
    }
}

/// One file of the agent's folder, opened ([`open_text`]).
pub(crate) enum OpenedFile {
    /// Its first [`BINARY_PROBE`] bytes hold a NUL: its size in bytes.
    Binary {
        size: u64,
    },
    Text(OpenText),
}

/// A text file of the agent's folder, opened, with its first bytes already read.
pub(crate) struct OpenText {
    file: std::fs::File,
    probed: Vec<u8>,
}

/// The file `path` names in the agent's folder, opened as [`open_untracked`] opens one: each
/// folder on the way from the one before it and never through a link, the file itself not
/// through one either, and checked to be a file; then its first [`BINARY_PROBE`] bytes read.
/// Anything else is refused as the path. Nothing of the agent's environment is read here.
pub(crate) async fn open_text(agent: &Agent, path: &str) -> Result<OpenedFile, ServiceError> {
    let segments = segments(path)?;
    let Some((name, folders)) = segments.split_last() else {
        return Err(invalid_path());
    };
    let root = tokio::fs::canonicalize(&agent.worktree_path)
        .await
        .map_err(not_a_folder)?;
    let (folders, name): (Vec<String>, String) = (
        folders
            .iter()
            .map(|segment| (*segment).to_owned())
            .collect(),
        (*name).to_owned(),
    );
    blocking(move || open_and_probe(&root, &folders, &name))
        .await?
        .map_err(refused)?
}

/// [`open_text`]'s work, on the blocking pool.
fn open_and_probe(
    root: &Path,
    folders: &[String],
    name: &str,
) -> Result<Result<OpenedFile, ServiceError>, Errno> {
    let root = rustix::fs::open(root, folder_flags(), Mode::empty())?;
    open_and_probe_at(&root, folders, name)
}

/// The file `name` in the folder `folders` names from `from`, opened and probed as
/// [`open_text`] says: each folder on the way, and the file itself, never through a link.
fn open_and_probe_at(
    from: &OwnedFd,
    folders: &[String],
    name: &str,
) -> Result<Result<OpenedFile, ServiceError>, Errno> {
    let mut walked: Option<OwnedFd> = None;
    for folder in folders {
        let at = walked.as_ref().unwrap_or(from);
        walked = Some(rustix::fs::openat(
            at,
            folder.as_str(),
            folder_flags(),
            Mode::empty(),
        )?);
    }
    let folder = walked.as_ref().unwrap_or(from);
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::openat(folder, name, flags, Mode::empty())?;
    let stat = rustix::fs::fstat(&file)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Ok(Err(invalid_path()));
    }
    let size = u64::try_from(stat.st_size).unwrap_or(0);
    let mut file = std::fs::File::from(file);
    let mut probed = Vec::new();
    let mut start = std::io::Read::take(std::io::Read::by_ref(&mut file), BINARY_PROBE);
    if let Err(e) = std::io::Read::read_to_end(&mut start, &mut probed) {
        return Ok(Err(ServiceError::Git(GitError::Io(e))));
    }
    if probed.contains(&0) {
        return Ok(Ok(OpenedFile::Binary { size }));
    }
    Ok(Ok(OpenedFile::Text(OpenText { file, probed })))
}

impl OpenText {
    /// At most `max` bytes from the file's start, the probed bytes first.
    pub(crate) async fn read(self, max: u64) -> Result<Vec<u8>, ServiceError> {
        let Self { file, mut probed } = self;
        let max_len = usize::try_from(max).unwrap_or(usize::MAX);
        if probed.len() >= max_len {
            probed.truncate(max_len);
            return Ok(probed);
        }
        let more = max.saturating_sub(u64::try_from(probed.len()).unwrap_or(u64::MAX));
        blocking(move || {
            let mut read = probed;
            let mut rest = std::io::Read::take(file, more);
            std::io::Read::read_to_end(&mut rest, &mut read)
                .map(|_| read)
                .map_err(|e| ServiceError::Git(GitError::Io(e)))
        })
        .await?
    }
}

/// The read of one side of a changed file: [`MAX_FILE_TEXT`] and `masker`'s margin, and one
/// byte more to tell whether the side ends there.
fn side_limits(masker: &Masker) -> (usize, u64) {
    let limit = MAX_FILE_TEXT.saturating_add(masker.longest());
    (
        limit,
        u64::try_from(limit.saturating_add(1)).unwrap_or(u64::MAX),
    )
}

/// `read`, at most one byte past `limit`, through [`text_of`].
fn text_within(read: &[u8], limit: usize, masker: &Masker) -> FileText {
    let whole = read.len() <= limit;
    text_of(read.get(..limit).unwrap_or(read), whole, masker)
}

/// One side of a changed file, checked and probed, its text not read yet.
enum Side {
    Absent,
    Binary {
        size: u64,
    },
    /// A file of the copy's repository at the point its changes are counted from: its
    /// blob's id.
    Blob(String),
    /// The file in the copy's folder, opened.
    File(OpenText),
}

impl Side {
    fn is_text(&self) -> bool {
        matches!(self, Self::Blob(_) | Self::File(_))
    }

    /// A side that holds no text, as answered.
    fn without_text(self) -> DiffSide {
        match self {
            Self::Binary { size } => DiffSide::Binary { size },
            Self::Absent | Self::Blob(_) | Self::File(_) => DiffSide::Absent,
        }
    }
}

/// Both sides of one changed file of a working copy, checked and probed; nothing of the
/// agent's environment resolved yet.
pub(crate) struct DiffSides {
    base: Option<String>,
    folder: PathBuf,
    content: ContentGit,
    original: Side,
    modified: Side,
}

/// Both sides of `path` (`from` before a rename) in `copy`, which is under source control: its
/// folder opened as its changes open it, `original` read from the point they are counted from
/// (`base`, or `HEAD` when that names nothing), `modified` the file as it is now. A side that
/// is not there is absent. At the base, a link, a submodule or a folder is refused as the
/// path, as a link, a folder or anything not a file is in the copy: neither is a file's text.
pub(crate) async fn diff_sides(
    copy: CopyToRead,
    path: &str,
    from: Option<&str>,
) -> Result<DiffSides, ServiceError> {
    let now = segments(path)?;
    let before = segments(from.unwrap_or(path))?;
    let Some((name, folders)) = now.split_last() else {
        return Err(invalid_path());
    };
    if !copy.git || before.is_empty() {
        return Err(invalid_path());
    }
    let (root, walk) = copy.opened_as();
    let folder = open_folder(root, &walk).await?;
    let base = copy.base.clone();
    let start = git::start_of(
        &folder.path,
        base.as_deref().unwrap_or_default(),
        &copy.content,
    )
    .await
    .map_err(git_refused)?;
    let original = match git::entry_at(&folder.path, &start, &before.join("/"), &copy.content)
        .await
        .map_err(git_refused)?
    {
        None => Side::Absent,
        Some(entry) if entry.kind == git::TreeEntryKind::File => {
            let probed = git::blob_at(&folder.path, &entry.id, BINARY_PROBE, &copy.content)
                .await
                .map_err(git_refused)?;
            if probed.contains(&0) {
                Side::Binary { size: entry.size }
            } else {
                Side::Blob(entry.id)
            }
        }
        Some(_) => return Err(invalid_path()),
    };
    let (handle, folders, name) = (
        Arc::clone(&folder.handle),
        folders
            .iter()
            .map(|folder| (*folder).to_owned())
            .collect::<Vec<_>>(),
        (*name).to_owned(),
    );
    let modified = match blocking(move || open_and_probe_at(&handle, &folders, &name)).await? {
        Err(Errno::NOENT) => Side::Absent,
        Err(e) => return Err(refused(e)),
        Ok(Err(e)) => return Err(e),
        Ok(Ok(OpenedFile::Binary { size })) => Side::Binary { size },
        Ok(Ok(OpenedFile::Text(open))) => Side::File(open),
    };
    Ok(DiffSides {
        base,
        folder: folder.path,
        content: copy.content,
        original,
        modified,
    })
}

impl DiffSides {
    /// Whether a side is text, so the read needs the agent's masker.
    pub(crate) fn needs_masker(&self) -> bool {
        self.original.is_text() || self.modified.is_text()
    }

    /// Each text side read as a file is ([`text_of`]): with `masker`'s margin, masked whole,
    /// then cut.
    pub(crate) async fn read(self, masker: &Masker) -> Result<FileDiff, ServiceError> {
        let Self {
            base,
            folder,
            content,
            original,
            modified,
        } = self;
        let (limit, asked) = side_limits(masker);
        let original = match original {
            Side::Blob(id) => {
                let read = git::blob_at(&folder, &id, asked, &content)
                    .await
                    .map_err(git_refused)?;
                DiffSide::from(text_within(&read, limit, masker))
            }
            other => other.without_text(),
        };
        let modified = match modified {
            Side::File(open) => {
                DiffSide::from(text_within(&open.read(asked).await?, limit, masker))
            }
            other => other.without_text(),
        };
        Ok(FileDiff {
            base,
            original,
            modified,
        })
    }
}

/// The text of `read`, a file's start (all of it when `whole`): each value of `masker`
/// masked in the whole read first, then cut at [`MAX_FILE_TEXT`] on a character's boundary.
/// A read that stopped before the file's end may end inside a value, which no mask covers:
/// its last [`Masker::longest`] bytes are never kept. Bytes that are not UTF-8 are read as
/// the replacement character; a character the read's end cut is left out.
pub(crate) fn text_of(read: &[u8], whole: bool, masker: &Masker) -> FileText {
    let read = if whole {
        read
    } else {
        match std::str::from_utf8(read) {
            Err(e) if e.error_len().is_none() => &read[..e.valid_up_to()],
            _ => read,
        }
    };
    let masked = masker.mask(&String::from_utf8_lossy(read));
    if whole && masked.len() <= MAX_FILE_TEXT {
        return FileText::Text {
            text: masked,
            truncated: false,
        };
    }
    let keep = if whole {
        MAX_FILE_TEXT
    } else {
        MAX_FILE_TEXT.min(masked.len().saturating_sub(masker.longest()))
    };
    let at = (0..=keep.min(masked.len()))
        .rev()
        .find(|at| masked.is_char_boundary(*at))
        .unwrap_or(0);
    FileText::Text {
        text: masked[..at].to_owned(),
        truncated: true,
    }
}

/// An added file: `lines` added and none removed, or no counts.
fn added(path: String, lines: Option<u64>) -> ChangedFile {
    ChangedFile {
        path,
        status: ChangeStatus::Added,
        from: None,
        added: lines,
        removed: lines.map(|_| 0),
        binary: false,
    }
}

/// An untracked file added, as `adds` says.
fn added_as(path: String, adds: Adds) -> ChangedFile {
    match adds {
        Adds::Lines(lines) => added(path, Some(lines)),
        Adds::Binary => ChangedFile {
            binary: true,
            ..added(path, None)
        },
        Adds::Uncounted => added(path, None),
    }
}

/// The lines of `file`, `size` bytes long (a last one without its newline counts), read a
/// piece at a time, never whole, and at most `limit` of its bytes; with how many were read.
/// [`Adds::Binary`] when its first [`BINARY_PROBE`] bytes hold a NUL, also for a file longer
/// than `limit` as far as `limit` reaches; any other file longer than `limit`, or that grows
/// past it while read, is [`Adds::Uncounted`].
async fn lines_of(file: tokio::fs::File, size: u64, limit: u64) -> (Adds, u64) {
    let over = size > limit;
    let mut file = file.take(if over {
        limit.min(BINARY_PROBE)
    } else {
        limit.saturating_add(1)
    });
    let mut buf = vec![0u8; 64 * 1024];
    let (mut seen, mut lines, mut last) = (0u64, 0u64, None);
    loop {
        let Ok(n) = file.read(&mut buf).await else {
            return (Adds::Uncounted, seen);
        };
        let Some(piece) = buf.get(..n).filter(|piece| !piece.is_empty()) else {
            break;
        };
        let probed = usize::try_from(BINARY_PROBE.saturating_sub(seen))
            .unwrap_or(usize::MAX)
            .min(n);
        seen = seen.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        if piece[..probed].contains(&0) {
            return (Adds::Binary, seen);
        }
        let newlines = piece.iter().filter(|b| **b == b'\n').count();
        lines = lines.saturating_add(u64::try_from(newlines).unwrap_or(u64::MAX));
        last = piece.last().copied();
    }
    if over || seen > limit {
        return (Adds::Uncounted, seen);
    }
    let lines = lines.saturating_add(u64::from(last.is_some_and(|b| b != b'\n')));
    (Adds::Lines(lines), seen)
}

pub(crate) fn invalid_path() -> ServiceError {
    ServiceError::AgentFiles(FilesRefusal::InvalidPath)
}

/// A git error of the agent's folder as the routes answer it: git that could not start
/// because the folder went away after it was opened (the agent removed it meanwhile) is a
/// path that is not there; any other error is git's.
fn git_refused(e: GitError) -> ServiceError {
    match e {
        GitError::Io(io) if io.kind() == io::ErrorKind::NotFound => invalid_path(),
        e => ServiceError::Git(e),
    }
}

/// Whether `name` is git's own folder (or a worktree's `.git` file), in any case: `.GIT`
/// names the same folder on a disk that does not tell cases apart.
fn is_git(name: &str) -> bool {
    name.eq_ignore_ascii_case(".git")
}

/// The segments of `path`; none for the empty path, the agent's folder itself. Refused: a NUL
/// or a backslash anywhere, and an empty segment (an absolute path, `a//b`, a trailing `/`)
/// or one that is `.`, `..` or git's own folder.
fn segments(path: &str) -> Result<Vec<&str>, ServiceError> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    if path.contains(['\0', '\\']) {
        return Err(invalid_path());
    }
    let segments: Vec<&str> = path.split('/').collect();
    if segments
        .iter()
        .any(|segment| matches!(*segment, "" | "." | "..") || is_git(segment))
    {
        return Err(invalid_path());
    }
    Ok(segments)
}

/// A folder of the agent's folder, opened. What it holds is read through `handle` alone;
/// `path` is where it was found, for git's working folder, and `root` the agent's folder it
/// was opened from, both canonical.
struct Opened {
    path: PathBuf,
    root: PathBuf,
    handle: Arc<OwnedFd>,
}

/// The folder `segments` names in `agent_folder`, opened from the agent's folder one segment
/// at a time, each a folder of the one before and never a link. Its canonical path must be
/// inside the agent's folder as well (both sides canonical: a temporary folder can sit behind
/// a link). An agent's folder that is gone or is a file now, or a segment that names nothing,
/// a file or a link, is refused as the path.
async fn open_folder(agent_folder: &Path, segments: &[&str]) -> Result<Opened, ServiceError> {
    let root = tokio::fs::canonicalize(agent_folder)
        .await
        .map_err(not_a_folder)?;
    let (from, walk): (PathBuf, Vec<String>) = (
        root.clone(),
        segments
            .iter()
            .map(|segment| (*segment).to_owned())
            .collect(),
    );
    let handle = blocking(move || walk_from(&from, &walk))
        .await?
        .map_err(refused)?;
    let mut path = root.clone();
    path.extend(segments);
    let target = tokio::fs::canonicalize(&path).await.map_err(not_a_folder)?;
    if !target.starts_with(&root) {
        return Err(invalid_path());
    }
    Ok(Opened {
        path: target,
        root,
        handle: Arc::new(handle),
    })
}

/// How a folder is opened here: never through a link, never waiting, and never handed to a
/// program the daemon starts.
fn folder_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC
}

/// Opens `root`, then each of `segments` from the folder before it.
fn walk_from(root: &Path, segments: &[String]) -> Result<OwnedFd, Errno> {
    let mut at = rustix::fs::open(root, folder_flags(), Mode::empty())?;
    for segment in segments {
        at = rustix::fs::openat(&at, segment.as_str(), folder_flags(), Mode::empty())?;
    }
    Ok(at)
}

/// Runs `work` on the blocking pool, as `tokio::fs` runs each of its calls. No git runs in
/// it, and nothing in it waits on another process: each open in this module is
/// non-blocking.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ServiceError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ServiceError::Git(GitError::Io(io::Error::other(e))))
}

/// A path that names nothing, passes through a file, or is swapped for a link and back while
/// it is resolved (the link, read as one, is a folder again: `EINVAL`), is refused as the
/// path; any other failure is the system's.
fn not_a_folder(e: io::Error) -> ServiceError {
    match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory | io::ErrorKind::InvalidInput => {
            invalid_path()
        }
        _ => ServiceError::Git(GitError::Io(e)),
    }
}

/// [`not_a_folder`] for an open from a handle, where a link is refused as well, and a folder
/// that may be passed through but not read (its mode lets the daemon search it, not list it):
/// that path, too, names no folder the daemon can list.
fn refused(e: Errno) -> ServiceError {
    match e {
        Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::ACCESS => invalid_path(),
        e => ServiceError::Git(GitError::Io(io::Error::from(e))),
    }
}

/// The entries of `folder`, unsorted and without sizes. Left out: git's own folder, a name
/// that is not UTF-8, an entry that is neither a file, a folder nor a link (a socket, a
/// pipe), and one that went away while it was read.
fn read_entries(folder: &OwnedFd) -> Result<Vec<FolderEntry>, Errno> {
    let mut dir = Dir::read_from(folder)?;
    let mut entries = Vec::new();
    while let Some(entry) = dir.read() {
        let entry = entry?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if matches!(name, "." | "..") || is_git(name) {
            continue;
        }
        // A disk that does not say an entry's kind as it lists it is asked for it.
        let file_type = match entry.file_type() {
            FileType::Unknown => {
                match rustix::fs::statat(folder, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                    Err(_) => continue,
                }
            }
            known => known,
        };
        let kind = match file_type {
            FileType::Symlink => EntryKind::Link,
            FileType::Directory => EntryKind::Folder,
            FileType::RegularFile => EntryKind::File,
            _ => continue,
        };
        entries.push(FolderEntry {
            name: name.to_owned(),
            kind,
            size: None,
        });
    }
    Ok(entries)
}

/// The entries of `folder` kept after the cut, each file with its size: only theirs are
/// read, however many the folder holds. A file that went away since its folder was read, or
/// is no longer a file, is left out; a link is never followed.
fn with_sizes(folder: &OwnedFd, entries: Vec<FolderEntry>) -> Vec<FolderEntry> {
    let mut sized = Vec::with_capacity(entries.len());
    for mut entry in entries {
        if entry.kind == EntryKind::File {
            match rustix::fs::statat(folder, entry.name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile => {
                    entry.size = Some(u64::try_from(stat.st_size).unwrap_or(0));
                }
                _ => continue,
            }
        }
        sized.push(entry);
    }
    sized
}

/// Folders first, then files and links together; each by its name in lower case, then
/// exactly. Cut at [`MAX_FOLDER_ENTRIES`].
fn sorted_and_cut(mut entries: Vec<FolderEntry>) -> FolderListing {
    entries.sort_by_cached_key(|entry| {
        (
            entry.kind != EntryKind::Folder,
            entry.name.to_lowercase(),
            entry.name.clone(),
        )
    });
    let truncated = entries.len() > MAX_FOLDER_ENTRIES;
    entries.truncate(MAX_FOLDER_ENTRIES);
    FolderListing { entries, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live copy of a session named `name`, at `path`.
    fn row(name: &str, path: Option<PathBuf>, ord: i64) -> CopyRow {
        use helmsmith_protocol::ids::{WorkSessionId, WorkingCopyId};
        CopyRow {
            id: WorkingCopyId::new(),
            unit: helmsmith_kernel::paths::UnitKey::Session(WorkSessionId::new()),
            repo_id: RepoId::new(),
            name: name.into(),
            path,
            branch: "agent/mercury-1a2b3c4d".into(),
            base: "main".into(),
            created_at: chrono::Utc::now(),
            last_used_at: chrono::Utc::now(),
            git_entry: None,
            ord,
            removed_at: None,
            kept: None,
            start_commit: None,
            review_baseline: None,
            settings_hash: None,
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

        let copies = copies_to_read(folder, rows, &HashMap::new(), false);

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

        let copies = copies_to_read(folder, vec![web, api], &repositories, true);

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

    fn entry(name: &str, kind: EntryKind) -> FolderEntry {
        FolderEntry {
            name: name.into(),
            kind,
            size: None,
        }
    }

    #[test]
    fn folders_come_first_then_names_in_lower_case_then_exactly() {
        let listing = sorted_and_cut(vec![
            entry("b.txt", EntryKind::File),
            entry("a.txt", EntryKind::File),
            entry("l.txt", EntryKind::Link),
            entry("src", EntryKind::Folder),
            entry("A.txt", EntryKind::File),
            entry("Docs", EntryKind::Folder),
        ]);
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Docs", "src", "A.txt", "a.txt", "b.txt", "l.txt"]);
        assert!(!listing.truncated);
    }

    #[test]
    fn an_empty_segment_is_refused_and_the_empty_path_is_the_folder_itself() {
        // Opening an empty name fails too, so only this test shows the rule refusing them.
        for path in ["src//y", "/etc", "src/"] {
            assert!(
                matches!(
                    segments(path),
                    Err(ServiceError::AgentFiles(FilesRefusal::InvalidPath))
                ),
                "{path} was not refused"
            );
        }
        assert!(matches!(segments(""), Ok(found) if found.is_empty()));
    }

    #[test]
    fn a_link_read_as_a_folder_while_the_path_is_resolved_is_refused_as_the_path() {
        // What resolving answers when a folder on the way is a link for a moment.
        assert!(matches!(
            not_a_folder(io::Error::from(Errno::INVAL)),
            ServiceError::AgentFiles(FilesRefusal::InvalidPath)
        ));
    }

    /// A made-up mark, in git's words and a path: never in the log.
    const MARK: &str = "zq7-marked-copy";

    fn scratch() -> tempfile::TempDir {
        tempfile::TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"))
    }

    /// The errors of a copy that is there but that git could not read as a working copy.
    fn copy_s_own(place: &Path) -> Vec<ServiceError> {
        [
            GitError::NotAGitRepo,
            GitError::NotRepoRoot,
            GitError::BareRepo,
            GitError::PathNotFound(place.join(MARK)),
            GitError::NoDefaultBranch,
            GitError::Command {
                stderr: format!("fatal: {MARK}"),
            },
            GitError::Failed { status: Some(128) },
        ]
        .into_iter()
        .map(ServiceError::Git)
        .chain([invalid_path()])
        .collect()
    }

    /// The daemon's or the machine's faults: never one copy's.
    fn not_the_copy_s() -> Vec<ServiceError> {
        vec![
            ServiceError::Git(GitError::NotInstalled),
            ServiceError::Git(GitError::UnsafeArgument),
            ServiceError::Git(GitError::Io(io::Error::other(MARK))),
            ServiceError::Git(GitError::BranchMissing),
            ServiceError::AgentFiles(FilesRefusal::Unavailable),
            ServiceError::AgentNotFound,
        ]
    }

    #[tokio::test]
    async fn one_copy_s_trouble_is_its_state_and_the_daemon_s_refuses_the_answer() {
        let place = scratch();
        let (there, gone) = (place.path(), place.path().join("gone"));
        let agent = AgentId::new();
        for e in copy_s_own(there) {
            let code = e.status_and_code().1;
            let state = state_after(agent, there, e).await;
            assert!(
                matches!(state, Ok(CopyState::Unreadable)),
                "{code}: {:?}",
                state.map_err(|e| e.status_and_code())
            );
        }
        for e in not_the_copy_s() {
            let code = e.status_and_code();
            let state = state_after(agent, there, e).await;
            assert!(
                matches!(&state, Err(e) if e.status_and_code() == code),
                "{code:?}: {:?}",
                state.map_err(|e| e.status_and_code())
            );
        }
        // A place that is no longer a folder is gone, whatever the error.
        for e in copy_s_own(there).into_iter().chain(not_the_copy_s()) {
            let code = e.status_and_code();
            let state = state_after(agent, &gone, e).await;
            assert!(
                matches!(state, Ok(CopyState::Gone)),
                "{code:?}: {:?}",
                state.map_err(|e| e.status_and_code())
            );
        }
    }

    #[tokio::test]
    async fn a_copy_git_cannot_read_is_logged_by_the_error_s_kind_alone() {
        let (log, _capturing) = helmsmith_kernel::test_log::Log::capture();
        let place = scratch();
        let agent = AgentId::new();
        for e in copy_s_own(place.path()) {
            let _ = state_after(agent, place.path(), e).await;
        }
        for kind in [
            "NotAGitRepo",
            "NotRepoRoot",
            "BareRepo",
            "PathNotFound",
            "NoDefaultBranch",
            "Command",
            "Failed",
            "InvalidPath",
        ] {
            let lines = log.lines(&format!("copy unreadable: {kind}"));
            assert_eq!(lines.len(), 1, "{kind}: {lines:?}");
            assert!(lines[0].contains(&agent.to_string()), "{lines:?}");
        }
        assert!(
            log.lines(MARK).is_empty(),
            "the log holds a path or git's words"
        );
        assert!(
            log.lines(&place.path().to_string_lossy()).is_empty(),
            "the log holds the copy's folder"
        );
        assert!(
            log.lines("exit status").is_empty(),
            "the log holds an error's text"
        );
    }

    #[tokio::test]
    async fn a_copy_whose_git_runs_past_git_s_own_time_is_timed_out_not_the_whole_answer() {
        let place = scratch();
        let folder = place.path().join("shop-web");
        std::fs::create_dir(&folder).unwrap_or_else(|e| panic!("no folder: {e}"));
        // A git that answers nothing for 5 s: past git's own time below, within the copy's.
        let slow = helmsmith_test_support::shell_script(&place.path().join("git"), "sleep 5");
        let copy = CopyToRead {
            name: "shop-web".into(),
            repo_id: RepoId::new(),
            folder,
            within: None,
            base: Some("main".into()),
            git: true,
            content: ContentGit::Trusted,
            start_commit: None,
            record: None,
            baseline: None,
        };

        let read = git::with_git_program(
            slow,
            git::with_git_timeout(
                Duration::from_millis(300),
                copy_changes(AgentId::new(), copy, 1024, Duration::from_secs(30)),
            ),
        )
        .await;

        let read = read.unwrap_or_else(|e| panic!("the whole answer failed: {e:?}"));
        assert_eq!(read.state, CopyState::TimedOut);
        assert!(read.files.is_empty());
    }
}

/// What `copy` did since the daemon recorded it right after its checkout
/// ([`git::review_changes`]: no git looks at its work tree), within `time`, its folder opened
/// from the agent's by name and never through a link, its git folders found from the daemon's
/// record of it. The daemon's own settings copy was in the copy when it was recorded, so a
/// settings file changed, linked or added since is a change like any other. `None` when it
/// cannot be checked: no commit, record or baseline kept, no source control, a folder not
/// there, git failing or past its time (logged by class).
async fn review_copy(copy: &CopyToRead, time: Duration) -> Option<git::ReviewChange> {
    let start = copy.start_commit.as_deref()?;
    let record = copy.record.as_ref()?;
    let baseline = copy.baseline.as_deref()?;
    if !copy.git {
        return None;
    }
    let (from, segments) = copy.opened_as();
    let folder = open_folder(from, &segments).await.ok()?;
    let checked = git::review_changes(
        &copy.content,
        record,
        start,
        (Arc::clone(&folder.handle), time),
        baseline,
    );
    match tokio::time::timeout(time, checked).await {
        Ok(Ok(change)) => Some(change),
        Ok(Err(e)) => {
            tracing::warn!(
                "a reviewer's copy could not be checked: {}",
                ServiceError::Git(e).logged()
            );
            None
        }
        Err(_) => None,
    }
}

/// The copy `name` in the unit's `worktree` folder, opened from it by name and never through
/// a link; `None` when it cannot be.
pub(crate) async fn open_copy_folder(worktree: &Path, name: &str) -> Option<Arc<OwnedFd>> {
    open_folder(worktree, &[name])
        .await
        .ok()
        .map(|folder| folder.handle)
}

/// What a reviewer's working copies did, read for what it files
/// ([`AgentService::copies_changed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopiesChanged {
    /// No copy changes anything since it left its base.
    Unchanged,
    /// A copy changes a file: committed, edited or added.
    Changed,
    /// A copy could not be read, so nothing is known: taken as changed.
    Unread,
}

impl AgentService {
    /// Whether reviewer `id`'s working copies changed anything since each was cut: `Changed`
    /// when any copy did ([`git::review_changes`]); `Unread` when any copy cannot be checked
    /// or the agent has no working copies to check; else `Unchanged`. Read as the changes
    /// route reads them (guarded where it guards). What was seen once is kept on the agent
    /// and answered from then on: a mark is never lifted, and `Changed` never turns back
    /// into `Unread`.
    ///
    /// # Errors
    ///
    /// `AgentNotFound`; the store's.
    pub async fn copies_changed(&self, id: AgentId) -> Result<CopiesChanged, ServiceError> {
        let agent = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        let now = self.changes_now(&agent).await?;
        let kept = self.inner.store.review_mark(id).await?;
        let seen = if now == CopiesChanged::Changed || kept.as_deref() == Some(CHANGED_MARK) {
            CopiesChanged::Changed
        } else if now == CopiesChanged::Unread || kept.as_deref() == Some(UNREAD_MARK) {
            CopiesChanged::Unread
        } else {
            CopiesChanged::Unchanged
        };
        let mark = match seen {
            CopiesChanged::Unchanged => None,
            CopiesChanged::Changed => Some(CHANGED_MARK),
            CopiesChanged::Unread => Some(UNREAD_MARK),
        };
        if let Some(mark) = mark {
            self.inner.store.keep_review_mark(id, mark).await?;
        }
        Ok(seen)
    }

    /// Keeps reviewer `id`'s mark at least unread: the check of its turn's end did not run,
    /// so what that turn did is not known. A kept `changed` stays.
    ///
    /// # Errors
    ///
    /// The store's failure.
    pub async fn review_check_skipped(&self, id: AgentId) -> Result<(), ServiceError> {
        self.inner.store.keep_review_mark(id, UNREAD_MARK).await?;
        Ok(())
    }

    /// What `agent`'s copies show now, as [`Self::copies_changed`] checks them, before what
    /// was kept is added.
    async fn changes_now(&self, agent: &Agent) -> Result<CopiesChanged, ServiceError> {
        if !agent.has_set || unit_of(agent).is_none() {
            return Ok(CopiesChanged::Unread);
        }
        // Read as the changes route reads them: guarded when the unit was worked in a
        // sandbox or a container.
        let copies = match unit_copies_to_read(&self.inner.store, agent).await {
            Ok(copies) => copies,
            Err(ServiceError::AgentFiles(_)) => return Ok(CopiesChanged::Unread),
            Err(e) => return Err(e),
        };
        if copies.is_empty() {
            return Ok(CopiesChanged::Unread);
        }
        // A check of its own, not the panels' listing: each copy compared with the commit
        // the daemon recorded when it cut it, never with a branch the agent can move; a copy
        // with none recorded, or one that cannot be checked, is not known.
        let time = git::local_timeout().min(COPY_READ_TIME);
        let mut changed = false;
        let mut unread = false;
        for copy in copies {
            match review_copy(&copy, time).await {
                Some(git::ReviewChange::Unchanged) => {}
                Some(git::ReviewChange::Changed) => changed = true,
                Some(git::ReviewChange::BaseUnknown | git::ReviewChange::NotChecked) | None => {
                    unread = true;
                }
            }
        }
        Ok(if changed {
            CopiesChanged::Changed
        } else if unread {
            CopiesChanged::Unread
        } else {
            CopiesChanged::Unchanged
        })
    }
}

/// The marks [`AgentService::copies_changed`] keeps on a reviewer's agent.
const CHANGED_MARK: &str = "changed";
const UNREAD_MARK: &str = "unread";
