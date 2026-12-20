//! Every git command the flows' service runs itself is built here, by
//! [`MetaGit::command`]: hooks off (by event and by name), no attribute
//! file read, no prompt, and git never climbing out of META's folder. The
//! commands are plumbing on objects and refs only: none reads or writes the
//! person's checkout or index.

use std::path::{Path, PathBuf};
use std::time::Duration;

use helmsmith_kernel::git::{self, GitError, HooksOff, Ran};
use tokio::process::Command;

use crate::error::{FlowsError, FETCH_ORIGIN, READ_META};

/// The most of a ref listing or a folder listing kept.
const LISTING_MAX: u64 = 4 * 1024 * 1024;
/// The most of a short answer (a commit id, a merge base) kept.
const SHORT_MAX: u64 = 64 * 1024;
/// The room a `cat-file --batch` header takes, at most: the id, the type
/// and the size, with their spaces and newlines.
const BATCH_HEADER_MAX: u64 = 160;

/// Fetch's refspec: every branch of `origin` to its remote-tracking ref,
/// whatever `remote.origin.fetch` says.
pub(crate) const FETCH_REFSPEC: &str = "+refs/heads/*:refs/remotes/origin/*";

/// git in META's folder, as the flows' service runs it.
pub(crate) struct MetaGit {
    root: PathBuf,
    hooks: HooksOff,
}

/// The refs one read is made from: META's default branch, `origin`'s, and
/// every branch under `refs/heads/flows`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Refs {
    /// `refs/heads/<default>`.
    pub(crate) local: Option<String>,
    /// `refs/remotes/origin/<default>`.
    pub(crate) fetched: Option<String>,
    pub(crate) branches: Vec<FlowBranch>,
}

/// A branch named `flows` or `flows/<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FlowBranch {
    /// What follows `flows/`; `""` for a branch named `flows`.
    pub(crate) name: String,
    pub(crate) tip: String,
    /// A symbolic ref: a link to another ref.
    pub(crate) link: bool,
    /// Checked out in the main checkout or a linked worktree.
    pub(crate) checked_out: bool,
}

/// One entry of a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) mode: String,
    /// `blob`, `tree` or `commit`.
    pub(crate) kind: String,
    pub(crate) object: String,
    /// A blob's size; `None` for anything else.
    pub(crate) size: Option<u64>,
    pub(crate) name: String,
}

impl Entry {
    /// A regular file: a blob that is not a link.
    pub(crate) fn is_file(&self) -> bool {
        self.kind == "blob" && (self.mode == "100644" || self.mode == "100755")
    }
}

