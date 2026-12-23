//! A repository's Claude Code settings files, as the daemon reads or copies them for an
//! agent's working copies, and the deny rules a turn gathers from the other copies. A
//! settings file is content: it is read only when it is a regular file reached through no
//! link, never past [`SETTINGS_FILE_MAX`], and never logged.

use std::collections::HashSet;
use std::fmt;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};
use rustix::io::Errno;

use crate::working_copies::deny::{
    deny_rules_of, rewrite_rule, well_formed, DENY_RULES_MAX, DENY_TOTAL_MAX_BYTES,
};
use helmsmith_kernel::git;

/// The most bytes of a settings file the daemon reads or copies.
pub const SETTINGS_FILE_MAX: u64 = 256 * 1024;
/// A repository's own settings, relative to its folder.
pub const PROJECT_SETTINGS: &str = ".claude/settings.json";
/// A repository's local settings, which git usually ignores.
pub const LOCAL_SETTINGS: &str = ".claude/settings.local.json";

/// The folder both settings files are in, relative to a repository's folder.
const CLAUDE_FOLDER: &str = ".claude";
/// [`LOCAL_SETTINGS`]'s name in [`CLAUDE_FOLDER`].
const LOCAL_NAME: &str = "settings.local.json";
/// [`PROJECT_SETTINGS`]'s name in [`CLAUDE_FOLDER`].
const PROJECT_NAME: &str = "settings.json";

/// What copying the local settings into a new copy did. `Copied` carries the SHA-256 of
/// what was written ([`settings_hash`]); `Left` carries a fixed class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCopy {
    Copied([u8; 32]),
    NotThere,
    Left(&'static str),
}

/// Copies `repository`'s `LOCAL_SETTINGS` into `copy` (a working copy just made of it) when:
/// the source is a regular file (not a link, nor in a linked `.claude`) of at most
/// `SETTINGS_FILE_MAX` bytes; `copy`'s `.claude` is absent or a folder that is not a link;
/// nothing is at the target; and git, run in `copy`, ignores `LOCAL_SETTINGS` there. Written
/// new (never over a file), mode 0600.
///
/// Each `.claude` and file is opened from the folder above it, never through a link, and
/// checked through its own handle; the source is opened without waiting, so a pipe in its
/// place answers at once. The file is written whole under a fresh name in the folder that
/// holds `copy`, outside every repository, then linked to its name in the copy's `.claude`,
/// which fails when anything is there: a write cut short never leaves a part of the file at
/// the target, nor anything in the copy.
pub async fn copy_local_settings(repository: &Path, copy: &Path) -> LocalCopy {
    let from = repository.to_owned();
    let text = match off_thread(move || read_source(&from), "source_unreadable").await {
        Ok(Some(text)) => text,
        Ok(None) => return LocalCopy::NotThere,
        Err(class) => return LocalCopy::Left(class),
    };
    let to = copy.to_owned();
    let folder_there = match off_thread(move || target_place(&to), "write_failed").await {
        Ok(there) => there,
        Err(class) => return LocalCopy::Left(class),
    };
    if let Err(class) = ignored_in(copy).await {
        return LocalCopy::Left(class);
    }
    let to = copy.to_owned();
    let hash = sha256(&text);
    match off_thread(move || write_new(&to, folder_there, &text), "write_failed").await {
        Ok(()) => LocalCopy::Copied(hash),
        Err(class) => LocalCopy::Left(class),
    }
}

/// The SHA-256 of `bytes`.
fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes).into()
}

/// A settings file's hash as a working copy's row records it: lowercase hex.
pub fn settings_hash(hash: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    hash.iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Whether the local settings file in `copy` is still the one the daemon copied there, whose
/// recorded hash is `recorded` ([`settings_hash`]): a regular file reached through no link
/// (nor a linked `.claude`), of at most [`SETTINGS_FILE_MAX`] bytes, with that hash. A file
/// that is gone, replaced by anything else, or unreadable is not.
pub async fn settings_copy_is_intact(copy: &Path, recorded: &str) -> bool {
    let copy = copy.to_owned();
    let read = off_thread(
        move || read_settings(&copy, LOCAL_NAME),
        "source_unreadable",
    )
    .await;
    matches!(read, Ok(Some(text)) if settings_hash(&sha256(&text)) == recorded)
}

/// `work` run on a thread that may block; `lost` when that thread did not finish.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, &'static str> + Send + 'static,
    lost: &'static str,
) -> Result<T, &'static str> {
    tokio::task::spawn_blocking(work).await.unwrap_or(Err(lost))
}

