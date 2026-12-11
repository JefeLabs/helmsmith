//! One folder of an agent's folder, read for `GET /v1/agents/{id}/files`, and what its
//! branch changes, for `GET /v1/agents/{id}/changes`. A path is relative to the agent's
//! folder and never leaves it; a link is listed and never followed. Nothing here logs: a
//! path, a name, a branch and what a folder holds are the person's own.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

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
    /// there (HTTP 400).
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

/// The folder `path` names in the agent's folder, its entries sorted and cut at
/// [`MAX_FOLDER_ENTRIES`]. Git's own folder is left out at every level, and what git ignores
/// there when the repository is under source control (a plain folder runs no git).
pub(crate) async fn list_folder_of(
    agent: &Agent,
    repo: &Repo,
    path: &str,
) -> Result<FolderListing, ServiceError> {
    let segments = segments(path)?;
    let folder = resolve(&agent.worktree_path, &segments).await?;
    let mut entries = read_entries(&folder).await?;
    if !repo.is_plain() {
        let names: Vec<String> = entries.iter().map(|entry| entry.name.clone()).collect();
        let ignored = git::ignored_names(&folder, &names).await?;
        entries.retain(|entry| !ignored.contains(&entry.name));
    }
    let mut listing = sorted_and_cut(entries);
    listing.entries = with_sizes(&folder, listing.entries).await;
    Ok(listing)
}

