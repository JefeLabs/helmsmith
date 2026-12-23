//! A reviewer's copy compared with the commit it was cut from, with no git looking at the
//! work tree: the commit's tree is read from the object database alone (`ls-tree`), the
//! copy's folder is walked by the daemon itself, and the two are compared path by path. So no
//! setting of the repository's or of the copy's (attributes, filters, line endings, case,
//! modes, a work tree named elsewhere, the index's flags) can steer what is seen.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};

use super::agent_folder::{guarded_command, stop_above};
use super::*;

/// What a reviewer's copy did since the commit its branch was cut from
/// ([`review_changes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewChange {
    /// Its `HEAD` is that commit, and its folder holds that commit's files and nothing
    /// else.
    Unchanged,
    /// A commit, or a file added, changed, removed, renamed (in case too), given another
    /// mode or turned into or out of a link.
    Changed,
    /// That commit is not there: nothing is known.
    BaseUnknown,
    /// The check cannot stand on its own here: that commit holds a gitlink (a nested
    /// repository, which is never walked into), its listing is past what is read, or the
    /// walk ran out of time. Nothing is known.
    NotChecked,
}

/// The most bytes of a commit's tree listing read.
const TREE_LISTING_MAX: u64 = 64 * 1024 * 1024;

/// What the copy in `folder` (its folder, opened by the caller with no link followed) did since
/// `base`, the full commit id the daemon recorded when it cut the copy, as `record` (the
/// daemon's record of the copy: its repository's registered folder, its entry and its folder)
/// gives the copy's git folders. `content` says whether git is run guarded
/// ([`ContentGit`]). `daemon_files` are paths from the copy's top that the daemon itself
/// writes there, left out while no tracked file has their name. The walk stops at the first
/// difference, or at `time`'s end.
///
/// - `HEAD`, read through the recorded git folder, must still be `base`: a commit or a reset
///   is a change, whatever the files say.
/// - The tree is `git ls-tree -r -z --full-tree <base>`, run with `GIT_DIR`, `GIT_COMMON_DIR`
///   and `GIT_WORK_TREE` from the record. A gitlink in it is [`ReviewChange::NotChecked`].
/// - Each file of the folder, its name as raw bytes, links never followed, is hashed as git
///   hashes a blob (SHA-1 or SHA-256, as the commit's id is long), with its mode (the
///   owner's execute bit) or, for a link, its target. The copy's own `.git` at its top is
///   left out while it is the file naming the recorded entry; any other `.git` is a path like
///   any other. Anything that is not a file, a link or a folder is a change, never opened.
///   An empty folder is nothing, as git sees it.
///
/// # Errors
///
/// `UnsafeArgument` for a `base` that is not a full commit id; the record's folders that
/// cannot be read or do not match (`Failed`); git's failures and time.
pub async fn review_changes(
    content: &ContentGit,
    record: &CopyRecord,
    base: &str,
    (folder, time): (Arc<OwnedFd>, Duration),
    daemon_files: &[&str],
) -> Result<ReviewChange, GitError> {
    if !is_commit_id(base) {
        return Err(GitError::UnsafeArgument);
    }
    let deadline = Instant::now() + time;
    let folders = record.folders().await?;
    let guard = content.guard(&record.work_tree, &record.work_tree).await?;
    let git = |args: &[&str]| {
        let mut cmd = guarded_command(&record.work_tree, guard.as_ref(), args);
        folders.apply(&mut cmd);
        stop_above(&mut cmd, &record.work_tree);
        cmd.env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        cmd
    };
    let commit = format!("{base}^{{commit}}");
    let found = run(
        git(&["rev-parse", "--verify", "--quiet", &commit]),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?;
    if !found.status.success() {
        return Ok(ReviewChange::BaseUnknown);
    }
    // Compared with the recorded commit itself: a `HEAD` that moved (a commit, a reset, an
    // orphan branch) is a change.
    let head = run(
        git(&["rev-parse", "--verify", "HEAD^{commit}"]),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?;
    if !head.status.success() || head.stdout_text() != base {
        return Ok(ReviewChange::Changed);
    }
    let listed = run(
        git(&["ls-tree", "-r", "-z", "--full-tree", base]),
        local_timeout(),
        None,
        TREE_LISTING_MAX,
    )
    .await?;
    listed.ok()?;
    if listed.stdout.len() as u64 >= TREE_LISTING_MAX {
        return Ok(ReviewChange::NotChecked);
    }
    let Some(tree) = tree_of(&listed.stdout) else {
        return Ok(ReviewChange::NotChecked);
    };
    let exempt: Vec<Vec<u8>> = daemon_files
        .iter()
        .map(|file| file.as_bytes().to_vec())
        .filter(|file| !tree.contains_key(file))
        .collect();
    let long = base.len() == 64;
    tokio::task::spawn_blocking(move || {
        Walk {
            tree: &tree,
            exempt: &exempt,
            long,
            deadline,
            seen: 0,
        }
        .compare(folder.as_fd())
    })
    .await
    .map_err(|_| GitError::Failed { status: None })
}

/// A tracked path's mode and blob id (lowercase hex), from a tree listing.
struct Tracked {
    mode: Vec<u8>,
    id: Vec<u8>,
}

/// The tree listing `ls-tree -r -z` printed, by path; `None` when it holds a gitlink or a
/// line that is not one of its own.
fn tree_of(listing: &[u8]) -> Option<HashMap<Vec<u8>, Tracked>> {
    let mut tree = HashMap::new();
    for entry in listing.split(|b| *b == 0).filter(|entry| !entry.is_empty()) {
        let tab = entry.iter().position(|b| *b == b'\t')?;
        let (head, path) = (&entry[..tab], &entry[tab + 1..]);
        let mut fields = head.split(|b| *b == b' ');
        let (mode, kind, id) = (fields.next()?, fields.next()?, fields.next()?);
        if kind != b"blob" || !matches!(mode, b"100644" | b"100755" | b"120000") {
            return None;
        }
        tree.insert(
            path.to_vec(),
            Tracked {
                mode: mode.to_vec(),
                id: id.to_vec(),
            },
        );
    }
    Some(tree)
}

/// One walk of a copy's folder against its commit's tree.
struct Walk<'a> {
    tree: &'a HashMap<Vec<u8>, Tracked>,
    exempt: &'a [Vec<u8>],
    /// The repository's ids are SHA-256.
    long: bool,
    deadline: Instant,
    /// The tracked paths found, each once.
    seen: usize,
}

/// What one entry of the walk found.
enum Seen {
    Same,
    Differs,
    OutOfTime,
}

impl Walk<'_> {
    /// The whole folder `root` compared with the tree.
    fn compare(mut self, root: std::os::fd::BorrowedFd<'_>) -> ReviewChange {
        match self.folder(root, &[]) {
            Seen::Differs => ReviewChange::Changed,
            Seen::OutOfTime => ReviewChange::NotChecked,
            // A tracked path not found is a file removed.
            Seen::Same if self.seen < self.tree.len() => ReviewChange::Changed,
            Seen::Same => ReviewChange::Unchanged,
        }
    }

    /// The folder `dir`, at `prefix` (empty at the top, else ending in `/`).
    fn folder(&mut self, dir: std::os::fd::BorrowedFd<'_>, prefix: &[u8]) -> Seen {
        let Ok(names) = names_in(dir) else {
            return Seen::Differs;
        };
        for name in names {
            if Instant::now() >= self.deadline {
                return Seen::OutOfTime;
            }
            let found = self.entry(dir, prefix, &name);
            if !matches!(found, Seen::Same) {
                return found;
            }
        }
        Seen::Same
    }

    /// The entry `name` of `dir`, at `prefix`.
    fn entry(&mut self, dir: std::os::fd::BorrowedFd<'_>, prefix: &[u8], name: &[u8]) -> Seen {
        let Ok(stat) = rustix::fs::statat(dir, OsStr::from_bytes(name), AtFlags::SYMLINK_NOFOLLOW)
        else {
            return Seen::Differs;
        };
        let kind = FileType::from_raw_mode(stat.st_mode);
        // The copy's own `.git`, the file naming the recorded entry, is git's, not the
        // copy's.
        if prefix.is_empty() && name == b".git" {
            return if kind == FileType::RegularFile {
                Seen::Same
            } else {
                Seen::Differs
            };
        }
        let mut path = prefix.to_vec();
        path.extend_from_slice(name);
        match kind {
            FileType::Directory => {
                let flags = OFlags::RDONLY
                    | OFlags::DIRECTORY
                    | OFlags::NOFOLLOW
                    | OFlags::NONBLOCK
                    | OFlags::CLOEXEC;
                let Ok(sub) =
                    rustix::fs::openat(dir, OsStr::from_bytes(name), flags, Mode::empty())
                else {
                    return Seen::Differs;
                };
                path.push(b'/');
                self.folder(sub.as_fd(), &path)
            }
            FileType::RegularFile | FileType::Symlink => {
                if self.exempt.contains(&path) {
                    return Seen::Same;
                }
                let Some(tracked) = self.tree.get(&path) else {
                    return Seen::Differs;
                };
                let (mode, id) = if kind == FileType::Symlink {
                    let Ok(target) =
                        rustix::fs::readlinkat(dir, OsStr::from_bytes(name), Vec::new())
                    else {
                        return Seen::Differs;
                    };
                    (&b"120000"[..], Some(blob_id(self.long, target.as_bytes())))
                } else {
                    let mode: &[u8] = if stat.st_mode & 0o100 != 0 {
                        b"100755"
                    } else {
                        b"100644"
                    };
                    (mode, file_blob_id(self.long, dir, name, stat.st_size))
                };
                if tracked.mode != mode || id.as_deref() != Some(&tracked.id[..]) {
                    return Seen::Differs;
                }
                self.seen += 1;
                Seen::Same
            }
            _ => Seen::Differs,
        }
    }
}

