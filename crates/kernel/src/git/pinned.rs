//! Fetching one pinned commit of someone else's repository, and reading its
//! tags, with nothing of the person's git configuration.
//!
//! Every git here is built by [`pinned_command`]: [`isolated_command`] (no
//! hooks, no fsmonitor, no editor or askpass), then every inherited `GIT_*`
//! variable removed but the few the kernel sets on purpose, then no global or
//! system configuration (`GIT_CONFIG_GLOBAL=/dev/null`,
//! `GIT_CONFIG_NOSYSTEM=1`), a home of its own (`HOME` and `XDG_CONFIG_HOME`
//! an empty folder, so no `~/.netrc` login, attributes or ignore file of the
//! person's is read), no credential helper, no redirect followed, and only
//! https (and `file://` where a test's rule allows it). No line of git's own output is
//! kept in an error, since git quotes addresses and folders.

use helmsmith_protocol::skill_packs::{
    check_address, is_commit, is_version_label, AddressRule, PackTag,
};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use tokio::time::Instant;

use super::*;

/// How long one pack's fetch may take, all of its commands together.
pub const FETCH_WITHIN: Duration = Duration::from_secs(120);
/// How long reading a pack repository's tags may take.
pub const TAGS_WITHIN: Duration = Duration::from_secs(30);
/// The most tags [`remote_tags`] answers.
pub const TAGS_MAX: usize = 50;
/// The most files and folders a pack's commit may hold together: a tree of
/// many empty files, or of many folders, passes every size check.
pub const FILES_MAX: usize = 10_000;
/// The most parts one path of a pack's commit may have.
pub const PATH_PARTS_MAX: usize = 32;
/// The longest path a pack's commit may hold, in bytes.
pub const PATH_BYTES_MAX: usize = 1024;
/// What each folder counts for against a pack's limit, in bytes: a folder
/// takes room of its own though it holds no file's bytes.
const FOLDER_COST: u64 = 4096;

/// How often the folder a fetch writes into is measured while git runs.
const WATCH_EVERY: Duration = Duration::from_millis(100);

/// What a checkout may add to `.git` besides the files (its index), on top
/// of the limit.
const CHECKOUT_SLACK: u64 = 1024 * 1024;

/// The repository's own attributes, read before any of the pack's: no
/// conversion of any kind, so each file is written at its blob's size.
const NO_CONVERSION: &str = "* -text -ident -filter !working-tree-encoding !eol\n";

/// The refusal of a commit that is not a full commit id.
pub const NOT_A_COMMIT: &str = "not a commit id";

/// The variables the kernel's own git commands set on purpose, which the
/// removal of inherited `GIT_*` variables leaves.
const KERNEL_SETS: [&str; 5] = [
    "GIT_EDITOR",
    "GIT_ASKPASS",
    "GIT_TERMINAL_PROMPT",
    "GIT_LITERAL_PATHSPECS",
    "GIT_NO_REPLACE_OBJECTS",
];

/// Why a pinned fetch or a tags read did not end well. None holds a line of
/// git's own.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PinnedError {
    /// Refused before any git ran; the text says why.
    #[error("refused: {0}")]
    Refused(&'static str),
    /// The git program could not be started.
    #[error("git could not be started")]
    NotInstalled,
    /// git exited unsuccessfully (`None`: killed by a signal, or it could
    /// not be read).
    #[error("git failed ({code:?})")]
    Git { code: Option<i32> },
    /// The whole run did not end in its time; git was stopped.
    #[error("git did not end in time")]
    TimedOut,
    /// The checkout's `HEAD` is not the commit asked for.
    #[error("the checkout is not the commit asked for")]
    NotThatCommit,
    /// The commit holds a symbolic link or a submodule.
    #[error("the commit holds a link or a submodule")]
    HoldsLink,
    /// The commit's files, or what git received, are over the limit.
    #[error("the commit is larger than its limit")]
    TooLarge,
    /// The commit holds more than [`FILES_MAX`] files and folders.
    #[error("the commit holds too many files")]
    TooManyFiles,
    /// A path of the commit has more than [`PATH_PARTS_MAX`] parts or
    /// [`PATH_BYTES_MAX`] bytes.
    #[error("the commit holds a path too deep or too long")]
    PathTooLong,
}

/// A git command with none of the person's configuration, its home `home`
/// (an empty folder of the fetch's own): see the module's documentation.
fn pinned_command(cwd: &Path, home: &Path, args: &[&str], rule: AddressRule) -> Command {
    let mut all = vec![
        "-c",
        "credential.helper=",
        "-c",
        "protocol.allow=never",
        "-c",
        "protocol.https.allow=always",
        // The host the person approved is the one fetched from: no redirect
        // to another.
        "-c",
        "http.followRedirects=false",
    ];
    if rule == AddressRule::AlsoFile {
        all.extend(["-c", "protocol.file.allow=always"]);
    }
    all.extend(args);
    let mut cmd = isolated_command(cwd, &all);
    remove_inherited(&mut cmd, std::env::vars_os().map(|(name, _)| name));
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home);
    cmd
}