impl MetaGit {
    /// git in `root`, META's folder, with the hooks its configuration names
    /// read once.
    pub(crate) async fn open(root: &Path) -> MetaGit {
        MetaGit {
            root: root.to_owned(),
            hooks: HooksOff::read(root).await,
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The one place a git command of the flows' service is made: the
    /// kernel's isolated command with hooks off by name too, no attribute
    /// file (`core.attributesFile`, `GIT_ATTR_NOSYSTEM`), no prompt, and
    /// `GIT_CEILING_DIRECTORIES` at META's parent, so a META whose `.git` is
    /// gone fails instead of git reading a repository around it.
    pub(crate) fn command(&self, args: &[&str]) -> Command {
        let mut all = vec!["-c", "core.attributesFile=/dev/null"];
        all.extend_from_slice(args);
        let mut cmd = git::isolated_command_with(&self.root, &self.hooks, &all);
        cmd.env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0");
        if let Some(parent) = self.root.parent() {
            cmd.env("GIT_CEILING_DIRECTORIES", parent);
        }
        cmd
    }

    /// Runs `args` for at most the local time limit, keeping `max` bytes of
    /// what it prints. A git that does not start or finish is `Git` with no
    /// exit status.
    pub(crate) async fn run(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
        max: u64,
        step: &'static str,
    ) -> Result<Ran, FlowsError> {
        git::run(self.command(args), git::local_timeout(), input, max)
            .await
            .map_err(|_| FlowsError::git(step, None))
    }

    /// [`Self::run`], and a non-zero exit is `Git` with its status.
    pub(crate) async fn ok(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
        max: u64,
        step: &'static str,
    ) -> Result<Ran, FlowsError> {
        let ran = self.run(args, input, max, step).await?;
        if ran.status.success() {
            Ok(ran)
        } else {
            Err(FlowsError::git(step, ran.status.code()))
        }
    }

    /// Whether commit `a` is `b` or in its history.
    pub(crate) async fn is_ancestor(&self, a: &str, b: &str) -> Result<bool, FlowsError> {
        let args = ["merge-base", "--is-ancestor", a, b];
        let ran = self.run(&args, None, SHORT_MAX, READ_META).await?;
        match ran.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            status => Err(FlowsError::git(READ_META, status)),
        }
    }

    /// `merge-base a b`; `None` when the histories are unrelated (exit 1).
    pub(crate) async fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>, FlowsError> {
        let ran = self
            .run(&["merge-base", a, b], None, SHORT_MAX, READ_META)
            .await?;
        match ran.status.code() {
            Some(0) => Ok(Some(text(&ran.stdout))),
            Some(1) => Ok(None),
            status => Err(FlowsError::git(READ_META, status)),
        }
    }

    /// The default branch, `origin`'s, and every branch under
    /// `refs/heads/flows`, read with one `for-each-ref`. A `default` that
    /// starts with `-` is never passed to git: it counts as missing. Where a
    /// branch is checked out is never kept, only whether it is.
    pub(crate) async fn read_refs(&self, default: &str) -> Result<Refs, FlowsError> {
        let usable = !default.is_empty() && !default.starts_with('-');
        let local = format!("refs/heads/{default}");
        let fetched = format!("refs/remotes/origin/{default}");
        let mut args = vec![
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(symref)%00%(worktreepath)",
        ];
        if usable {
            args.extend([local.as_str(), fetched.as_str()]);
        }
        args.push("refs/heads/flows");
        let ran = self.ok(&args, None, LISTING_MAX, READ_META).await?;
        let mut refs = Refs::default();
        for line in String::from_utf8_lossy(&ran.stdout).lines() {
            let mut fields = line.split('\0');
            let (Some(name), Some(tip), Some(symref), Some(worktree)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            if usable && name == local {
                refs.local = Some(tip.to_owned());
            } else if usable && name == fetched {
                refs.fetched = Some(tip.to_owned());
            } else if let Some(rest) = name.strip_prefix("refs/heads/flows") {
                let branch = match rest.strip_prefix('/') {
                    Some(after) => after,
                    None if rest.is_empty() => "",
                    None => continue,
                };
                refs.branches.push(FlowBranch {
                    name: branch.to_owned(),
                    tip: tip.to_owned(),
                    link: !symref.is_empty(),
                    checked_out: !worktree.is_empty(),
                });
            }
        }
        Ok(refs)
    }

    /// The entry at `path` in `commit`'s tree, itself (a folder is not
    /// listed); `None` when there is none.
    pub(crate) async fn entry_at(
        &self,
        commit: &str,
        path: &str,
    ) -> Result<Option<Entry>, FlowsError> {
        let args = ["ls-tree", "-z", "-l", "--full-tree", commit, "--", path];
        let ran = self.ok(&args, None, LISTING_MAX, READ_META).await?;
        Ok(entries_of(&ran.stdout)
            .into_iter()
            .find(|entry| entry.name == path))
    }

    /// The entries directly in `folder` of `commit`'s tree, named without
    /// the folder.
    pub(crate) async fn entries(
        &self,
        commit: &str,
        folder: &str,
    ) -> Result<Vec<Entry>, FlowsError> {
        let inside = format!("{folder}/");
        let args = ["ls-tree", "-z", "-l", "--full-tree", commit, "--", &inside];
        let ran = self.ok(&args, None, LISTING_MAX, READ_META).await?;
        Ok(entries_of(&ran.stdout)
            .into_iter()
            .filter_map(|mut entry| {
                let name = entry.name.strip_prefix(&inside)?.to_owned();
                entry.name = name;
                Some(entry)
            })
            .collect())
    }

    /// The object at `path` in `commit`'s tree, whatever it is; `None` when
    /// there is nothing there.
    pub(crate) async fn blob_at(
        &self,
        commit: &str,
        path: &str,
    ) -> Result<Option<String>, FlowsError> {
        Ok(self.entry_at(commit, path).await?.map(|entry| entry.object))
    }

    /// One blob's bytes, at most `max` of them; more is `Git`.
    pub(crate) async fn read_blob(&self, blob: &str, max: u64) -> Result<Vec<u8>, FlowsError> {
        let args = ["cat-file", "blob", blob];
        let ran = self
            .ok(&args, None, max.saturating_add(1), READ_META)
            .await?;
        if ran.stdout.len() as u64 > max {
            return Err(FlowsError::git(READ_META, None));
        }
        Ok(ran.stdout)
    }

    /// Every blob of `blobs` (each an object id and the size `ls-tree -l`
    /// gave), with one `cat-file --batch`. A blob whose size is not the one
    /// listed, a missing one, or an answer cut short is `Git`.
    pub(crate) async fn read_blobs(
        &self,
        blobs: &[(String, u64)],
    ) -> Result<Vec<Vec<u8>>, FlowsError> {
        if blobs.is_empty() {
            return Ok(Vec::new());
        }
        let input: String = blobs.iter().map(|(id, _)| format!("{id}\n")).collect();
        let bound = blobs
            .iter()
            .map(|(_, size)| size.saturating_add(BATCH_HEADER_MAX))
            .fold(0u64, u64::saturating_add);
        let ran = self
            .ok(
                &["cat-file", "--batch"],
                Some(input.as_bytes()),
                bound.saturating_add(1),
                READ_META,
            )
            .await?;
        parse_batch(&ran.stdout, blobs).ok_or(FlowsError::git(READ_META, None))
    }

    /// Whether META has a remote named `origin`.
    pub(crate) async fn has_origin(&self) -> Result<bool, FlowsError> {
        let args = ["remote", "get-url", "origin"];
        let ran = self.run(&args, None, SHORT_MAX, READ_META).await?;
        match ran.status.code() {
            Some(0) => Ok(true),
            // "No such remote".
            Some(2) => Ok(false),
            status => Err(FlowsError::git(READ_META, status)),
        }
    }

    /// `git fetch` of every branch of `origin` into `refs/remotes/origin/*`,
    /// within `within`, never into a local branch: the refspec is this
    /// module's, and `--refmap=` keeps git from also applying the configured
    /// one. Nothing else is fetched or written: no submodule, no
    /// `FETCH_HEAD`.
    pub(crate) async fn fetch(&self, within: Duration) -> Result<(), FetchFailure> {
        let args = [
            "fetch",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--refmap=",
            "origin",
            FETCH_REFSPEC,
        ];
        match git::run(self.command(&args), within, None, SHORT_MAX).await {
            Ok(ran) if ran.status.success() => Ok(()),
            Ok(ran) => Err(FetchFailure::Said(git::stderr_of(&ran))),
            Err(GitError::TimedOut) => Err(FetchFailure::TimedOut),
            Err(_) => Err(FetchFailure::NotRun),
        }
    }
}

/// Why a fetch failed.
#[derive(Debug)]
pub(crate) enum FetchFailure {
    /// git ran and failed: what it printed, to be cleaned before use.
    Said(String),
    TimedOut,
    /// git did not start.
    NotRun,
}

impl FetchFailure {
    /// The failure as the service answers it.
    pub(crate) fn into_error(self, scrub: impl FnOnce(&str) -> String) -> FlowsError {
        match self {
            FetchFailure::Said(said) => FlowsError::FetchFailed(scrub(&said)),
            FetchFailure::TimedOut => {
                FlowsError::FetchFailed("it did not finish in 120 seconds".to_owned())
            }
            FetchFailure::NotRun => FlowsError::git(FETCH_ORIGIN, None),
        }
    }
}

/// The trimmed text of a short answer.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// The entries of `ls-tree -z -l`: `<mode> <type> <object> <size>\t<name>`,
/// each ended by a NUL.
fn entries_of(out: &[u8]) -> Vec<Entry> {
    out.split(|b| *b == 0)
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let record = String::from_utf8_lossy(record);
            let (head, name) = record.split_once('\t')?;
            let mut fields = head.split_whitespace();
            let (mode, kind, object, size) = (
                fields.next()?,
                fields.next()?,
                fields.next()?,
                fields.next()?,
            );
            Some(Entry {
                mode: mode.to_owned(),
                kind: kind.to_owned(),
                object: object.to_owned(),
                size: size.parse().ok(),
                name: name.to_owned(),
            })
        })
        .collect()
}

