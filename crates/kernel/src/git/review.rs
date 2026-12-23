//! A reviewer's copy compared with the commit it was cut from, with no git looking at the
//! work tree: the commit's tree is read from the object database alone (`ls-tree`), the
//! copy's folder is walked by the daemon itself, and the two are compared path by path. So no
//! setting of the repository's or of the copy's (attributes, filters, line endings, case,
//! modes, a work tree named elsewhere, the index's flags) can steer what is seen.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::Read;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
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

/// The copy in `folder` (its folder, opened by the caller with no link followed) as it is
/// now, recorded right after the daemon checked it out and before its agent's first turn:
/// each file's path, mode, hash (SHA-256 as git hashes a blob) and size, in a tree listing's
/// form (`<mode> blob <hash> <size>\t<path>\0`). The walk is the review's own, within the
/// same bounds and `time`; `None` when it cannot be recorded whole (past its time or depth,
/// out of descriptors, a folder that cannot be read, anything but a file, a link or a
/// folder, or past [`BASELINE_MAX`]). The copy's own `.git` file is left out.
pub async fn record_baseline(folder: Arc<OwnedFd>, time: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now() + time;
    let cancel = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = CancelOnDrop(Arc::clone(&cancel));
    let empty = HashMap::new();
    tokio::task::spawn_blocking(move || {
        Walk::new(&empty, &[], true, (deadline, &cancel)).record(folder.as_fd())
    })
    .await
    .ok()
    .flatten()
}

/// The most bytes a recorded baseline holds.
pub const BASELINE_MAX: usize = 64 * 1024 * 1024;

/// What the copy in `folder` (its folder, opened by the caller with no link followed) did since
/// the daemon recorded `baseline` of it ([`record_baseline`]), right after its checkout. `base`
/// is the full commit id it was cut from, and `record` (the daemon's record of the copy: its
/// repository's registered folder, its entry and its folder) gives its git folders. `content`
/// says whether git is run guarded ([`ContentGit`]). The walk stops at the first difference,
/// or at `time`'s end.
///
/// - `HEAD`, read through the recorded git folder, must still be `base`: a commit or a reset
///   is a change, whatever the files say. That is all git is asked.
/// - The copy is then compared, file by file, with `baseline`: no git looks at the work tree,
///   and what git's checkout wrote (line endings, a smudge filter) is what was recorded. Each
///   file of the folder, its name as raw bytes, links never followed, is hashed with its mode
///   (the owner's execute bit) or, for a link, its target. The copy's own `.git` at its top is
///   left out while it is a file; any other `.git` is a path like any other. Anything that is
///   not a file, a link or a folder is a change, never opened. An empty folder is nothing.
///   A file of another size than recorded is a change with nothing read; a folder no
///   recorded path is in is only searched for a file.
/// - The walk is iterative and bounded: at most [`MAX_DEPTH`] folders deep (one descriptor
///   open per level), checking `time`'s end and a flag set when this future is dropped at
///   every entry and every chunk it hashes. Past any of them, out of descriptors, or with a
///   baseline that does not read, it is [`ReviewChange::NotChecked`].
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
    baseline: &[u8],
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
    let Some(tree) = tree_of(baseline) else {
        return Ok(ReviewChange::NotChecked);
    };
    // A future dropped (the caller's time is up) stops the walk too: its thread checks the
    // flag as it goes.
    let cancel = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = CancelOnDrop(Arc::clone(&cancel));
    tokio::task::spawn_blocking(move || {
        Walk::new(&tree, &[], true, (deadline, &cancel)).compare(folder.as_fd())
    })
    .await
    .map_err(|_| GitError::Failed { status: None })
}

/// Sets its flag when dropped: a walk under way sees it and stops.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// The deepest folder a walk enters, from the copy's top; each level holds one descriptor
/// open, so it bounds those too. Past it, nothing is known.
const MAX_DEPTH: usize = 64;

/// A tracked path's mode, blob id (lowercase hex) and size, from a tree listing.
struct Tracked {
    mode: Vec<u8>,
    id: Vec<u8>,
    size: u64,
}

