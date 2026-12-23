//! The read-only copies of an intent's References in its unit's
//! `worktree/.references/`: written while the set is made, replaced whole at
//! each start, removed with the unit. Everything is done through handles:
//! nothing is ever written or removed through a link, and a link the daemon
//! meets is removed, never its target. Nothing here logs a name or a text.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use helmsmith_protocol::agent::{Agent, Isolation};
use helmsmith_protocol::references::{is_reference_segment, is_secret_name, MAX_REFERENCES};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Timespec, Timestamps};
use rustix::io::Errno;

use crate::AgentService;

/// The folder of a unit's `worktree/` that holds the copies.
pub const REFERENCES_FOLDER: &str = ".references";

/// The artifacts' folder beside it, where an agent writes what is filed.
pub const ARTIFACTS_FOLDER: &str = ".artifacts";

/// The most folders deep an old `.references` is removed; deeper fails.
pub const REFERENCES_REMOVE_DEPTH: usize = 16;

/// One copy of a Reference: written to `.references/<NN>/<name>`, `NN` its
/// 1-based number in two digits, its modification time the source's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceCopy {
    /// 1 to [`MAX_REFERENCES`].
    pub number: u8,
    /// The Reference's last segment, or the artifact's file, unchanged.
    pub name: String,
    pub text: String,
    /// The source's time: the commit's, the artifact's filing, the file's.
    pub modified: SystemTime,
}

/// The copies an agent's start writes, and the pushed secret-file patterns
/// each name is checked against once more before it is written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReferenceCopies {
    pub copies: Vec<ReferenceCopy>,
    pub patterns: Vec<String>,
}

/// The two folders of a set agent's unit that its brief names beside its
/// copies: where its References are (read only) and where it writes what is
/// filed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFolders {
    pub references: PathBuf,
    pub artifacts: PathBuf,
}

/// Whether one of `names` (a unit's live copies) is the references folder's
/// name, in any case: on a file system that ignores case, that copy is the
/// folder, and nothing of `.references` is touched.
pub fn copy_takes_references(names: &[String]) -> bool {
    names
        .iter()
        .any(|name| name.eq_ignore_ascii_case(REFERENCES_FOLDER))
}

fn folder_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

/// Opens the folder at `path` (its last name never through a link).
pub(crate) fn open_folder(path: &Path) -> io::Result<OwnedFd> {
    Ok(rustix::fs::open(path, folder_flags(), Mode::empty())?)
}

/// Removes `worktree/.references`: a link or a file is unlinked (never its
/// target); a folder is emptied through handles, each folder opened from the
/// one before it and never through a link, at most
/// [`REFERENCES_REMOVE_DEPTH`] deep, then removed. Nothing there is fine.
///
/// # Errors
///
/// An I/O error, or one past the depth.
pub(crate) fn remove_references_at(worktree: BorrowedFd<'_>) -> io::Result<()> {
    let stat = match rustix::fs::statat(worktree, REFERENCES_FOLDER, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
        rustix::fs::unlinkat(worktree, REFERENCES_FOLDER, AtFlags::empty())?;
        return Ok(());
    }
    let folder = rustix::fs::openat(worktree, REFERENCES_FOLDER, folder_flags(), Mode::empty())?;
    empty_folder(&folder, 1)?;
    rustix::fs::unlinkat(worktree, REFERENCES_FOLDER, AtFlags::REMOVEDIR)?;
    Ok(())
}

/// Removes everything in `folder`, `depth` folders deep.
fn empty_folder(folder: &OwnedFd, depth: usize) -> io::Result<()> {
    if depth > REFERENCES_REMOVE_DEPTH {
        return Err(io::Error::other("the references folder is too deep"));
    }
    let names: Vec<std::ffi::CString> = Dir::read_from(folder)?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_owned())
        .filter(|name| !matches!(name.to_bytes(), b"." | b".."))
        .collect();
    for name in names {
        let stat = rustix::fs::statat(folder, name.as_c_str(), AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
            let inner = rustix::fs::openat(folder, name.as_c_str(), folder_flags(), Mode::empty())?;
            empty_folder(&inner, depth + 1)?;
            rustix::fs::unlinkat(folder, name.as_c_str(), AtFlags::REMOVEDIR)?;
        } else {
            rustix::fs::unlinkat(folder, name.as_c_str(), AtFlags::empty())?;
        }
    }
    Ok(())
}