/// Removes from `cmd` each of `names` that starts with `GIT_`, but the ones
/// the kernel sets on purpose.
fn remove_inherited(cmd: &mut Command, names: impl IntoIterator<Item = OsString>) {
    for name in names {
        let own = KERNEL_SETS.iter().any(|kept| name.as_os_str() == *kept);
        if name.as_encoded_bytes().starts_with(b"GIT_") && !own {
            cmd.env_remove(&name);
        }
    }
}

/// Runs `cmd` for what is left until `deadline`; a git that did not succeed
/// is an error with its exit code only.
async fn run_pinned(cmd: Command, deadline: Instant) -> Result<Ran, PinnedError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(PinnedError::TimedOut);
    }
    match run(cmd, left, None, OUTPUT_MAX).await {
        Ok(ran) if ran.status.success() => Ok(ran),
        Ok(ran) => Err(PinnedError::Git {
            code: ran.status.code(),
        }),
        Err(e) => Err(match missing_program(e) {
            GitError::NotInstalled => PinnedError::NotInstalled,
            GitError::TimedOut => PinnedError::TimedOut,
            _ => PinnedError::Git { code: None },
        }),
    }
}

/// The empty template folder `git init` is given for `into`: beside it, its
/// name with `-template` added.
fn template_of(into: &Path) -> PathBuf {
    let mut name = into.as_os_str().to_owned();
    name.push("-template");
    PathBuf::from(name)
}

/// Fetches `commit` from `address` into the new folder `into`, checks it out
/// and checks that `HEAD` is that commit, all within `within`. While git
/// fetches, `into` is measured, and git is stopped once it holds more than
/// `max_bytes`. The commit's tree is read before any file is written: a link
/// or a submodule refuses it, and so do files that add up to more than
/// `max_bytes`; the checkout writes any link as a plain file all the same,
/// takes none of the pack's attributes (no text, ident, filter or encoding
/// conversion), and is measured too. On any failure `into` is removed.
///
/// # Errors
///
/// [`PinnedError::Refused`] for a refused address, a commit that is not a
/// full commit id, or an `into` that is not a new absolute folder, before any
/// git runs; else the [`PinnedError`] of the first step that failed.
pub async fn fetch_pinned(
    into: &Path,
    address: &str,
    commit: &str,
    rule: AddressRule,
    within: Duration,
    max_bytes: u64,
) -> Result<(), PinnedError> {
    let deadline = Instant::now() + within;
    check_address(address, rule).map_err(PinnedError::Refused)?;
    if !is_commit(commit) {
        return Err(PinnedError::Refused(NOT_A_COMMIT));
    }
    let (Some(parent), Some(into_text)) = (into.parent(), into.to_str()) else {
        return Err(PinnedError::Refused("not a folder to fetch into"));
    };
    if !into.is_absolute() || into.symlink_metadata().is_ok() {
        return Err(PinnedError::Refused("not a new folder to fetch into"));
    }
    let template = template_of(into);
    if tokio::fs::create_dir(&template).await.is_err() {
        return Err(PinnedError::Refused(
            "the template folder could not be made",
        ));
    }
    let template_arg = format!("--template={}", template.display());
    // The empty template folder is also git's home for every step.
    let init = pinned_command(
        parent,
        &template,
        &["init", "--quiet", &template_arg, into_text],
        rule,
    );
    let fetched = match run_pinned(init, deadline).await {
        Ok(_) => {
            let pin = Pin {
                address,
                commit,
                rule,
                max_bytes,
                home: &template,
            };
            checkout_pinned(into, &pin, deadline).await
        }
        Err(e) => Err(e),
    };
    let _ = tokio::fs::remove_dir(&template).await;
    if fetched.is_err() {
        if let Err(e) = tokio::fs::remove_dir_all(into).await {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("a failed fetch's folder could not be removed");
            }
        }
    }
    fetched
}

/// What [`fetch_pinned`] fetches, and its limit.
struct Pin<'a> {
    address: &'a str,
    commit: &'a str,
    rule: AddressRule,
    max_bytes: u64,
    /// git's home: the fetch's empty template folder.
    home: &'a Path,
}