/// The names in the folder `dir`, as raw bytes, without `.` and `..`, in a stable order.
fn names_in(dir: std::os::fd::BorrowedFd<'_>) -> rustix::io::Result<Vec<Vec<u8>>> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let own = rustix::fs::openat(dir, ".", flags, Mode::empty())?;
    let mut names = Vec::new();
    for entry in rustix::fs::Dir::read_from(&own)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if name != b"." && name != b".." {
            names.push(name.to_vec());
        }
    }
    names.sort();
    Ok(names)
}

/// The blob id git gives `bytes`, as lowercase hex.
fn blob_id(long: bool, bytes: &[u8]) -> Vec<u8> {
    let mut hash = BlobHash::new(long, bytes.len() as u64);
    hash.update(bytes);
    hash.finish()
}

/// The blob id of the regular file `name` in `dir`, `size` bytes long when it was looked at:
/// opened never through a link and never waiting; `None` when it cannot be read, or holds
/// another length by now.
fn file_blob_id(
    long: bool,
    dir: std::os::fd::BorrowedFd<'_>,
    name: &[u8],
    size: i64,
) -> Option<Vec<u8>> {
    let size = u64::try_from(size).ok()?;
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::openat(dir, OsStr::from_bytes(name), flags, Mode::empty()).ok()?;
    let stat = rustix::fs::fstat(&file).ok()?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut hash = BlobHash::new(long, size);
    let mut file = std::fs::File::from(file).take(size + 1);
    let mut chunk = vec![0u8; 64 * 1024];
    let mut read = 0u64;
    loop {
        let n = file.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        read += n as u64;
        hash.update(&chunk[..n]);
    }
    (read == size).then(|| hash.finish())
}