/// `refs` written to `worktree/.references`, replacing what is there: each
/// name checked first (a plain segment, no secret file), then the old folder
/// removed ([`remove_references_at`]), then `.references` and each `NN`
/// folder made (`0o755`) and each file created new, never through a link,
/// its time set to its source's and its mode `0o444`. With no copies, the
/// old folder is only removed. Nothing at all is done when a live copy of
/// the unit (`copy_names`) takes the folder's name. A failure removes what
/// this write made, best effort.
///
/// # Errors
///
/// An I/O error; `InvalidInput` for a name that may not be written.
pub(crate) fn write_references_at(
    worktree: BorrowedFd<'_>,
    refs: &ReferenceCopies,
    copy_names: &[String],
) -> io::Result<()> {
    if copy_takes_references(copy_names) {
        return Ok(());
    }
    let refused = refs.copies.iter().any(|copy| {
        !is_reference_segment(&copy.name)
            || is_secret_name(&copy.name, &refs.patterns)
            || !(1..=MAX_REFERENCES).contains(&usize::from(copy.number))
    });
    if refused {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a copy's name may not be written",
        ));
    }
    remove_references_at(worktree)?;
    if refs.copies.is_empty() {
        return Ok(());
    }
    let written = write_new(worktree, refs);
    if written.is_err() {
        let _ = remove_references_at(worktree);
    }
    written
}

/// The new `.references` folder and its copies.
fn write_new(worktree: BorrowedFd<'_>, refs: &ReferenceCopies) -> io::Result<()> {
    let folder_mode = Mode::from_raw_mode(0o755);
    rustix::fs::mkdirat(worktree, REFERENCES_FOLDER, folder_mode)?;
    let folder = rustix::fs::openat(worktree, REFERENCES_FOLDER, folder_flags(), Mode::empty())?;
    rustix::fs::fchmod(&folder, folder_mode)?;
    for copy in &refs.copies {
        let number = format!("{:02}", copy.number);
        rustix::fs::mkdirat(&folder, number.as_str(), folder_mode)?;
        let numbered = rustix::fs::openat(&folder, number.as_str(), folder_flags(), Mode::empty())?;
        rustix::fs::fchmod(&numbered, folder_mode)?;
        let file = rustix::fs::openat(
            &numbered,
            copy.name.as_str(),
            OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::WRONLY | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o444),
        )?;
        let mut file = std::fs::File::from(file);
        io::Write::write_all(&mut file, copy.text.as_bytes())?;
        let time = timespec(copy.modified);
        rustix::fs::futimens(
            file.as_fd(),
            &Timestamps {
                last_access: time,
                last_modification: time,
            },
        )?;
        rustix::fs::fchmod(file.as_fd(), Mode::from_raw_mode(0o444))?;
    }
    Ok(())
}