/// The tree listing `ls-tree -r -l -z` printed, by path; `None` when it holds a gitlink or
/// a line that is not one of its own.
fn tree_of(listing: &[u8]) -> Option<HashMap<Vec<u8>, Tracked>> {
    let mut tree = HashMap::new();
    for entry in listing.split(|b| *b == 0).filter(|entry| !entry.is_empty()) {
        let tab = entry.iter().position(|b| *b == b'\t')?;
        let (head, path) = (&entry[..tab], &entry[tab + 1..]);
        // The size is padded with spaces.
        let mut fields = head.split(|b| *b == b' ').filter(|field| !field.is_empty());
        let (mode, kind, id, size) = (
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
        );
        if kind != b"blob" || !matches!(mode, b"100644" | b"100755" | b"120000") {
            return None;
        }
        let size = std::str::from_utf8(size).ok()?.parse().ok()?;
        tree.insert(
            path.to_vec(),
            Tracked {
                mode: mode.to_vec(),
                id: id.to_vec(),
                size,
            },
        );
    }
    Some(tree)
}

/// One walk of a copy's folder against its commit's tree: iterative, at most
/// [`MAX_DEPTH`] folders deep, stopping at the first difference, at its deadline, and when
/// its flag is set.
struct Walk<'a> {
    tree: &'a HashMap<Vec<u8>, Tracked>,
    exempt: &'a [Vec<u8>],
    /// Every folder a tracked or exempt path is in, from the top, each ending in `/`: any
    /// other folder can only hold changes.
    folders: HashSet<Vec<u8>>,
    /// The repository's ids are SHA-256.
    long: bool,
    deadline: Instant,
    cancel: &'a AtomicBool,
    /// The tracked paths found, each once.
    seen: usize,
}

/// What one step of the walk found.
enum Seen {
    Same,
    Differs,
    /// Out of time, or stopped.
    OutOfTime,
    /// Past [`MAX_DEPTH`], or out of descriptors (`EMFILE`, `ENFILE`): never a change.
    TooDeep,
}

/// What a failed open says: out of descriptors is nothing known ([`Seen::TooDeep`]),
/// anything else is something the copy holds that git's would not.
fn failed_open(e: rustix::io::Errno) -> Seen {
    if e == rustix::io::Errno::MFILE || e == rustix::io::Errno::NFILE {
        Seen::TooDeep
    } else {
        Seen::Differs
    }
}

/// What an entry is, once looked at.
enum Step {
    Seen(Seen),
    /// A folder to walk into: open, at its path (ending in `/`).
    Folder(OwnedFd, Vec<u8>),
}

/// An open folder of the walk, with its names and the next one to look at.
struct Level {
    dir: OwnedFd,
    prefix: Vec<u8>,
    names: Vec<Vec<u8>>,
    at: usize,
}

impl<'a> Walk<'a> {
    fn new(
        tree: &'a HashMap<Vec<u8>, Tracked>,
        exempt: &'a [Vec<u8>],
        long: bool,
        (deadline, cancel): (Instant, &'a AtomicBool),
    ) -> Self {
        let mut folders = HashSet::new();
        for path in tree.keys().chain(exempt) {
            for (at, byte) in path.iter().enumerate() {
                if *byte == b'/' {
                    folders.insert(path[..=at].to_vec());
                }
            }
        }
        Walk {
            tree,
            exempt,
            folders,
            long,
            deadline,
            cancel,
            seen: 0,
        }
    }

    /// Whether the walk must stop: its time is up, or its flag is set.
    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || Instant::now() >= self.deadline
    }

    /// The whole folder `root` compared with the tree.
    fn compare(mut self, root: BorrowedFd<'_>) -> ReviewChange {
        match self.walk(root) {
            Seen::Differs => ReviewChange::Changed,
            Seen::OutOfTime | Seen::TooDeep => ReviewChange::NotChecked,
            // A tracked path not found is a file removed.
            Seen::Same if self.seen < self.tree.len() => ReviewChange::Changed,
            Seen::Same => ReviewChange::Unchanged,
        }
    }

