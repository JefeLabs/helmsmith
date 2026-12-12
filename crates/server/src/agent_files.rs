//! One folder of an agent's folder, read for `GET /v1/agents/{id}/files`, and what its
//! branch changes, for `GET /v1/agents/{id}/changes`. A path is relative to the agent's
//! folder and never leaves it; a link is listed and never followed. The agent's folder
//! itself is found by its path, so a folder that is itself a link is followed to its
//! target (git runs there too); below it, nothing is followed. It is opened once, and
//! everything in it is read through that handle, one folder at a time and never through a
//! link, so a folder inside it that the agent swaps for a link meanwhile is never read.
//! Nothing here logs: a path, a name, a branch and what a folder holds are the person's own.

use std::fmt;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;
use smithagents_core::agent::{Agent, Repo};
use smithagents_core::agent_files::{
    ChangeStatus, ChangedFile, ChangesListing, EntryKind, FolderEntry, FolderListing,
    MAX_CHANGED_FILES, MAX_FOLDER_ENTRIES,
};
use tokio::io::AsyncReadExt;

use crate::git::{self, GitError};
use crate::service::ServiceError;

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
}

impl FilesRefusal {
    /// The stable code the refusal is answered and logged with.
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidPath => "invalid_path",
            Self::Unavailable => "agent_files_unavailable",
            Self::TimedOut => "agent_files_timeout",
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
/// there when the repository is under source control (a plain folder runs no git).
pub(crate) async fn list_folder_of(
    agent: &Agent,
    repo: &Repo,
    path: &str,
) -> Result<FolderListing, ServiceError> {
    let segments = segments(path)?;
    let folder = open_folder(&agent.worktree_path, &segments).await?;
    let handle = Arc::clone(&folder.handle);
    let mut entries = blocking(move || read_entries(&handle))
        .await?
        .map_err(refused)?;
    if !repo.is_plain() {
        let names: Vec<String> = entries.iter().map(|entry| entry.name.clone()).collect();
        let ignored = git::ignored_names(&folder.path, &names)
            .await
            .map_err(git_refused)?;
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

/// What `agent`'s branch changes since it left `base`, against its folder as it is now: the
/// committed, uncommitted and untracked files (not those git ignores), by path in byte
/// order, cut at [`MAX_CHANGED_FILES`]. When `base` does not resolve there, or shares no
/// commit with the folder's `HEAD`, they are counted from `HEAD`, and `base` is still named.
/// Only the untracked files kept after the cut are read, to count their lines: at most
/// [`FILE_READ_MAX`] bytes of one and [`ANSWER_READ_MAX`] of all. A repository added without
/// source control runs no git.
pub(crate) async fn list_changes_of(
    agent: &Agent,
    repo: &Repo,
    base: &str,
) -> Result<ChangesListing, ServiceError> {
    // A stated defence: the route answers a plain repository before it reads the intent, and
    // this keeps any other caller from running git in one.
    if repo.is_plain() {
        return Ok(ChangesListing::plain());
    }
    // The agent's folder is opened before git runs there: one that is gone, or a file in its
    // place, is refused first.
    let folder = open_folder(&agent.worktree_path, &[]).await?;
    let start = git::start_of(&folder.path, base)
        .await
        .map_err(git_refused)?;
    let mut changes: Vec<Change> = git::tracked_changes(&folder.path, &start)
        .await
        .map_err(git_refused)?
        .into_iter()
        .map(Change::Tracked)
        .collect();
    changes.extend(
        git::untracked_paths(&folder.path)
            .await
            .map_err(git_refused)?
            .into_iter()
            .map(Change::untracked),
    );
    changes.sort_by(|a, b| a.path().cmp(b.path()));
    let truncated = changes.len() > MAX_CHANGED_FILES;
    changes.truncate(MAX_CHANGED_FILES);
    let mut left = ANSWER_READ_MAX;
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
    Ok(ChangesListing {
        git: true,
        base: Some(base.to_owned()),
        files,
        truncated,
    })
}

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

fn invalid_path() -> ServiceError {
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
/// `path` is where it was found, for git's working folder.
struct Opened {
    path: PathBuf,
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
}