/// `cat-file --batch`'s answer for `blobs`, in their order: for each, a
/// header `<id> blob <size>\n`, the bytes, and a newline. `None` when any
/// part is not as asked.
fn parse_batch(out: &[u8], blobs: &[(String, u64)]) -> Option<Vec<Vec<u8>>> {
    let mut rest = out;
    let mut read = Vec::with_capacity(blobs.len());
    for (id, size) in blobs {
        let end = rest.iter().position(|b| *b == b'\n')?;
        let header = std::str::from_utf8(&rest[..end]).ok()?;
        let mut fields = header.split(' ');
        let said_id = fields.next()?;
        let kind = fields.next()?;
        let said_size: u64 = fields.next()?.parse().ok()?;
        if said_id != id || kind != "blob" || said_size != *size {
            return None;
        }
        let start = end + 1;
        let stop = start.checked_add(usize::try_from(said_size).ok()?)?;
        if rest.len() <= stop || rest[stop] != b'\n' {
            return None;
        }
        read.push(rest[start..stop].to_vec());
        rest = &rest[stop + 1..];
    }
    Some(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_answer_is_read_only_when_whole() {
        let blobs = vec![("a1".to_owned(), 3), ("b2".to_owned(), 0)];
        let out = b"a1 blob 3\nxyz\nb2 blob 0\n\n";
        assert_eq!(
            parse_batch(out, &blobs),
            Some(vec![b"xyz".to_vec(), Vec::new()])
        );
        assert_eq!(parse_batch(&out[..out.len() - 1], &blobs), None);
        assert_eq!(parse_batch(b"a1 missing\n", &blobs), None);
        assert_eq!(parse_batch(b"a1 blob 4\nwxyz\nb2 blob 0\n\n", &blobs), None);
    }

    #[test]
    fn tree_entries_are_read_with_their_sizes() {
        let out =
            b"100644 blob abc       12\tflows/a.flow.json\x00040000 tree def       -\tflows/deeper\x00";
        let entries = entries_of(out);
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].size, entries[0].is_file()), (Some(12), true));
        assert_eq!((entries[1].size, entries[1].is_file()), (None, false));
        assert_eq!(entries[1].name, "flows/deeper");
    }
}