/// Flags that open a folder, never through a link and without waiting.
fn folder_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC
}

/// The folder at `path` itself (a repository's or a copy's, as it was registered).
fn open_root(path: &Path) -> rustix::io::Result<OwnedFd> {
    rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
}

/// Whether the error of opening something with `NOFOLLOW` says it is a link or not a folder.
fn link_or_not_folder(e: Errno) -> bool {
    e == Errno::LOOP || e == Errno::NOTDIR
}

/// The local settings file of `repository`, read whole, as [`read_settings`] reads it.
fn read_source(repository: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    read_settings(repository, LOCAL_NAME)
}

/// The settings file `name` in `folder`'s `.claude`, read whole; `None` when it, its
/// `.claude` or `folder` is not there. A link (the file or its folder), anything but a
/// regular file, or a file past [`SETTINGS_FILE_MAX`] is refused by its class.
fn read_settings(folder: &Path, name: &str) -> Result<Option<Vec<u8>>, &'static str> {
    let root = match open_root(folder) {
        Ok(root) => root,
        Err(e) if e == Errno::NOENT => return Ok(None),
        Err(_) => return Err("source_unreadable"),
    };
    let folder = match rustix::fs::openat(&root, CLAUDE_FOLDER, folder_flags(), Mode::empty()) {
        Ok(folder) => folder,
        Err(e) if e == Errno::NOENT => return Ok(None),
        Err(e) if link_or_not_folder(e) => return Err("source_not_a_file"),
        Err(_) => return Err("source_unreadable"),
    };
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = match rustix::fs::openat(&folder, name, flags, Mode::empty()) {
        Ok(file) => file,
        Err(e) if e == Errno::NOENT => return Ok(None),
        Err(e) if e == Errno::LOOP => return Err("source_not_a_file"),
        Err(_) => return Err("source_unreadable"),
    };
    let stat = rustix::fs::fstat(&file).map_err(|_| "source_unreadable")?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err("source_not_a_file");
    }
    if u64::try_from(stat.st_size).unwrap_or(u64::MAX) > SETTINGS_FILE_MAX {
        return Err("source_too_large");
    }
    let mut text = Vec::new();
    std::fs::File::from(file)
        .take(SETTINGS_FILE_MAX + 1)
        .read_to_end(&mut text)
        .map_err(|_| "source_unreadable")?;
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > SETTINGS_FILE_MAX {
        return Err("source_too_large");
    }
    Ok(Some(text))
}

/// Whether `copy`'s `.claude` is there as a folder (`false`: absent), with nothing at the
/// target; links are never followed.
fn target_place(copy: &Path) -> Result<bool, &'static str> {
    let root = open_root(copy).map_err(|_| "write_failed")?;
    let folder = match rustix::fs::openat(&root, CLAUDE_FOLDER, folder_flags(), Mode::empty()) {
        Ok(folder) => folder,
        Err(e) if e == Errno::NOENT => return Ok(false),
        Err(e) if link_or_not_folder(e) => return Err("claude_folder_not_a_folder"),
        Err(_) => return Err("write_failed"),
    };
    match rustix::fs::statat(&folder, LOCAL_NAME, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Err("target_there"),
        Err(e) if e == Errno::NOENT => Ok(true),
        Err(_) => Err("write_failed"),
    }
}

/// `Ok` when git, run in `copy` and never looking above it, ignores [`LOCAL_SETTINGS`] there.
/// The copy is read as trusted: it was just made from the person's repository, and no agent
/// of this start has run in it. Its files may still be a sandboxed agent's: a copy cut from,
/// or made again on, a branch such an agent wrote ([`helmsmith_kernel::git::Checkout::FromSandbox`]).
/// Then that agent's committed `.gitignore` decides whether the local settings are copied
/// into this agent's copy, which runs with no sandbox and can read the repository's folder
/// anyway; `check-ignore` runs no hook, filter or diff driver.
async fn ignored_in(copy: &Path) -> Result<(), &'static str> {
    let top = tokio::fs::canonicalize(copy)
        .await
        .map_err(|_| "ignore_unknown")?;
    let names = [LOCAL_SETTINGS.to_owned()];
    let ignored = git::ignored_names(copy, &top, &names, &git::ContentGit::Trusted)
        .await
        .map_err(|_| "ignore_unknown")?;
    if ignored.contains(LOCAL_SETTINGS) {
        Ok(())
    } else {
        Err("not_ignored")
    }
}