    /// Every entry from `root` down, one folder level open at a time per depth.
    fn walk(&mut self, root: BorrowedFd<'_>) -> Seen {
        let top = match reopen(root) {
            Ok(top) => top,
            Err(e) => return failed_open(e),
        };
        let names = match self.names_in(top.as_fd()) {
            Ok(names) => names,
            Err(seen) => return seen,
        };
        let mut stack = vec![Level {
            dir: top,
            prefix: Vec::new(),
            names,
            at: 0,
        }];
        while let Some(level) = stack.last_mut() {
            if self.stopped() {
                return Seen::OutOfTime;
            }
            let Some(name) = level.names.get(level.at).cloned() else {
                stack.pop();
                continue;
            };
            level.at += 1;
            let (dir, prefix) = (level.dir.as_fd(), level.prefix.clone());
            match self.entry(dir, &prefix, &name) {
                Step::Seen(Seen::Same) => {}
                Step::Seen(other) => return other,
                Step::Folder(sub, path) => {
                    if stack.len() >= MAX_DEPTH {
                        return Seen::TooDeep;
                    }
                    if !self.folders.contains(&path) {
                        // Nothing tracked is in it: any file in it is a change.
                        match self.holds_a_file(sub, stack.len()) {
                            Seen::Same => continue,
                            other => return other,
                        }
                    }
                    let names = match self.names_in(sub.as_fd()) {
                        Ok(names) => names,
                        Err(seen) => return seen,
                    };
                    stack.push(Level {
                        dir: sub,
                        prefix: path,
                        names,
                        at: 0,
                    });
                }
            }
        }
        Seen::Same
    }

    /// Every file from `root` down, listed as [`record_baseline`] keeps it; `None` when it
    /// cannot be listed whole.
    fn record(&self, root: BorrowedFd<'_>) -> Option<Vec<u8>> {
        let top = reopen(root).ok()?;
        let names = self.names_in(top.as_fd()).ok()?;
        let mut stack = vec![Level {
            dir: top,
            prefix: Vec::new(),
            names,
            at: 0,
        }];
        let mut listing = Vec::new();
        while let Some(level) = stack.last_mut() {
            if self.stopped() || listing.len() > BASELINE_MAX {
                return None;
            }
            let Some(name) = level.names.get(level.at).cloned() else {
                stack.pop();
                continue;
            };
            level.at += 1;
            let depth = stack.len();
            let level = stack.last()?;
            let stat = rustix::fs::statat(
                &level.dir,
                OsStr::from_bytes(&name),
                AtFlags::SYMLINK_NOFOLLOW,
            )
            .ok()?;
            let kind = FileType::from_raw_mode(stat.st_mode);
            if level.prefix.is_empty() && name == b".git" {
                if kind == FileType::RegularFile {
                    continue;
                }
                return None;
            }
            let mut path = level.prefix.clone();
            path.extend_from_slice(&name);
            let (mode, id, size): (&[u8], Vec<u8>, u64) = match kind {
                FileType::Directory => {
                    if depth >= MAX_DEPTH {
                        return None;
                    }
                    let sub = open_folder_at(level.dir.as_fd(), &name).ok()?;
                    let names = self.names_in(sub.as_fd()).ok()?;
                    path.push(b'/');
                    stack.push(Level {
                        dir: sub,
                        prefix: path,
                        names,
                        at: 0,
                    });
                    continue;
                }
                FileType::Symlink => {
                    let target =
                        rustix::fs::readlinkat(&level.dir, OsStr::from_bytes(&name), Vec::new())
                            .ok()?;
                    let target = target.as_bytes();
                    (b"120000", blob_id(self.long, target), target.len() as u64)
                }
                FileType::RegularFile => {
                    let size = u64::try_from(stat.st_size).ok()?;
                    let mode: &[u8] = if stat.st_mode & 0o100 != 0 {
                        b"100755"
                    } else {
                        b"100644"
                    };
                    (
                        mode,
                        file_blob_id(self, level.dir.as_fd(), &name, size).ok()??,
                        size,
                    )
                }
                _ => return None,
            };
            listing.extend_from_slice(mode);
            listing.extend_from_slice(b" blob ");
            listing.extend_from_slice(&id);
            listing.extend_from_slice(format!(" {size}\t").as_bytes());
            listing.extend_from_slice(&path);
            listing.push(0);
        }
        Some(listing)
    }