/// A blob's id being made: `blob <len>\0` then its bytes, with SHA-1 or SHA-256.
enum BlobHash {
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
}

impl BlobHash {
    fn new(long: bool, len: u64) -> Self {
        use sha2::Digest as _;
        let header = format!("blob {len}\0");
        if long {
            let mut hash = sha2::Sha256::new();
            hash.update(header.as_bytes());
            Self::Sha256(hash)
        } else {
            let mut hash = sha1::Sha1::new();
            hash.update(header.as_bytes());
            Self::Sha1(hash)
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        use sha2::Digest as _;
        match self {
            Self::Sha1(hash) => hash.update(bytes),
            Self::Sha256(hash) => hash.update(bytes),
        }
    }

    fn finish(self) -> Vec<u8> {
        use sha2::Digest as _;
        let bytes: Vec<u8> = match self {
            Self::Sha1(hash) => hash.finalize().to_vec(),
            Self::Sha256(hash) => hash.finalize().to_vec(),
        };
        bytes
            .iter()
            .flat_map(|byte| {
                let hex = b"0123456789abcdef";
                [hex[usize::from(byte >> 4)], hex[usize::from(byte & 0xf)]]
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blob_id_is_git_s() {
        // `printf 'one\n' | git hash-object --stdin`
        assert_eq!(
            blob_id(false, b"one\n"),
            b"5626abf0f72e58d7a153368ba57db4c673c0e171".to_vec()
        );
        // The empty blob, in both formats.
        assert_eq!(
            blob_id(false, b""),
            b"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".to_vec()
        );
        assert_eq!(
            blob_id(true, b""),
            b"473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813".to_vec()
        );
    }

    /// A walk of `dir` against a tree of `app.txt` ("one\n"), ending at `deadline`.
    fn walked(dir: &std::path::Path, deadline: Instant) -> ReviewChange {
        let tree = tree_of(b"100644 blob 5626abf0f72e58d7a153368ba57db4c673c0e171\tapp.txt\0")
            .unwrap_or_default();
        let root = rustix::fs::open(dir, OFlags::RDONLY | OFlags::DIRECTORY, Mode::empty())
            .unwrap_or_else(|e| panic!("the folder: {e}"));
        Walk {
            tree: &tree,
            exempt: &[],
            long: false,
            deadline,
            seen: 0,
        }
        .compare(root.as_fd())
    }

    #[test]
    fn a_walk_compares_names_modes_and_bytes_and_ends_at_its_time() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
        let later = Instant::now() + Duration::from_secs(60);
        let app = tmp.path().join("app.txt");
        std::fs::write(&app, b"one\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(walked(tmp.path(), later), ReviewChange::Unchanged);
        // Past its time, nothing is known.
        assert_eq!(walked(tmp.path(), Instant::now()), ReviewChange::NotChecked);
        // Another mode.
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(walked(tmp.path(), later), ReviewChange::Changed);
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o644))
            .unwrap_or_else(|e| panic!("{e}"));
        // An empty folder is nothing; a file in it is a change.
        std::fs::create_dir(tmp.path().join("empty")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(walked(tmp.path(), later), ReviewChange::Unchanged);
        std::fs::write(tmp.path().join("empty/x"), b"").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(walked(tmp.path(), later), ReviewChange::Changed);
        std::fs::remove_file(tmp.path().join("empty/x")).unwrap_or_else(|e| panic!("{e}"));
        // A removed file.
        std::fs::remove_file(&app).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(walked(tmp.path(), later), ReviewChange::Changed);
        // A `.git` folder at the top is not the copy's `.git` file.
        std::fs::write(&app, b"one\n").unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir(tmp.path().join(".git")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(walked(tmp.path(), later), ReviewChange::Changed);
    }

    #[test]
    fn a_tree_listing_with_a_gitlink_or_a_strange_line_is_not_read() {
        let one = b"100644 blob 5626abf0f72e58d7a153368ba57db4c673c0e171\tapp.txt\0";
        let tree = tree_of(one).unwrap_or_default();
        assert_eq!(tree.len(), 1);
        assert!(tree.contains_key(b"app.txt".as_slice()));
        let gitlink = b"160000 commit 0123456789abcdef0123456789abcdef01234567\tvendor/lib\0";
        assert!(tree_of(gitlink).is_none());
        assert!(tree_of(b"no tab here\0").is_none());
    }
}
