//! An artifact's files while they are copied in: a private `.new-<uuid>`
//! folder under the artifacts folder, which a commit renames into place and
//! anything else removes.
//!
//! Each file is checked as it is copied, never held whole: its size against
//! the file's and the artifact's limits, an image's or a video's leading
//! bytes, and text chunk by chunk. A file from an agent's folder is opened by
//! handle, relative to its folder's, with no link followed; a link, a hard
//! link or anything but a regular file is refused before a byte is read.

use std::io::{self, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use futures::{Stream, StreamExt};
use helmsmith_protocol::artifacts::{
    check_json, is_file_name, media_matches, shown_name, ArtifactFile, FileRefusal, Media,
    MediaClass, RefusedFile, Stored, TextCheck,
};
use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use crate::StorageLimits;

/// What one read copies at most.
const CHUNK: usize = 64 * 1024;

/// The leading bytes an image's or a video's type is judged by.
const LEADING: usize = 16;

/// What starts the name of a staging folder.
pub(crate) const STAGING_PREFIX: &str = ".new-";

/// The flags a folder is opened with: never through a link, and never
/// waiting on what is not a folder.
fn folder_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC
}

/// Opens the folder `path`, relative to `parent` when given, never through a
/// link at its last part: a link or anything but a folder fails.
///
/// # Errors
///
/// The system's error: `ELOOP` for a link, `ENOTDIR` for a file, `ENOENT`
/// for nothing there.
pub fn open_dir_no_follow(parent: Option<&OwnedFd>, path: &Path) -> io::Result<OwnedFd> {
    match parent {
        None => rustix::fs::open(path, folder_flags(), Mode::empty()),
        Some(parent) => rustix::fs::openat(parent, path, folder_flags(), Mode::empty()),
    }
    .map_err(io::Error::from)
}

/// Creates `name` in the folder `dir`, never over a file there. It blocks.
fn create_in(dir: &OwnedFd, name: &str) -> Result<std::fs::File, FileRefusal> {
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    match rustix::fs::openat(dir, name, flags, Mode::from_raw_mode(0o600)) {
        Ok(fd) => Ok(std::fs::File::from(fd)),
        Err(Errno::EXIST) => Err(FileRefusal::NotAFileName),
        Err(_) => Err(FileRefusal::Unreadable),
    }
}

/// Opens `name` in the folder `dir` to read it, never through a link. It
/// blocks.
fn open_in(dir: &OwnedFd, name: &str) -> io::Result<std::fs::File> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    Ok(rustix::fs::openat(dir, name, flags, Mode::empty())?.into())
}

/// Runs `work` on the blocking pool; a task that does not end is a file
/// that could not be read or written.
async fn off_workers<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, FileRefusal> + Send + 'static,
) -> Result<T, FileRefusal> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or(Err(FileRefusal::Unreadable))
}

/// One file while it is copied: its count, its checks and its digest.
struct Incoming {
    media: Media,
    bytes: u64,
    leading: Vec<u8>,
    leading_checked: bool,
    text: Option<TextCheck>,
    digest: Sha256,
}

impl Incoming {
    fn new(media: Media) -> Incoming {
        let text =
            matches!(media.class(), MediaClass::Text | MediaClass::Html).then(TextCheck::new);
        Incoming {
            media,
            bytes: 0,
            leading: Vec::with_capacity(LEADING),
            leading_checked: false,
            text,
            digest: Sha256::new(),
        }
    }

    /// Takes the next chunk, with `before` the bytes the artifact's other
    /// files already hold.
    fn take(
        &mut self,
        chunk: &[u8],
        limits: &StorageLimits,
        before: u64,
    ) -> Result<(), FileRefusal> {
        self.bytes += chunk.len() as u64;
        if self.bytes > limits.file_bytes {
            return Err(FileRefusal::TooLarge);
        }
        if before + self.bytes > limits.artifact_bytes {
            return Err(FileRefusal::ArtifactTooLarge);
        }
        if !self.leading_checked {
            let wanted = LEADING - self.leading.len();
            self.leading.extend(chunk.iter().take(wanted));
            if self.leading.len() == LEADING {
                self.check_leading()?;
            }
        }
        if let Some(text) = &mut self.text {
            text.push(chunk)?;
        }
        self.digest.update(chunk);
        Ok(())
    }