    /// Whether the folder `dir`, `depth` levels down, holds anything but folders, at any
    /// depth: `Differs` when it does, `Same` when it holds only folders (git sees none).
    /// Walked the same way, within the same bounds: one descriptor per level, the next
    /// folder opened only when it is entered.
    fn holds_a_file(&self, dir: OwnedFd, depth: usize) -> Seen {
        let names = match self.names_in(dir.as_fd()) {
            Ok(names) => names,
            Err(seen) => return seen,
        };
        let mut stack = vec![Level {
            dir,
            prefix: Vec::new(),
            names,
            at: 0,
        }];
        while let Some(level) = stack.last_mut() {
            if self.stopped() {
                return Seen::OutOfTime;
            }
            let Some(name) = level.names.get(level.at).cloned() else {
                stack.pop();
                continue;
            };
            level.at += 1;
            let level_depth = depth + stack.len();
            let Some(level) = stack.last() else {
                break;
            };
            let Ok(stat) = rustix::fs::statat(
                &level.dir,
                OsStr::from_bytes(&name),
                AtFlags::SYMLINK_NOFOLLOW,
            ) else {
                return Seen::Differs;
            };
            if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
                return Seen::Differs;
            }
            if level_depth >= MAX_DEPTH {
                return Seen::TooDeep;
            }
            let sub = match open_folder_at(level.dir.as_fd(), &name) {
                Ok(sub) => sub,
                Err(e) => return failed_open(e),
            };
            let names = match self.names_in(sub.as_fd()) {
                Ok(names) => names,
                Err(seen) => return seen,
            };
            stack.push(Level {
                dir: sub,
                prefix: Vec::new(),
                names,
                at: 0,
            });
        }
        Seen::Same
    }

    /// The entry `name` of `dir`, at `prefix`.
    fn entry(&mut self, dir: BorrowedFd<'_>, prefix: &[u8], name: &[u8]) -> Step {
        let Ok(stat) = rustix::fs::statat(dir, OsStr::from_bytes(name), AtFlags::SYMLINK_NOFOLLOW)
        else {
            return Step::Seen(Seen::Differs);
        };
        let kind = FileType::from_raw_mode(stat.st_mode);
        // The copy's own `.git`, the file naming the recorded entry, is git's, not the
        // copy's.
        if prefix.is_empty() && name == b".git" {
            return Step::Seen(if kind == FileType::RegularFile {
                Seen::Same
            } else {
                Seen::Differs
            });
        }
        let mut path = prefix.to_vec();
        path.extend_from_slice(name);
        match kind {
            FileType::Directory => match open_folder_at(dir, name) {
                Ok(sub) => {
                    path.push(b'/');
                    Step::Folder(sub, path)
                }
                Err(e) => Step::Seen(failed_open(e)),
            },
            FileType::RegularFile | FileType::Symlink => {
                Step::Seen(self.file(dir, name, &path, (kind, &stat)))
            }
            _ => Step::Seen(Seen::Differs),
        }
    }

    /// The file or link `name` of `dir`, at `path`, as `stat` saw it, against the tree.
    fn file(
        &mut self,
        dir: BorrowedFd<'_>,
        name: &[u8],
        path: &[u8],
        (kind, stat): (FileType, &rustix::fs::Stat),
    ) -> Seen {
        if self.exempt.iter().any(|exempt| exempt == path) {
            return Seen::Same;
        }
        let Some(tracked) = self.tree.get(path) else {
            return Seen::Differs;
        };
        // Another size is another file: nothing is hashed for it.
        if u64::try_from(stat.st_size).ok() != Some(tracked.size) {
            return Seen::Differs;
        }
        let (mode, id): (&[u8], Option<Vec<u8>>) = if kind == FileType::Symlink {
            let Ok(target) = rustix::fs::readlinkat(dir, OsStr::from_bytes(name), Vec::new())
            else {
                return Seen::Differs;
            };
            (b"120000", Some(blob_id(self.long, target.as_bytes())))
        } else {
            let mode: &[u8] = if stat.st_mode & 0o100 != 0 {
                b"100755"
            } else {
                b"100644"
            };
            if tracked.mode != mode {
                return Seen::Differs;
            }
            match file_blob_id(self, dir, name, tracked.size) {
                Ok(id) => (mode, id),
                Err(seen) => return seen,
            }
        };
        if tracked.mode != mode || id.as_deref() != Some(&tracked.id[..]) {
            return Seen::Differs;
        }
        self.seen += 1;
        Seen::Same
    }

    /// The names in the folder `dir`, as raw bytes, without `.` and `..`, in a stable
    /// order; stopped as the walk is.
    fn names_in(&self, dir: BorrowedFd<'_>) -> Result<Vec<Vec<u8>>, Seen> {
        let own = reopen(dir).map_err(failed_open)?;
        let mut names = Vec::new();
        for entry in rustix::fs::Dir::read_from(&own).map_err(failed_open)? {
            if self.stopped() {
                return Err(Seen::OutOfTime);
            }
            let entry = entry.map_err(|_| Seen::Differs)?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.push(name.to_vec());
            }
        }
        names.sort();
        Ok(names)
    }
}