/// The steps of [`fetch_pinned`] inside the repository it made.
async fn checkout_pinned(into: &Path, pin: &Pin<'_>, deadline: Instant) -> Result<(), PinnedError> {
    let Pin {
        address,
        commit,
        rule,
        max_bytes,
        home,
    } = *pin;
    let fetch = [
        "fetch",
        "--quiet",
        "--depth",
        "1",
        "--no-tags",
        "--",
        address,
        commit,
    ];
    // The repository's own attributes come before the pack's
    // `.gitattributes` and turn every conversion off.
    let info = into.join(".git").join("info");
    let written = match tokio::fs::create_dir_all(&info).await {
        Ok(()) => tokio::fs::write(info.join("attributes"), NO_CONVERSION).await,
        Err(e) => Err(e),
    };
    written.map_err(|_| PinnedError::Git { code: None })?;
    let fetching = pinned_command(into, home, &fetch, rule);
    run_watched(fetching, deadline, into, max_bytes).await?;
    let tree = ["ls-tree", "-r", "-l", "-z", "FETCH_HEAD"];
    let listed = run_pinned(pinned_command(into, home, &tree, rule), deadline).await?;
    if tree_bytes(&listed.stdout)? > max_bytes {
        return Err(PinnedError::TooLarge);
    }
    let measured = into.to_owned();
    let git_bytes = tokio::task::spawn_blocking(move || folder_bytes(&measured))
        .await
        .unwrap_or(0);
    let allowance = git_bytes
        .saturating_add(max_bytes)
        .saturating_add(CHECKOUT_SLACK);
    let checkout = [
        "-c",
        "core.symlinks=false",
        "-c",
        "advice.detachedHead=false",
        "checkout",
        "--quiet",
        "--detach",
        "FETCH_HEAD",
    ];
    run_watched(
        pinned_command(into, home, &checkout, rule),
        deadline,
        into,
        allowance,
    )
    .await?;
    let head = run_pinned(
        pinned_command(into, home, &["rev-parse", "HEAD"], rule),
        deadline,
    )
    .await?;
    if head.stdout_text() != commit {
        return Err(PinnedError::NotThatCommit);
    }
    Ok(())
}

/// [`run_pinned`], measuring `folder` meanwhile: once it holds more than
/// `max_bytes`, git is stopped with what it started (dropping the run kills
/// its process group) and the answer is [`PinnedError::TooLarge`].
async fn run_watched(
    cmd: Command,
    deadline: Instant,
    folder: &Path,
    max_bytes: u64,
) -> Result<Ran, PinnedError> {
    let run = run_pinned(cmd, deadline);
    tokio::pin!(run);
    let mut every = tokio::time::interval(WATCH_EVERY);
    loop {
        tokio::select! {
            ran = &mut run => return ran,
            _ = every.tick() => {
                let measured = folder.to_owned();
                let bytes = tokio::task::spawn_blocking(move || folder_bytes(&measured))
                    .await
                    .unwrap_or(0);
                if bytes > max_bytes {
                    return Err(PinnedError::TooLarge);
                }
            }
        }
    }
}

/// The size of every file under `folder`, and [`FOLDER_COST`] for each
/// folder under it, read with `symlink_metadata` only: a link counts as
/// itself and is never followed. A flood of folders stops git as a flood of
/// bytes does.
fn folder_bytes(folder: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match std::fs::symlink_metadata(entry.path()) {
            Ok(meta) if meta.is_dir() => FOLDER_COST.saturating_add(folder_bytes(&entry.path())),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .fold(0, u64::saturating_add)
}

/// The total size of the files `ls-tree -r -l -z` lists, and
/// [`FOLDER_COST`] for each folder their paths name, as the checkout would
/// write them.
///
/// # Errors
///
/// [`PinnedError::HoldsLink`] when it names a symbolic link (`120000`) or a
/// submodule (`160000`); [`PinnedError::TooManyFiles`] when its files and
/// folders together are more than [`FILES_MAX`], or it was cut at its limit;
/// [`PinnedError::PathTooLong`] for a path of more than [`PATH_PARTS_MAX`]
/// parts or [`PATH_BYTES_MAX`] bytes; `Git { code: None }` for an entry whose
/// size or path cannot be read.
fn tree_bytes(listing: &[u8]) -> Result<u64, PinnedError> {
    if listing.len() as u64 >= OUTPUT_MAX {
        return Err(PinnedError::TooManyFiles);
    }
    let mut total = 0_u64;
    let mut folders: HashSet<&[u8]> = HashSet::new();
    for (at, entry) in listing
        .split(|&b| b == 0)
        .filter(|e| !e.is_empty())
        .enumerate()
    {
        if entry.starts_with(b"120000 ") || entry.starts_with(b"160000 ") {
            return Err(PinnedError::HoldsLink);
        }
        // `<mode> <type> <object> <size>\t<path>`, the size padded with spaces.
        let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
            return Err(PinnedError::Git { code: None });
        };
        let (head, path) = (&entry[..tab], &entry[tab + 1..]);
        if path.len() > PATH_BYTES_MAX || path.split(|&b| b == b'/').count() > PATH_PARTS_MAX {
            return Err(PinnedError::PathTooLong);
        }
        for (slash, _) in path.iter().enumerate().filter(|(_, &b)| b == b'/') {
            folders.insert(&path[..slash]);
        }
        if at + 1 + folders.len() > FILES_MAX {
            return Err(PinnedError::TooManyFiles);
        }
        let size = head
            .split(u8::is_ascii_whitespace)
            .filter(|field| !field.is_empty())
            .nth(3)
            .and_then(|field| std::str::from_utf8(field).ok())
            .and_then(|field| field.parse::<u64>().ok())
            .ok_or(PinnedError::Git { code: None })?;
        total = total.saturating_add(size);
    }
    let folders = u64::try_from(folders.len()).unwrap_or(u64::MAX);
    Ok(total.saturating_add(folders.saturating_mul(FOLDER_COST)))
}