/// Writes `text` as `copy`'s local settings ([`link_new`]); `.claude` is made first when it
/// was not there (one level, from the copy's folder, so a link put in its place meanwhile
/// fails the making rather than being followed), then opened never through a link. The
/// fresh name is made in the folder that holds `copy` (outside every repository, on the
/// same filesystem). When the file is not written, a `.claude` made for it is removed while
/// it is empty.
fn write_new(copy: &Path, folder_there: bool, text: &[u8]) -> Result<(), &'static str> {
    let root = open_root(copy).map_err(|_| "write_failed")?;
    let holder = copy
        .parent()
        .ok_or("write_failed")
        .and_then(|parent| open_root(parent).map_err(|_| "write_failed"))?;
    if !folder_there {
        let mode = Mode::RWXU | Mode::RWXG | Mode::RWXO;
        rustix::fs::mkdirat(&root, CLAUDE_FOLDER, mode).map_err(|_| "write_failed")?;
    }
    let written = rustix::fs::openat(&root, CLAUDE_FOLDER, folder_flags(), Mode::empty())
        .map_err(|e| {
            if link_or_not_folder(e) {
                "claude_folder_not_a_folder"
            } else {
                "write_failed"
            }
        })
        .and_then(|folder| link_new(&holder, &folder, text));
    if written.is_err() && !folder_there {
        let _ = rustix::fs::unlinkat(&root, CLAUDE_FOLDER, AtFlags::REMOVEDIR);
    }
    written
}

/// `text` written whole, and synced, to a new file of mode 0600 under a fresh name in
/// `holder`, then linked to [`LOCAL_NAME`] in `folder`, which fails when anything is there
/// (`target_there`, left as it is); the fresh name is removed whatever happens. A write cut
/// short leaves its fresh name in `holder` alone, never in a repository.
fn link_new(holder: &OwnedFd, folder: &OwnedFd, text: &[u8]) -> Result<(), &'static str> {
    let partial = format!("{LOCAL_NAME}.{}.partial", uuid::Uuid::new_v4());
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let private = Mode::RUSR | Mode::WUSR;
    let fd =
        rustix::fs::openat(holder, partial.as_str(), flags, private).map_err(|_| "write_failed")?;
    let mut file = std::fs::File::from(fd);
    let written = rustix::fs::fchmod(&file, private)
        .map_err(std::io::Error::from)
        .and_then(|()| file.write_all(text))
        .and_then(|()| file.sync_all());
    drop(file);
    let linked = match written {
        Ok(()) => rustix::fs::linkat(
            holder,
            partial.as_str(),
            folder,
            LOCAL_NAME,
            AtFlags::empty(),
        )
        .map_err(|e| {
            if e == Errno::EXIST {
                "target_there"
            } else {
                "write_failed"
            }
        }),
        Err(_) => Err("write_failed"),
    };
    let _ = rustix::fs::unlinkat(holder, partial.as_str(), AtFlags::empty());
    linked
}

/// One other copy whose rules a turn gathers: its name in the set, its canonical folder, and
/// its registered repository's folder (`None` when its row cannot be read or is gone).
pub struct OtherCopy {
    pub name: String,
    pub copy: PathBuf,
    pub repository: Option<PathBuf>,
}

/// What a gathering gave: the rules in order, each once, well formed and within the bounds;
/// how many files and rules were left out; the names of the copies a file of which was there
/// but could not be read as settings while none of their files was read (`unread`); and the
/// names of the other copies some of whose rules were left out (`partial`: a file not readable
/// beside one that was read, or a rule not well formed, not writable for its copy, or past a
/// bound). Each list in the set's order, each name once, no name in both. `Debug` prints
/// counts only.
#[derive(Default)]
pub struct Gathered {
    pub deny: Vec<String>,
    pub files_left: usize,
    pub rules_left: usize,
    pub unread: Vec<String>,
    pub partial: Vec<String>,
}