/// The folder `dir` opened again on its own descriptor.
fn reopen(dir: BorrowedFd<'_>) -> rustix::io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::openat(dir, ".", flags, Mode::empty())
}

/// The folder `name` of `dir`, never through a link and never waiting.
fn open_folder_at(dir: BorrowedFd<'_>, name: &[u8]) -> rustix::io::Result<OwnedFd> {
    let flags =
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    rustix::fs::openat(dir, OsStr::from_bytes(name), flags, Mode::empty())
}

/// The blob id git gives `bytes`, as lowercase hex.
fn blob_id(long: bool, bytes: &[u8]) -> Vec<u8> {
    let mut hash = BlobHash::new(long, bytes.len() as u64);
    hash.update(bytes);
    hash.finish()
}

/// The blob id of the regular file `name` in `dir`, `size` bytes long when it was looked at:
/// opened never through a link and never waiting, its time and flag checked at each chunk.
/// `Ok(None)` when it cannot be read, or holds another length by now.
fn file_blob_id(
    walk: &Walk<'_>,
    dir: BorrowedFd<'_>,
    name: &[u8],
    size: u64,
) -> Result<Option<Vec<u8>>, Seen> {
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = match rustix::fs::openat(dir, OsStr::from_bytes(name), flags, Mode::empty()) {
        Ok(file) => file,
        Err(e) => {
            return match failed_open(e) {
                Seen::TooDeep => Err(Seen::TooDeep),
                _ => Ok(None),
            };
        }
    };
    match rustix::fs::fstat(&file) {
        Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile => {}
        _ => return Ok(None),
    }
    let mut hash = BlobHash::new(walk.long, size);
    let mut file = std::fs::File::from(file).take(size + 1);
    let mut chunk = vec![0u8; 64 * 1024];
    let mut read = 0u64;
    loop {
        if walk.stopped() {
            return Err(Seen::OutOfTime);
        }
        let Ok(n) = file.read(&mut chunk) else {
            return Ok(None);
        };
        if n == 0 {
            break;
        }
        read += n as u64;
        #[cfg(test)]
        tests::HASHED.with(|hashed| hashed.set(hashed.get() + n as u64));
        hash.update(&chunk[..n]);
    }
    Ok((read == size).then(|| hash.finish()))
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
    use std::cell::Cell;

    use super::*;

    thread_local! {
        /// The bytes hashed from files on this thread.
        pub(super) static HASHED: Cell<u64> = const { Cell::new(0) };
    }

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

    /// The tree of `app.txt` ("one\n"), as `ls-tree -r -l -z` lists it.
    const APP_TREE: &[u8] =
        b"100644 blob 5626abf0f72e58d7a153368ba57db4c673c0e171       4\tapp.txt\0";

    /// A walk of `dir` against the tree `listing`, ending at `deadline`, stopped by `cancel`.
    fn walked_with(
        dir: &std::path::Path,
        listing: &[u8],
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> ReviewChange {
        let tree = tree_of(listing).unwrap_or_default();
        let root = rustix::fs::open(dir, OFlags::RDONLY | OFlags::DIRECTORY, Mode::empty())
            .unwrap_or_else(|e| panic!("the folder: {e}"));
        Walk::new(&tree, &[], false, (deadline, cancel)).compare(root.as_fd())
    }

    /// A walk of `dir` against the tree of `app.txt`, ending at `deadline`.
    fn walked(dir: &std::path::Path, deadline: Instant) -> ReviewChange {
        walked_with(dir, APP_TREE, deadline, &AtomicBool::new(false))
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
    fn a_big_file_past_the_deadline_is_not_checked() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
        // 1 GiB with no blocks: hashing it takes longer than the walk's time.
        let big =
            std::fs::File::create(tmp.path().join("big.bin")).unwrap_or_else(|e| panic!("{e}"));
        big.set_len(1 << 30).unwrap_or_else(|e| panic!("{e}"));
        let listing = b"100644 blob 0123456789abcdef0123456789abcdef01234567 1073741824\tbig.bin\0";
        let started = Instant::now();
        let deadline = started + Duration::from_millis(50);
        assert_eq!(
            walked_with(tmp.path(), listing, deadline, &AtomicBool::new(false)),
            ReviewChange::NotChecked
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "stopped at its time"
        );
    }

    #[test]
    fn a_size_that_differs_is_a_change_with_nothing_hashed() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
        std::fs::write(tmp.path().join("app.txt"), b"one more\n").unwrap_or_else(|e| panic!("{e}"));
        HASHED.with(|hashed| hashed.set(0));
        assert_eq!(
            walked(tmp.path(), Instant::now() + Duration::from_secs(60)),
            ReviewChange::Changed
        );
        assert_eq!(HASHED.with(Cell::get), 0, "nothing was read");
        // The same size is read and hashed.
        std::fs::write(tmp.path().join("app.txt"), b"two\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            walked(tmp.path(), Instant::now() + Duration::from_secs(60)),
            ReviewChange::Changed
        );
        assert_eq!(HASHED.with(Cell::get), 4);
    }

    #[test]
    fn a_folder_nested_past_the_depth_is_not_checked() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
        std::fs::write(tmp.path().join("app.txt"), b"one\n").unwrap_or_else(|e| panic!("{e}"));
        let mut deep = tmp.path().to_path_buf();
        for _ in 0..200 {
            deep.push("d");
        }
        std::fs::create_dir_all(&deep).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            walked(tmp.path(), Instant::now() + Duration::from_secs(60)),
            ReviewChange::NotChecked
        );
        // Within the depth, folders that hold nothing are nothing.
        std::fs::remove_dir_all(tmp.path().join("d")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(tmp.path().join("d/d/d")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            walked(tmp.path(), Instant::now() + Duration::from_secs(60)),
            ReviewChange::Unchanged
        );
    }

    /// The descriptors this process holds open.
    fn open_descriptors() -> usize {
        std::fs::read_dir("/dev/fd").map_or(0, Iterator::count)
    }

    /// Where a child of this test finds the wide folder it walks.
    const WIDE_FOLDER: &str = "REVIEW_WALK_WIDE_FOLDER";
    /// The child's descriptor limit: `48`, or `tight` (two more than it holds).
    const WIDE_LIMIT: &str = "REVIEW_WALK_WIDE_LIMIT";

    /// Runs this test again in a child, on `dir` with the descriptor limit `limit`.
    fn wide_child(dir: &std::path::Path, limit: &str) {
        let me = std::env::current_exe().unwrap_or_else(|e| panic!("this test: {e}"));
        let child = std::process::Command::new(me)
            .args([
                "--exact",
                "git::review::tests::a_wide_folder_under_a_low_descriptor_limit_is_never_a_change",
                "--test-threads=1",
            ])
            .env(WIDE_FOLDER, dir)
            .env(WIDE_LIMIT, limit)
            .output()
            .unwrap_or_else(|e| panic!("the child: {e}"));
        let out = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && out.contains("1 passed"),
            "{limit}: {out}"
        );
    }

    #[test]
    fn a_wide_folder_under_a_low_descriptor_limit_is_never_a_change() {
        if let (Some(dir), Ok(limit)) = (std::env::var_os(WIDE_FOLDER), std::env::var(WIDE_LIMIT)) {
            // The child: few descriptors, then the walk.
            let before = open_descriptors();
            let tight = limit == "tight";
            let most = if tight { before as u64 + 2 } else { 48 };
            rustix::process::setrlimit(
                rustix::process::Resource::Nofile,
                rustix::process::Rlimit {
                    current: Some(most),
                    maximum: None,
                },
            )
            .unwrap_or_else(|e| panic!("the limit: {e}"));
            let found = walked(
                std::path::Path::new(&dir),
                Instant::now() + Duration::from_secs(60),
            );
            if tight {
                // Out of descriptors: nothing is known, never a change.
                assert_eq!(found, ReviewChange::NotChecked);
            } else {
                // One descriptor per level is enough to walk it whole.
                assert_eq!(found, ReviewChange::Unchanged);
            }
            assert_eq!(open_descriptors(), before, "no descriptor is left open");
            return;
        }
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
        std::fs::write(tmp.path().join("app.txt"), b"one\n").unwrap_or_else(|e| panic!("{e}"));
        for n in 0..3000 {
            std::fs::create_dir_all(tmp.path().join("wide").join(n.to_string()))
                .unwrap_or_else(|e| panic!("{e}"));
        }
        wide_child(tmp.path(), "48");
        wide_child(tmp.path(), "tight");
    }

    #[test]
    fn a_recorded_folder_is_unchanged_until_it_changes() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
        std::fs::write(tmp.path().join(".git"), b"gitdir: elsewhere\n")
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(tmp.path().join("src/empty")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(tmp.path().join("src/app.txt"), b"one\r\n")
            .unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink("src/app.txt", tmp.path().join("link"))
            .unwrap_or_else(|e| panic!("{e}"));
        let open = || {
            rustix::fs::open(
                tmp.path(),
                OFlags::RDONLY | OFlags::DIRECTORY,
                Mode::empty(),
            )
            .unwrap_or_else(|e| panic!("the folder: {e}"))
        };
        let later = Instant::now() + Duration::from_secs(60);
        let none = AtomicBool::new(false);
        let empty = HashMap::new();
        let baseline = Walk::new(&empty, &[], true, (later, &none))
            .record(open().as_fd())
            .unwrap_or_else(|| panic!("recorded"));
        let compared = || {
            let tree = tree_of(&baseline).unwrap_or_default();
            Walk::new(&tree, &[], true, (later, &none)).compare(open().as_fd())
        };
        assert_eq!(compared(), ReviewChange::Unchanged);
        std::fs::write(tmp.path().join("src/app.txt"), b"one\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(compared(), ReviewChange::Changed);
        // Past its time, nothing is recorded.
        assert!(Walk::new(&empty, &[], true, (Instant::now(), &none))
            .record(open().as_fd())
            .is_none());
    }

    #[test]
    fn a_walk_stops_when_its_flag_is_set() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a folder: {e}"));
        std::fs::write(tmp.path().join("app.txt"), b"one\n").unwrap_or_else(|e| panic!("{e}"));
        let later = Instant::now() + Duration::from_secs(60);
        assert_eq!(
            walked_with(tmp.path(), APP_TREE, later, &AtomicBool::new(true)),
            ReviewChange::NotChecked
        );
        // A dropped review's guard sets it.
        let flag = Arc::new(AtomicBool::new(false));
        drop(CancelOnDrop(Arc::clone(&flag)));
        assert!(flag.load(Ordering::Acquire));
    }

    #[test]
    fn a_tree_listing_with_a_gitlink_or_a_strange_line_is_not_read() {
        let tree = tree_of(APP_TREE).unwrap_or_default();
        assert_eq!(tree.len(), 1);
        assert_eq!(tree.get(b"app.txt".as_slice()).map(|t| t.size), Some(4));
        let gitlink =
            b"160000 commit 0123456789abcdef0123456789abcdef01234567       -\tvendor/lib\0";
        assert!(tree_of(gitlink).is_none());
        assert!(tree_of(b"no tab here\0").is_none());
        // With no size, not one of `ls-tree -l`'s lines.
        assert!(
            tree_of(b"100644 blob 5626abf0f72e58d7a153368ba57db4c673c0e171\tapp.txt\0").is_none()
        );
    }
}