    fn check_leading(&mut self) -> Result<(), FileRefusal> {
        self.leading_checked = true;
        if media_matches(self.media, &self.leading) {
            Ok(())
        } else {
            Err(FileRefusal::NotAllowed)
        }
    }

    /// Ends the copy: the file's bytes and digest.
    fn end(mut self) -> Result<(u64, [u8; 32]), FileRefusal> {
        if !self.leading_checked {
            self.check_leading()?;
        }
        if let Some(text) = self.text.take() {
            text.finish()?;
        }
        Ok((self.bytes, self.digest.finalize().into()))
    }
}

/// An artifact's files while they are copied in. Dropped before a commit
/// places it, it removes its folder.
pub struct Staging {
    path: PathBuf,
    dir: OwnedFd,
    limits: StorageLimits,
    kept: Vec<ArtifactFile>,
    digests: Vec<[u8; 32]>,
    refused: Vec<RefusedFile>,
    total: u64,
    placed: bool,
    /// A staged file could not be created or written: the whole artifact
    /// is not kept, so the next filing tries it again.
    disk_failed: bool,
    /// Every byte read into it, the refused files' included.
    read: u64,
}

impl Staging {
    /// Makes a private staging folder under `artifacts_dir`.
    pub(crate) fn create(artifacts_dir: &Path, limits: StorageLimits) -> io::Result<Staging> {
        use std::os::unix::fs::DirBuilderExt;

        let path = artifacts_dir.join(format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        let dir = match open_dir_no_follow(None, &path) {
            Ok(dir) => dir,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&path);
                return Err(e);
            }
        };
        Ok(Staging {
            path,
            dir,
            limits,
            kept: Vec::new(),
            digests: Vec::new(),
            refused: Vec::new(),
            total: 0,
            placed: false,
            disk_failed: false,
            read: 0,
        })
    }

    /// The staging folder.
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The files kept so far, in the order they were added.
    pub fn kept(&self) -> &[ArtifactFile] {
        &self.kept
    }

    /// The files refused so far, and why.
    pub fn refused(&self) -> &[RefusedFile] {
        &self.refused
    }

    /// Every byte read into the staging, the refused files' included: what a
    /// filing is charged.
    pub(crate) fn read_bytes(&self) -> u64 {
        self.read
    }

    /// Whether a file was refused for `why`.
    pub(crate) fn refused_as(&self, why: FileRefusal) -> bool {
        self.refused.iter().any(|r| r.why == why.sentence())
    }

    /// Whether a staged file could not be created or written.
    pub(crate) fn disk_failed(&self) -> bool {
        self.disk_failed
    }

    /// The bytes the kept files hold.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Each kept file's SHA-256, taken as it was copied, in the order of
    /// [`Staging::kept`].
    pub(crate) fn digests(&self) -> &[[u8; 32]] {
        &self.digests
    }

    /// Lists a file a manifest's check refused.
    pub(crate) fn push_refused(&mut self, refused: RefusedFile) {
        self.refused.push(refused);
    }

    /// Lists `name` as refused for `why`.
    pub fn refuse(&mut self, name: &str, why: FileRefusal) {
        self.refused.push(RefusedFile {
            name: shown_name(name),
            why: why.sentence().to_owned(),
        });
    }

    /// The checks of a name before anything is read or written: a file name,
    /// of a type kept, and not one a kept file's name is in any case.
    fn begin(&self, name: &str) -> Result<Incoming, FileRefusal> {
        if !is_file_name(name) {
            return Err(FileRefusal::NotAFileName);
        }
        let media = Media::of_name(name).ok_or(FileRefusal::NotAllowed)?;
        if self.kept.iter().any(|f| f.name.eq_ignore_ascii_case(name)) {
            return Err(FileRefusal::NotAFileName);
        }
        Ok(Incoming::new(media))
    }

    /// Creates `name` in the staging folder, never over a file there: a disk
    /// that takes two names as one refuses the second.
    fn create_file(&self, name: &str) -> Result<std::fs::File, FileRefusal> {
        create_in(&self.dir, name)
    }

    /// Opens the staged copy of `name` to read it.
    fn open_staged(&self, name: &str) -> io::Result<std::fs::File> {
        open_in(&self.dir, name)
    }

    fn remove_staged(&self, name: &str) {
        let _ = rustix::fs::unlinkat(&self.dir, name, AtFlags::empty());
    }

    /// A staged file that could not be created for a reason other than its
    /// name marks the staging as failed on the daemon's side.
    fn note_disk<T>(&mut self, created: Result<T, FileRefusal>) -> Result<T, FileRefusal> {
        if matches!(created, Err(FileRefusal::Unreadable)) {
            self.disk_failed = true;
        }
        created
    }

    /// A handle of the staging folder, for work on the blocking pool.
    fn dir_handle(&self) -> Result<OwnedFd, FileRefusal> {
        self.dir.try_clone().map_err(|_| FileRefusal::Unreadable)
    }

    /// Keeps a copied file, once a JSON file is read back as JSON.
    fn keep(&mut self, name: &str, media: Media, bytes: u64, digest: [u8; 32]) {
        self.kept.push(ArtifactFile {
            name: name.to_owned(),
            media,
            bytes,
            stored: Stored::Data,
        });
        self.digests.push(digest);
        self.total += bytes;
    }

    /// Copies `from` in as `name`, checking it as it streams. A refused file
    /// leaves no part of it, and is listed as refused.
    ///
    /// # Errors
    ///
    /// Why the file was refused.
    pub async fn add_file<R: AsyncRead + Unpin>(
        &mut self,
        name: &str,
        from: R,
    ) -> Result<(), FileRefusal> {
        let chunks = futures::stream::try_unfold(from, |mut from| async move {
            let mut chunk = vec![0; CHUNK];
            let n = from.read(&mut chunk).await?;
            if n == 0 {
                return Ok::<_, io::Error>(None);
            }
            chunk.truncate(n);
            Ok(Some((chunk, from)))
        });
        self.add_stream(name, chunks).await
    }

    /// Copies the chunks of `chunks` in as `name`, as [`Staging::add_file`]
    /// does. A failed chunk refuses the file as unreadable.
    ///
    /// # Errors
    ///
    /// Why the file was refused.
    pub async fn add_stream<B: AsRef<[u8]>, E>(
        &mut self,
        name: &str,
        chunks: impl Stream<Item = Result<B, E>>,
    ) -> Result<(), FileRefusal> {
        let copied = self.copy_stream(name, chunks).await;
        if let Err(why) = copied {
            self.refuse(name, why);
        }
        copied
    }

    async fn copy_stream<B: AsRef<[u8]>, E>(
        &mut self,
        name: &str,
        chunks: impl Stream<Item = Result<B, E>>,
    ) -> Result<(), FileRefusal> {
        let mut incoming = self.begin(name)?;
        let media = incoming.media;
        let dir = self.dir_handle()?;
        let owned = name.to_owned();
        let created = off_workers(move || create_in(&dir, &owned)).await;
        let created = self.note_disk(created)?;
        let mut target = tokio::fs::File::from_std(created);
        let disk = AtomicBool::new(false);
        let read = AtomicU64::new(0);
        let on_disk = |_| {
            disk.store(true, Ordering::Relaxed);
            FileRefusal::Unreadable
        };
        let copied = async {
            let mut chunks = std::pin::pin!(chunks);
            while let Some(chunk) = chunks.next().await {
                let chunk = chunk.map_err(|_| FileRefusal::Unreadable)?;
                let bytes = chunk.as_ref();
                read.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                incoming.take(bytes, &self.limits, self.total)?;
                target.write_all(bytes).await.map_err(on_disk)?;
            }
            target.flush().await.map_err(on_disk)?;
            incoming.end()
        }
        .await;
        drop(target);
        self.read += read.load(Ordering::Relaxed);
        let checked = match copied {
            Ok(done) if media == Media::Json => {
                let dir = self.dir_handle()?;
                let owned = name.to_owned();
                let opened = off_workers(move || {
                    let staged = open_in(&dir, &owned).map_err(|_| FileRefusal::Unreadable)?;
                    Ok(staged)
                })
                .await
                .inspect_err(|_| disk.store(true, Ordering::Relaxed));
                match opened {
                    Ok(staged) => off_workers(move || check_json(BufReader::new(staged)))
                        .await
                        .map(|()| done),
                    Err(why) => Err(why),
                }
            }
            other => other,
        };
        match checked {
            Ok((bytes, digest)) => {
                self.keep(name, media, bytes, digest);
                Ok(())
            }
            Err(why) => {
                self.disk_failed |= disk.load(Ordering::Relaxed);
                if let Ok(dir) = self.dir_handle() {
                    let owned = name.to_owned();
                    let _ = off_workers(move || {
                        let _ = rustix::fs::unlinkat(&dir, owned.as_str(), AtFlags::empty());
                        Ok(())
                    })
                    .await;
                }
                Err(why)
            }
        }
    }

    /// Copies `name` from the folder `dir` in, opened relative to it with no
    /// link followed. A link, a file with more than one hard link, and
    /// anything but a regular file are refused before a byte is read. It
    /// blocks: run it on the blocking pool.
    ///
    /// # Errors
    ///
    /// Why the file was refused; it is listed as refused too.
    pub fn add_from_dir(&mut self, dir: &OwnedFd, name: &str) -> Result<(), FileRefusal> {
        let copied = self.copy_from_dir(dir, name);
        if let Err(why) = copied {
            self.refuse(name, why);
        }
        copied
    }

    fn copy_from_dir(&mut self, dir: &OwnedFd, name: &str) -> Result<(), FileRefusal> {
        let mut incoming = self.begin(name)?;
        let media = incoming.media;
        let flags =
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
        let source = match rustix::fs::openat(dir, name, flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::LOOP) => return Err(FileRefusal::Link),
            Err(Errno::NOENT) => return Err(FileRefusal::Missing),
            Err(_) => return Err(FileRefusal::Unreadable),
        };
        let stat = rustix::fs::fstat(&source).map_err(|_| FileRefusal::Unreadable)?;
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile => {}
            FileType::Symlink => return Err(FileRefusal::Link),
            _ => return Err(FileRefusal::NotAllowed),
        }
        if stat.st_nlink != 1 {
            return Err(FileRefusal::Link);
        }
        if u64::try_from(stat.st_size).unwrap_or(u64::MAX) > self.limits.file_bytes {
            return Err(FileRefusal::TooLarge);
        }
        let mut source = std::fs::File::from(source);
        let created = self.create_file(name);
        let mut target = self.note_disk(created)?;
        let mut chunk = vec![0; CHUNK];
        let disk = AtomicBool::new(false);
        let read = AtomicU64::new(0);
        let on_disk = |_| {
            disk.store(true, Ordering::Relaxed);
            FileRefusal::Unreadable
        };
        let copied = (|| {
            loop {
                let n = source
                    .read(&mut chunk)
                    .map_err(|_| FileRefusal::Unreadable)?;
                if n == 0 {
                    break;
                }
                read.fetch_add(n as u64, Ordering::Relaxed);
                incoming.take(&chunk[..n], &self.limits, self.total)?;
                target.write_all(&chunk[..n]).map_err(on_disk)?;
            }
            target.flush().map_err(on_disk)?;
            let done = incoming.end()?;
            if media == Media::Json {
                let staged = self.open_staged(name).map_err(on_disk)?;
                check_json(BufReader::new(staged))?;
            }
            Ok(done)
        })();
        drop(target);
        self.read += read.load(Ordering::Relaxed);
        match copied {
            Ok((bytes, digest)) => {
                self.keep(name, media, bytes, digest);
                Ok(())
            }
            Err(why) => {
                self.disk_failed |= disk.load(Ordering::Relaxed);
                self.remove_staged(name);
                Err(why)
            }
        }
    }

    /// The first `max` bytes of the kept file `name`, read from its staged
    /// copy.
    ///
    /// # Errors
    ///
    /// When it cannot be opened or read.
    pub fn read_kept(&self, name: &str, max: usize) -> io::Result<Vec<u8>> {
        if !self.kept.iter().any(|f| f.name == name) {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let mut bytes = Vec::new();
        self.open_staged(name)?
            .take(max as u64)
            .read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Writes the artifact's `manifest.json` into the staging folder.
    pub(crate) fn write_manifest(&self, bytes: &[u8]) -> io::Result<()> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(
            &self.dir,
            "manifest.json",
            flags,
            Mode::from_raw_mode(0o600),
        )?;
        let mut file = std::fs::File::from(fd);
        file.write_all(bytes)?;
        file.flush()
    }

    /// Removes the staging folder now, on this thread. It blocks: call it
    /// on the blocking pool.
    pub(crate) fn discard(mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
        self.placed = true;
    }

    /// Renames the staging folder to `to`; it is no longer removed when
    /// dropped.
    pub(crate) fn place(&mut self, to: &Path) -> io::Result<()> {
        std::fs::rename(&self.path, to)?;
        self.placed = true;
        Ok(())
    }
}