impl fmt::Debug for Gathered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Gathered")
            .field("deny", &self.deny.len())
            .field("files_left", &self.files_left)
            .field("rules_left", &self.rules_left)
            .field("unread", &self.unread.len())
            .field("partial", &self.partial.len())
            .finish()
    }
}

/// For each of `others` in order: `copy/PROJECT_SETTINGS`, then `repository/LOCAL_SETTINGS`;
/// each read as `copy_local_settings` reads a source (a regular file, not a link, its
/// `.claude` not a link, at most `SETTINGS_FILE_MAX`), its rules by `deny_rules_of`, each
/// rewritten by `rewrite_rule` against that copy's folder. A file that is absent counts for
/// nothing; one that cannot be read or is not rules counts in `files_left`; a rule past a
/// bound, or one `rewrite_rule` drops, counts in `rules_left`.
pub async fn gather_deny(others: &[OtherCopy]) -> Gathered {
    let mut gathering = Gathering::default();
    for other in others {
        let (mut read, mut unread, mut partial) = (false, false, false);
        let local = other.repository.clone().map(|repo| (repo, LOCAL_NAME));
        for (folder, name) in [Some((other.copy.clone(), PROJECT_NAME)), local]
            .into_iter()
            .flatten()
        {
            let rules = match rules_in(folder, name).await {
                Source::Absent => continue,
                Source::Unread => {
                    gathering.got.files_left += 1;
                    unread = true;
                    continue;
                }
                Source::Read(rules) => rules,
            };
            read = true;
            for rule in rules {
                partial |= !gathering.keep(&rule, &other.copy);
            }
        }
        if unread && !read {
            gathering.got.unread.push(other.name.clone());
        } else if unread || partial {
            gathering.got.partial.push(other.name.clone());
        }
    }
    gathering.got
}

/// One settings file of a copy, as a gathering found it.
enum Source {
    /// Not there: nothing to say.
    Absent,
    /// There, but not readable as settings.
    Unread,
    /// Read: its deny rules.
    Read(Vec<String>),
}

/// The settings file `name` in `folder`'s `.claude`, read as [`read_settings`] reads it, and
/// its deny rules.
async fn rules_in(folder: PathBuf, name: &'static str) -> Source {
    let Ok(text) = off_thread(move || read_settings(&folder, name), "source_unreadable").await
    else {
        return Source::Unread;
    };
    let Some(text) = text else {
        return Source::Absent;
    };
    match std::str::from_utf8(&text).map(deny_rules_of) {
        Ok(Ok(rules)) => Source::Read(rules),
        _ => Source::Unread,
    }
}

/// A gathering under way: what it gave so far, the rules kept (to drop repeats), and their
/// bytes together.
#[derive(Default)]
struct Gathering {
    got: Gathered,
    seen: HashSet<String>,
    bytes: usize,
}

impl Gathering {
    /// Keeps `rule` of the copy at `copy`, each of its forms once, and answers whether it was
    /// kept (a rule all of whose forms are kept already is); a rule that is not well formed,
    /// that cannot be written for `copy`, or that would pass a bound is left whole and
    /// counted.
    fn keep(&mut self, rule: &str, copy: &Path) -> bool {
        if !well_formed(rule) {
            return self.left();
        }
        let forms = rewrite_rule(rule, copy);
        if forms.is_empty() || !forms.iter().all(|form| well_formed(form)) {
            return self.left();
        }
        let new: Vec<String> = forms
            .into_iter()
            .filter(|form| !self.seen.contains(form))
            .collect();
        let bytes: usize = new.iter().map(String::len).sum();
        if self.got.deny.len() + new.len() > DENY_RULES_MAX
            || self.bytes + bytes > DENY_TOTAL_MAX_BYTES
        {
            return self.left();
        }
        self.bytes += bytes;
        for form in new {
            self.seen.insert(form.clone());
            self.got.deny.push(form);
        }
        true
    }

    /// Counts a rule left out; always `false`.
    fn left(&mut self) -> bool {
        self.got.rules_left += 1;
        false
    }
}
