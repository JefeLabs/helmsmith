//! One folder of an agent's folder, read for `GET /v1/agents/{id}/files`. A path is relative
//! to the agent's folder and never leaves it; a link is listed and never followed. Nothing
//! here logs: a path, a name and what a folder holds are the person's own.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use smithagents_core::agent::{Agent, Repo};
use smithagents_core::agent_files::{EntryKind, FolderEntry, FolderListing, MAX_FOLDER_ENTRIES};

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