impl Drop for Staging {
    /// A staging folder not placed is removed: on the blocking pool when a
    /// runtime is running, else here.
    fn drop(&mut self) {
        if self.placed {
            return;
        }
        let path = std::mem::take(&mut self.path);
        let remove = move || {
            let _ = std::fs::remove_dir_all(&path);
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => drop(handle.spawn_blocking(remove)),
            Err(_) => remove(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use helmsmith_protocol::artifacts::FileRefusal;
    use tempfile::TempDir;

    use super::*;
    use crate::StorageLimits;

    const SMALL: StorageLimits = StorageLimits {
        file_bytes: 64,
        artifact_bytes: 128,
        owner_bytes: 256,
        total_bytes: 1024,
    };

    fn world(limits: StorageLimits) -> (TempDir, Staging) {
        let tmp = tempfile::tempdir().unwrap();
        let artifacts = tmp.path().join("artifacts");
        std::fs::create_dir(&artifacts).unwrap();
        let staging = Staging::create(&artifacts, limits).unwrap();
        (tmp, staging)
    }

    /// Every file's bytes under `dir`, read without following a link.
    fn staged_bytes(dir: &Path) -> Vec<u8> {
        let mut all = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let meta = std::fs::symlink_metadata(entry.path()).unwrap();
            if meta.is_file() {
                all.extend(std::fs::read(entry.path()).unwrap());
            } else if meta.is_dir() {
                all.extend(staged_bytes(&entry.path()));
            }
        }
        all
    }

    fn holds(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn add_from_dir_opens_with_no_follow() {
        let (tmp, mut staging) = world(SMALL);
        let secret = tmp.path().join("secret.md");
        std::fs::write(&secret, "SECRET-MARKER").unwrap();
        let agent = tmp.path().join("agent");
        std::fs::create_dir(&agent).unwrap();
        std::os::unix::fs::symlink(&secret, agent.join("notes.md")).unwrap();
        let folder = open_dir_no_follow(None, &agent).unwrap();

        assert_eq!(
            staging.add_from_dir(&folder, "notes.md"),
            Err(FileRefusal::Link)
        );
        assert!(staging.kept().is_empty());
        assert_eq!(staging.refused()[0].why, "a link, not a file");
        assert!(!holds(&staged_bytes(staging.path()), b"SECRET-MARKER"));

        let real = tmp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, tmp.path().join("linked")).unwrap();
        assert!(open_dir_no_follow(None, &tmp.path().join("linked")).is_err());
        let top = open_dir_no_follow(None, tmp.path()).unwrap();
        assert!(open_dir_no_follow(Some(&top), Path::new("linked")).is_err());
        assert!(open_dir_no_follow(Some(&top), Path::new("real")).is_ok());
    }

    #[test]
    fn a_hard_linked_file_is_refused_unread() {
        let (tmp, mut staging) = world(SMALL);
        let agent = tmp.path().join("agent");
        std::fs::create_dir(&agent).unwrap();
        let secret = tmp.path().join("secret");
        std::fs::write(&secret, "SECRET-MARKER").unwrap();
        std::fs::hard_link(&secret, agent.join("design.md")).unwrap();
        let folder = open_dir_no_follow(None, &agent).unwrap();

        assert_eq!(
            staging.add_from_dir(&folder, "design.md"),
            Err(FileRefusal::Link)
        );
        assert!(staging.kept().is_empty());
        assert!(!holds(&staged_bytes(staging.path()), b"SECRET-MARKER"));
    }

    #[tokio::test]
    async fn names_one_disk_takes_as_one_never_overwrite() {
        let (_tmp, mut staging) = world(SMALL);
        assert_eq!(staging.add_file("A.md", &b"first"[..]).await, Ok(()));
        assert_eq!(
            staging.add_file("a.md", &b"second"[..]).await,
            Err(FileRefusal::NotAFileName)
        );
        assert_eq!(staging.kept().len(), 1);
        assert_eq!(staging.kept()[0].name, "A.md");
        assert_eq!(staging.read_kept("A.md", 100).unwrap(), b"first");
    }

    #[tokio::test]
    async fn json_is_checked_without_a_tree() {
        let limits = StorageLimits {
            file_bytes: 8 * 1024 * 1024 + 2,
            artifact_bytes: 64 * 1024 * 1024,
            ..SMALL
        };
        let (_tmp, mut staging) = world(limits);
        let mut flat = b"[".to_vec();
        flat.extend(std::iter::repeat_n(b"0,", 4 * 1024 * 1024 - 1).flatten());
        flat.extend(b"0]");
        assert_eq!(flat.len(), 8 * 1024 * 1024 + 1);
        assert_eq!(staging.add_file("flat.json", flat.as_slice()).await, Ok(()));
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert_eq!(
            staging.add_file("deep.json", deep.as_bytes()).await,
            Err(FileRefusal::NotJson)
        );
        assert!(!staging.path().join("deep.json").exists());
    }

    #[tokio::test]
    async fn a_file_passing_its_limit_while_read_is_refused_and_leaves_no_part() {
        let (_tmp, mut staging) = world(SMALL);
        let bytes = [b'a'; 65];
        assert_eq!(
            staging.add_file("big.md", &bytes[..]).await,
            Err(FileRefusal::TooLarge)
        );
        assert!(!staging.path().join("big.md").exists());
        assert_eq!(staging.refused()[0].why, "larger than 64 MiB");
        assert_eq!(staging.add_file("ok.md", &bytes[..64]).await, Ok(()));
    }

    #[tokio::test]
    async fn the_artifact_total_is_counted_across_files() {
        let (_tmp, mut staging) = world(SMALL);
        let fifty = [b'a'; 50];
        assert_eq!(staging.add_file("a.md", &fifty[..]).await, Ok(()));
        assert_eq!(staging.add_file("b.md", &fifty[..]).await, Ok(()));
        assert_eq!(
            staging.add_file("c.md", &fifty[..]).await,
            Err(FileRefusal::ArtifactTooLarge)
        );
        assert_eq!(staging.total(), 100);
        assert!(!staging.path().join("c.md").exists());
    }

    #[tokio::test]
    async fn a_png_named_file_holding_html_is_not_allowed() {
        let (tmp, mut staging) = world(SMALL);
        assert_eq!(
            staging
                .add_file("shot.png", &b"<html><script>alert(1)</script>"[..])
                .await,
            Err(FileRefusal::NotAllowed)
        );
        assert!(!staging.path().join("shot.png").exists());
        let agent = tmp.path().join("agent");
        std::fs::create_dir(&agent).unwrap();
        std::fs::write(agent.join("shot.png"), "<html>").unwrap();
        std::fs::write(agent.join("notes.md"), [0xff, 0xfe]).unwrap();
        let folder = open_dir_no_follow(None, &agent).unwrap();
        assert_eq!(
            staging.add_from_dir(&folder, "shot.png"),
            Err(FileRefusal::NotAllowed)
        );
        assert_eq!(
            staging.add_from_dir(&folder, "notes.md"),
            Err(FileRefusal::NotText)
        );
        assert_eq!(
            staging.add_from_dir(&folder, "x.svg"),
            Err(FileRefusal::NotAllowed)
        );
        assert_eq!(
            staging.add_from_dir(&folder, "gone.md"),
            Err(FileRefusal::Missing)
        );
        let png = b"\x89PNG\r\n\x1a\n0123456789";
        assert_eq!(staging.add_file("real.png", &png[..]).await, Ok(()));
    }

    #[test]
    fn a_fifo_or_folder_named_like_a_file_is_not_read() {
        let (tmp, mut staging) = world(SMALL);
        let agent = tmp.path().join("agent");
        std::fs::create_dir(&agent).unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(agent.join("pipe.md"))
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::create_dir(agent.join("folder.md")).unwrap();
        let folder = open_dir_no_follow(None, &agent).unwrap();
        assert_eq!(
            staging.add_from_dir(&folder, "pipe.md"),
            Err(FileRefusal::NotAllowed)
        );
        assert_eq!(
            staging.add_from_dir(&folder, "folder.md"),
            Err(FileRefusal::NotAllowed)
        );
        assert!(staging.kept().is_empty());
    }

    #[test]
    fn a_dropped_staging_leaves_no_folder() {
        let (_tmp, staging) = world(SMALL);
        let path = staging.path().to_path_buf();
        assert!(path.is_dir());
        drop(staging);
        assert!(!path.exists());
    }
}