/// What `agent`'s branch changes since it left `base`, against its folder as it is now: the
/// committed, uncommitted and untracked files (not those git ignores), by path in byte
/// order, cut at [`MAX_CHANGED_FILES`]. When `base` does not resolve there, or shares no
/// commit with the folder's `HEAD`, they are counted from `HEAD`, and `base` is still named.
/// Only the untracked files kept after the cut are read, to count their lines. A repository
/// added without source control runs no git.
pub(crate) async fn list_changes_of(
    agent: &Agent,
    repo: &Repo,
    base: &str,
) -> Result<ChangesListing, ServiceError> {
    if repo.is_plain() {
        return Ok(ChangesListing::plain());
    }
    // An agent's folder that is gone is refused before git runs there.
    let folder = resolve(&agent.worktree_path, &[]).await?;
    let start = git::start_of(&folder, base).await?;
    let mut changes: Vec<Change> = git::tracked_changes(&folder, &start)
        .await?
        .into_iter()
        .map(Change::Tracked)
        .collect();
    changes.extend(
        git::untracked_paths(&folder)
            .await?
            .into_iter()
            .map(Change::untracked),
    );
    changes.sort_by(|a, b| a.path().cmp(b.path()));
    let truncated = changes.len() > MAX_CHANGED_FILES;
    changes.truncate(MAX_CHANGED_FILES);
    let mut files = Vec::with_capacity(changes.len());
    for change in changes {
        files.push(match change {
            Change::Tracked(file) => file,
            Change::Untracked(path) => untracked_file(&folder, path).await,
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
const BINARY_PROBE: usize = 8 * 1024;

/// What an untracked file adds.
enum Adds {
    Lines(u64),
    Binary,
    /// Not read: it went away meanwhile, or cannot be opened.
    Unread,
}

/// `path`, untracked in `folder`, added: a link is one line (where it points), never
/// opened; a file whose first 8 KiB hold a NUL is binary, with no counts; any other file
/// counts its lines. One that cannot be read is added with no counts.
async fn untracked_file(folder: &Path, path: String) -> ChangedFile {
    let file = folder.join(&path);
    let adds = match tokio::fs::symlink_metadata(&file).await {
        Ok(meta) if meta.file_type().is_symlink() => Adds::Lines(1),
        Ok(meta) if meta.is_file() => lines_of(&file).await.unwrap_or(Adds::Unread),
        _ => Adds::Unread,
    };
    match adds {
        Adds::Lines(lines) => added(path, Some(lines)),
        Adds::Binary => ChangedFile {
            binary: true,
            ..added(path, None)
        },
        Adds::Unread => added(path, None),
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

/// The lines of `file` (a last one without its newline counts), or [`Adds::Binary`] when its
/// first [`BINARY_PROBE`] bytes hold a NUL. Read a piece at a time, never whole.
async fn lines_of(file: &Path) -> io::Result<Adds> {
    let mut file = tokio::fs::File::open(file).await?;
    let mut buf = vec![0u8; 64 * 1024];
    let (mut seen, mut lines, mut last) = (0usize, 0usize, None);
    loop {
        let n = file.read(&mut buf).await?;
        let Some(piece) = buf.get(..n).filter(|piece| !piece.is_empty()) else {
            break;
        };
        let probed = BINARY_PROBE.saturating_sub(seen).min(n);
        if piece[..probed].contains(&0) {
            return Ok(Adds::Binary);
        }
        seen = seen.saturating_add(n);
        lines += piece.iter().filter(|b| **b == b'\n').count();
        last = piece.last().copied();
    }
    let lines = lines + usize::from(last.is_some_and(|b| b != b'\n'));
    Ok(Adds::Lines(u64::try_from(lines).unwrap_or(u64::MAX)))
}

fn invalid_path() -> ServiceError {
    ServiceError::AgentFiles(FilesRefusal::InvalidPath)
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

/// The folder `segments` names in `agent_folder`, canonical. Each segment is a folder of the
/// one before, never a link, and the folder found is inside the agent's folder (both sides
/// canonical: a temporary folder can sit behind a link). An agent's folder that is gone, or
/// a segment that names nothing, is refused as the path.
async fn resolve(agent_folder: &Path, segments: &[&str]) -> Result<PathBuf, ServiceError> {
    let root = tokio::fs::canonicalize(agent_folder)
        .await
        .map_err(not_a_folder)?;
    let mut at = root.clone();
    for segment in segments {
        at.push(segment);
        let meta = tokio::fs::symlink_metadata(&at)
            .await
            .map_err(not_a_folder)?;
        // A link is not a folder here: it is never followed.
        if !meta.is_dir() {
            return Err(invalid_path());
        }
    }
    let target = tokio::fs::canonicalize(&at).await.map_err(not_a_folder)?;
    if !target.starts_with(&root) {
        return Err(invalid_path());
    }
    Ok(target)
}

/// A path that names nothing, or passes through a file, is refused as the path; any other
/// failure is the system's.
fn not_a_folder(e: io::Error) -> ServiceError {
    match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => invalid_path(),
        _ => ServiceError::Git(GitError::Io(e)),
    }
}

/// The entries of `folder`, unsorted and without sizes. Left out: git's own folder, a name
/// that is not UTF-8, an entry that is neither a file, a folder nor a link (a socket, a
/// pipe), and one that went away while it was read.
async fn read_entries(folder: &Path) -> Result<Vec<FolderEntry>, ServiceError> {
    let mut dir = tokio::fs::read_dir(folder).await.map_err(not_a_folder)?;
    let mut entries = Vec::new();
    while let Some(entry) = dir.next_entry().await.map_err(not_a_folder)? {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_git(&name) {
            continue;
        }
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        let kind = if file_type.is_symlink() {
            EntryKind::Link
        } else if file_type.is_dir() {
            EntryKind::Folder
        } else if file_type.is_file() {
            EntryKind::File
        } else {
            continue;
        };
        entries.push(FolderEntry {
            name,
            kind,
            size: None,
        });
    }
    Ok(entries)
}

/// The entries of `folder` kept after the cut, each file with its size: only theirs are
/// read, however many the folder holds. A file that went away since its folder was read is
/// left out; a link is never followed.
async fn with_sizes(folder: &Path, entries: Vec<FolderEntry>) -> Vec<FolderEntry> {
    let mut sized = Vec::with_capacity(entries.len());
    for mut entry in entries {
        if entry.kind == EntryKind::File {
            let Ok(meta) = tokio::fs::symlink_metadata(folder.join(&entry.name)).await else {
                continue;
            };
            entry.size = Some(meta.len());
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
}