/// Reads the tags at `address`: each tag a pin can take (a version label
/// naming a full commit id; an annotated tag's own commit, not the tag
/// object), newest version first, then the tags that are not versions by
/// name; at most [`TAGS_MAX`]. git runs in `scratch`, an empty folder the
/// caller made, with no repository above it read.
///
/// # Errors
///
/// [`PinnedError::Refused`] for a refused address, before git runs; else
/// `NotInstalled`, `Git` or `TimedOut`.
pub async fn remote_tags(
    scratch: &Path,
    address: &str,
    rule: AddressRule,
    within: Duration,
) -> Result<Vec<PackTag>, PinnedError> {
    let deadline = Instant::now() + within;
    check_address(address, rule).map_err(PinnedError::Refused)?;
    let Some(parent) = scratch.parent() else {
        return Err(PinnedError::Refused("not a folder to read tags in"));
    };
    let mut cmd = pinned_command(
        scratch,
        scratch,
        &["ls-remote", "--tags", "--", address],
        rule,
    );
    cmd.env("GIT_CEILING_DIRECTORIES", parent);
    let ran = run_pinned(cmd, deadline).await?;
    Ok(tags_of(&String::from_utf8_lossy(&ran.stdout)))
}

/// The tags of `ls-remote --tags` output, as [`remote_tags`] answers them.
fn tags_of(listing: &str) -> Vec<PackTag> {
    // Per tag: the commit listed, and the peeled one when there is one.
    let mut found: BTreeMap<&str, (Option<&str>, Option<&str>)> = BTreeMap::new();
    for line in listing.lines() {
        let Some((id, name)) = line.split_once('\t') else {
            continue;
        };
        let Some(tag) = name.strip_prefix("refs/tags/") else {
            continue;
        };
        match tag.strip_suffix("^{}") {
            Some(tag) => found.entry(tag).or_default().1 = Some(id),
            None => found.entry(tag).or_default().0 = Some(id),
        }
    }
    let mut tags: Vec<PackTag> = found
        .into_iter()
        .filter_map(|(tag, (listed, peeled))| {
            let commit = peeled.or(listed)?;
            (is_commit(commit) && is_version_label(tag)).then(|| PackTag {
                tag: tag.to_owned(),
                commit: commit.to_owned(),
            })
        })
        .collect();
    tags.sort_by(|a, b| newest_first(&a.tag, &b.tag));
    tags.truncate(TAGS_MAX);
    tags
}

/// A tag's version: its numbers (a leading `v` ignored), and whether it is a
/// pre-release (`-` after them). `None` for a tag that is not a version.
fn version_of(tag: &str) -> Option<(Vec<u64>, bool)> {
    let text = tag.strip_prefix('v').unwrap_or(tag);
    let text = text.split('+').next().unwrap_or(text);
    let (numbers, pre) = match text.split_once('-') {
        Some((numbers, _)) => (numbers, true),
        None => (text, false),
    };
    let parts = numbers
        .split('.')
        .map(|part| {
            if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
                part.parse().ok()
            } else {
                None
            }
        })
        .collect::<Option<Vec<u64>>>()?;
    Some((parts, pre))
}

/// Versions newest first (a release before its pre-releases), then the tags
/// that are not versions, by name.
fn newest_first(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (version_of(a), version_of(b)) {
        (Some((a_parts, a_pre)), Some((b_parts, b_pre))) => b_parts
            .cmp(&a_parts)
            .then(a_pre.cmp(&b_pre))
            .then_with(|| a.cmp(b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

#[cfg(test)]
mod tests;