fn timespec(at: SystemTime) -> Timespec {
    let since = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    Timespec {
        tv_sec: i64::try_from(since.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: since.subsec_nanos().into(),
    }
}

/// [`write_references_at`] into the unit's `worktree/` at `worktree`, opened
/// with no link followed at its last name.
///
/// # Errors
///
/// As [`write_references_at`]'s, and the open's.
pub(crate) fn write_references(
    worktree: &Path,
    refs: &ReferenceCopies,
    copy_names: &[String],
) -> io::Result<()> {
    let folder = open_folder(worktree)?;
    write_references_at(folder.as_fd(), refs, copy_names)
}

/// [`remove_references_at`] in the unit's `worktree/` at `worktree`, unless
/// a live copy (`copy_names`) takes the folder's name; a `worktree/` that is
/// not there is fine.
///
/// # Errors
///
/// As [`remove_references_at`]'s, and the open's.
pub(crate) fn remove_references(worktree: &Path, copy_names: &[String]) -> io::Result<()> {
    if copy_takes_references(copy_names) {
        return Ok(());
    }
    let folder = match open_folder(worktree) {
        Ok(folder) => folder,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    remove_references_at(folder.as_fd())
}

/// The two folders a set agent on this computer with no sandbox has beside
/// its copies, both canonical: `worktree/.references` (read only) and
/// `worktree/.artifacts`. For an intent's worktree agent with a set and no
/// sandbox; else `None`.
pub fn document_folders_of(agent: &Agent) -> Option<DocumentFolders> {
    let reads = agent.has_set
        && agent.isolation == Isolation::Worktree
        && agent.sandbox.is_none()
        && agent.intent_id.is_some();
    if !reads {
        return None;
    }
    let worktree = std::fs::canonicalize(&agent.worktree_path).ok()?;
    Some(DocumentFolders {
        references: worktree.join(REFERENCES_FOLDER),
        artifacts: worktree.join(ARTIFACTS_FOLDER),
    })
}

impl AgentService {
    /// [`document_folders_of`]: what role-access and the secret-file rules
    /// give a limited set agent beside its copies.
    pub fn document_folders(&self, agent: &Agent) -> Option<DocumentFolders> {
        document_folders_of(agent)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use helmsmith_kernel::store::fixtures;
    use helmsmith_protocol::agent::Isolation;
    use helmsmith_protocol::ids::{IntentId, RepoId};
    use helmsmith_protocol::sandbox::{AgentSandbox, SandboxKind};

    use super::*;

    fn copy(number: u8, name: &str, text: &str) -> ReferenceCopy {
        ReferenceCopy {
            number,
            name: name.into(),
            text: text.into(),
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        }
    }

    fn copies(list: Vec<ReferenceCopy>) -> ReferenceCopies {
        ReferenceCopies {
            copies: list,
            patterns: Vec::new(),
        }
    }

    /// A unit's `worktree/` folder in a scratch folder.
    fn worktree(tmp: &Path) -> std::path::PathBuf {
        let w = tmp.join("unit").join("worktree");
        std::fs::create_dir_all(&w).unwrap();
        w
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    }

    #[test]
    fn copies_are_read_only_files_in_numbered_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        write_references(&w, &copies(vec![copy(1, "design.md", "# Design\n")]), &[]).unwrap();
        let file = w.join(".references/01/design.md");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "# Design\n");
        assert_eq!(mode(&file), 0o444);
        assert_eq!(mode(&w.join(".references/01")), 0o755);
        assert_eq!(mode(&w.join(".references")), 0o755);
    }

    #[test]
    fn a_copy_keeps_its_original_name() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        let list = vec![copy(1, "design.md", "a"), copy(2, ".env.example", "B=1\n")];
        write_references(&w, &copies(list), &[]).unwrap();
        assert_eq!(
            std::fs::read_to_string(w.join(".references/02/.env.example")).unwrap(),
            "B=1\n"
        );
    }

    #[test]
    fn a_copy_carries_its_source_s_time() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        write_references(&w, &copies(vec![copy(3, "plan.md", "p")]), &[]).unwrap();
        let meta = std::fs::metadata(w.join(".references/03/plan.md")).unwrap();
        assert_eq!(meta.mtime(), 1_700_000_000);
    }

    #[test]
    fn a_linked_references_folder_is_replaced_and_its_target_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        let theirs = tmp.path().join("theirs");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("keep.txt"), "mine").unwrap();
        std::os::unix::fs::symlink(&theirs, w.join(".references")).unwrap();
        write_references(&w, &copies(vec![copy(1, "design.md", "d")]), &[]).unwrap();
        assert_eq!(
            std::fs::read_to_string(theirs.join("keep.txt")).unwrap(),
            "mine"
        );
        assert_eq!(std::fs::read_dir(&theirs).unwrap().count(), 1);
        let meta = std::fs::symlink_metadata(w.join(".references")).unwrap();
        assert!(meta.is_dir(), "a folder of its own, not the link");
        assert!(w.join(".references/01/design.md").is_file());
    }

    #[test]
    fn a_link_inside_the_old_folder_is_removed_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        let theirs = tmp.path().join("theirs");
        std::fs::create_dir_all(theirs.join("deep")).unwrap();
        std::fs::write(theirs.join("deep/keep.txt"), "mine").unwrap();
        std::fs::create_dir_all(w.join(".references/01")).unwrap();
        std::os::unix::fs::symlink(&theirs, w.join(".references/01/inside")).unwrap();
        write_references(&w, &copies(vec![copy(1, "design.md", "d")]), &[]).unwrap();
        assert_eq!(
            std::fs::read_to_string(theirs.join("deep/keep.txt")).unwrap(),
            "mine"
        );
        assert!(!w.join(".references/01/inside").exists());
        assert!(w.join(".references/01/design.md").is_file());
    }

    #[test]
    fn a_linked_worktree_is_never_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let theirs = tmp.path().join("theirs");
        std::fs::create_dir_all(theirs.join(".references")).unwrap();
        std::fs::write(theirs.join(".references/keep.txt"), "mine").unwrap();
        std::fs::create_dir_all(tmp.path().join("unit")).unwrap();
        let w = tmp.path().join("unit/worktree");
        std::os::unix::fs::symlink(&theirs, &w).unwrap();
        let written = write_references(&w, &copies(vec![copy(1, "design.md", "d")]), &[]);
        assert!(written.is_err());
        assert_eq!(
            std::fs::read_to_string(theirs.join(".references/keep.txt")).unwrap(),
            "mine"
        );
        assert!(!theirs.join(".references/01").exists());
    }

    #[test]
    fn a_secret_copy_name_is_never_written() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        std::fs::create_dir_all(w.join(".references/01")).unwrap();
        std::fs::write(w.join(".references/01/old.md"), "old").unwrap();
        let list = vec![copy(1, "design.md", "d"), copy(2, ".env", "SECRET=1")];
        let written = write_references(&w, &copies(list), &[]);
        assert_eq!(
            written.map_err(|e| e.kind()),
            Err(std::io::ErrorKind::InvalidInput)
        );
        assert_eq!(
            std::fs::read_to_string(w.join(".references/01/old.md")).unwrap(),
            "old"
        );
        assert!(!w.join(".references/01/design.md").exists());
        assert!(!w.join(".references/02").exists());
        // A pushed pattern refuses too.
        let mut patterns = copies(vec![copy(1, "a.vault", "x")]);
        patterns.patterns = vec!["*.vault".into()];
        assert!(write_references(&w, &patterns, &[]).is_err());
    }

    #[test]
    fn a_copy_named_like_the_folder_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        std::fs::create_dir_all(w.join(".references")).unwrap();
        std::fs::write(w.join(".references/README.md"), "a repository's").unwrap();
        let names = vec!["shop-web".to_owned(), ".References".to_owned()];
        write_references(&w, &copies(vec![copy(1, "design.md", "d")]), &names).unwrap();
        assert_eq!(
            std::fs::read_to_string(w.join(".references/README.md")).unwrap(),
            "a repository's"
        );
        assert!(!w.join(".references/01").exists());
    }

    #[test]
    fn no_copies_only_removes_the_old_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        write_references(&w, &copies(vec![copy(1, "design.md", "d")]), &[]).unwrap();
        write_references(&w, &copies(vec![]), &[]).unwrap();
        assert!(!w.join(".references").exists());
    }

    #[test]
    fn document_folders_name_the_unit_s_two_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let w = worktree(tmp.path());
        let mut agent = fixtures::agent(RepoId::new(), "a");
        agent.has_set = true;
        agent.isolation = Isolation::Worktree;
        agent.intent_id = Some(IntentId::new());
        agent.worktree_path = w.clone();
        let canonical = std::fs::canonicalize(&w).unwrap();
        assert_eq!(
            document_folders_of(&agent),
            Some(DocumentFolders {
                references: canonical.join(".references"),
                artifacts: canonical.join(".artifacts"),
            })
        );
        let mut boxed = agent.clone();
        boxed.sandbox = Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: None,
        });
        assert_eq!(document_folders_of(&boxed), None);
        let mut folder = agent.clone();
        folder.has_set = false;
        folder.isolation = Isolation::Folder;
        assert_eq!(document_folders_of(&folder), None);
        let mut chat = agent;
        chat.intent_id = None;
        assert_eq!(document_folders_of(&chat), None);
    }
}
