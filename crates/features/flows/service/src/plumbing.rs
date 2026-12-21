//! Every git command the flows' service runs itself is built here, by
//! [`MetaGit::command`]: hooks off (by event and by name), no attribute
//! file read, no prompt, and git never climbing out of META's folder. The
//! commands are plumbing on objects and refs only: none reads or writes the
//! person's checkout or index.

use std::path::{Path, PathBuf};
use std::time::Duration;

use helmsmith_kernel::git::{self, GitError, HooksNotOff, HooksOff, Ran};
use tokio::process::Command;

use crate::error::{FlowsError, FETCH_ORIGIN, MOVE_BRANCH, READ_META, WRITE_COMMIT};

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
    /// The step a failure to read the repository names.
    read: &'static str,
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
    /// read once, each to be switched off by name.
    ///
    /// # Errors
    ///
    /// `Git` (`read META`) when the names cannot be read;
    /// `MetaHookNotSwitchable` when one cannot be switched off by name (a
    /// space, a quote). No command runs on META.
    pub(crate) async fn open(root: &Path) -> Result<MetaGit, FlowsError> {
        let hooks = HooksOff::read_strictly_why(root)
            .await
            .map_err(|why| match why {
                HooksNotOff::NameNotSwitchable => FlowsError::MetaHookNotSwitchable,
                HooksNotOff::Unreadable => FlowsError::git(READ_META, None),
            })?;
        Ok(MetaGit {
            root: root.to_owned(),
            hooks,
            read: READ_META,
        })
    }

    /// [`Self::open`] for another repository than META: every failure to
    /// read it names `read`.
    ///
    /// # Errors
    ///
    /// `Git` (`read`), as [`Self::open`].
    pub(crate) async fn open_reading(
        root: &Path,
        read: &'static str,
    ) -> Result<MetaGit, FlowsError> {
        let hooks = HooksOff::read_strictly(root)
            .await
            .map_err(|_| FlowsError::git(read, None))?;
        Ok(MetaGit {
            root: root.to_owned(),
            hooks,
            read,
        })
    }

    /// The step a failure to read the repository names.
    pub(crate) fn read_step(&self) -> &'static str {
        self.read
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The one place a git command of the flows' service is made: the
    /// kernel's isolated command with hooks off by name too, no attribute
    /// file (`core.attributesFile`, `GIT_ATTR_NOSYSTEM`), a temporary index
    /// never written split (a split write expires the shared index files the
    /// person's own index needs), no prompt, and
    /// `GIT_CEILING_DIRECTORIES` at META's parent, so a META whose `.git` is
    /// gone fails instead of git reading a repository around it.
    pub(crate) fn command(&self, args: &[&str]) -> Command {
        let mut all = vec![
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "core.splitIndex=false",
        ];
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

    /// [`Self::ok`] for a listing, kept whole: one longer than
    /// [`LISTING_MAX`] is `Git`, never read as if it ended there.
    async fn listing(&self, args: &[&str]) -> Result<Ran, FlowsError> {
        let ran = self
            .ok(args, None, LISTING_MAX.saturating_add(1), self.read)
            .await?;
        whole(&ran.stdout, LISTING_MAX, self.read)?;
        Ok(ran)
    }

    /// The commit `full_ref` points at; `None` when there is no such ref.
    pub(crate) async fn commit_of(&self, full_ref: &str) -> Result<Option<String>, FlowsError> {
        let rev = format!("{full_ref}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", "--end-of-options", &rev];
        let ran = self.run(&args, None, SHORT_MAX, self.read).await?;
        match ran.status.code() {
            Some(0) => Ok(Some(text(&ran.stdout))),
            Some(1) => Ok(None),
            status => Err(FlowsError::git(self.read, status)),
        }
    }

    /// The id that names no object, in META's object format: 40 zeros, or
    /// 64 for SHA-256.
    pub(crate) async fn object_format_zero(&self) -> Result<String, FlowsError> {
        let args = ["rev-parse", "--show-object-format"];
        let ran = self.ok(&args, None, SHORT_MAX, self.read).await?;
        Ok(match text(&ran.stdout).as_str() {
            "sha256" => "0".repeat(64),
            _ => "0".repeat(40),
        })
    }

    /// One commit on `parent` that writes `bytes` at `path`, or removes it
    /// when `None`, made through a temporary index in `index_dir`: the tree
    /// is `parent`'s (`read-tree`), so the rest of META stays in it. The
    /// bytes are stored as they are (`hash-object --no-filters`), and the
    /// commit is `who`'s, with `message`.
    pub(crate) async fn commit_one_path(
        &self,
        parent: &str,
        path: &str,
        bytes: Option<&[u8]>,
        message: &str,
        who: &Identity,
        index_dir: &Path,
    ) -> Result<String, FlowsError> {
        let index = index_dir.join("index");
        let indexed = |args: &[&str]| {
            let mut cmd = self.command(args);
            cmd.env("GIT_INDEX_FILE", &index);
            cmd
        };
        let step = |ran: Result<Ran, GitError>| match ran {
            Ok(ran) if ran.status.success() => Ok(ran),
            Ok(ran) => Err(FlowsError::git(WRITE_COMMIT, ran.status.code())),
            Err(_) => Err(FlowsError::git(WRITE_COMMIT, None)),
        };
        let within = git::local_timeout();
        step(git::run(indexed(&["read-tree", parent]), within, None, SHORT_MAX).await)?;
        match bytes {
            Some(bytes) => {
                let hash = ["hash-object", "-w", "--no-filters", "--stdin"];
                let blob =
                    step(git::run(self.command(&hash), within, Some(bytes), SHORT_MAX).await)?;
                let entry = format!("100644,{},{path}", text(&blob.stdout));
                let update = ["update-index", "--add", "--cacheinfo", &entry];
                step(git::run(indexed(&update), within, None, SHORT_MAX).await)?;
            }
            None => {
                let update = ["update-index", "--force-remove", "--", path];
                step(git::run(indexed(&update), within, None, SHORT_MAX).await)?;
            }
        }
        let tree = step(git::run(indexed(&["write-tree"]), within, None, SHORT_MAX).await)?;
        let tree = text(&tree.stdout);
        let mut commit = self.command(&["commit-tree", "--no-gpg-sign", &tree, "-p", parent]);
        commit
            .env("GIT_AUTHOR_NAME", &who.name)
            .env("GIT_AUTHOR_EMAIL", &who.email)
            .env("GIT_COMMITTER_NAME", &who.name)
            .env("GIT_COMMITTER_EMAIL", &who.email);
        let made = step(git::run(commit, within, Some(message.as_bytes()), SHORT_MAX).await)?;
        Ok(text(&made.stdout))
    }

    /// `update-ref --no-deref -m <message> refs/heads/<branch> <new> <old>`:
    /// the branch itself moves, never one it links to, and only from `old`
    /// (the zero id: only when there is none). On a non-zero exit the ref is
    /// read again: `FlowChanged` when it is not at `old` (or exists when
    /// `old` is the zero id), else `Git`. git's words are never read.
    pub(crate) async fn update_ref(
        &self,
        branch: &str,
        new: &str,
        old: &str,
        message: &str,
    ) -> Result<(), FlowsError> {
        let full = format!("refs/heads/{branch}");
        let args = ["update-ref", "--no-deref", "-m", message, &full, new, old];
        let ran = self.run(&args, None, SHORT_MAX, MOVE_BRANCH).await?;
        if ran.status.success() {
            return Ok(());
        }
        let now = self.commit_of(&full).await?;
        let none = old.bytes().all(|b| b == b'0');
        let moved = if none {
            now.is_some()
        } else {
            now.as_deref() != Some(old)
        };
        if moved {
            Err(FlowsError::FlowChanged)
        } else {
            Err(FlowsError::git(MOVE_BRANCH, ran.status.code()))
        }
    }

    /// Whether commit `a` is `b` or in its history.
    pub(crate) async fn is_ancestor(&self, a: &str, b: &str) -> Result<bool, FlowsError> {
        let args = ["merge-base", "--is-ancestor", a, b];
        let ran = self.run(&args, None, SHORT_MAX, self.read).await?;
        match ran.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            status => Err(FlowsError::git(self.read, status)),
        }
    }

    /// `merge-base a b`; `None` when the histories are unrelated (exit 1).
    pub(crate) async fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>, FlowsError> {
        let ran = self
            .run(&["merge-base", a, b], None, SHORT_MAX, self.read)
            .await?;
        match ran.status.code() {
            Some(0) => Ok(Some(text(&ran.stdout))),
            Some(1) => Ok(None),
            status => Err(FlowsError::git(self.read, status)),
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
        let ran = self.listing(&args).await?;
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
        let ran = self.listing(&args).await?;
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
        let ran = self.listing(&args).await?;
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
            .ok(&args, None, max.saturating_add(1), self.read)
            .await?;
        if ran.stdout.len() as u64 > max {
            return Err(FlowsError::git(self.read, None));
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
                self.read,
            )
            .await?;
        parse_batch(&ran.stdout, blobs).ok_or(FlowsError::git(self.read, None))
    }

    /// Whether META has a remote named `origin`.
    pub(crate) async fn has_origin(&self) -> Result<bool, FlowsError> {
        let args = ["remote", "get-url", "origin"];
        let ran = self.run(&args, None, SHORT_MAX, self.read).await?;
        match ran.status.code() {
            Some(0) => Ok(true),
            // "No such remote".
            Some(2) => Ok(false),
            status => Err(FlowsError::git(self.read, status)),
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

/// Who a commit is made as.
#[derive(Debug, Clone)]
pub(crate) struct Identity {
    pub(crate) name: String,
    pub(crate) email: String,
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

/// `Ok` unless `stdout` is longer than `max` bytes: then `Git`, since what
/// was kept is not all of it.
fn whole(stdout: &[u8], max: u64, read: &'static str) -> Result<(), FlowsError> {
    if stdout.len() as u64 > max {
        Err(FlowsError::git(read, None))
    } else {
        Ok(())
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
    use std::sync::OnceLock;

    use tempfile::TempDir;

    /// An empty `HOME` for this module's tests, set once before any git
    /// runs: the service's git drops `GIT_CONFIG_GLOBAL`, so it would read
    /// the developer's own configuration.
    static HOME: OnceLock<TempDir> = OnceLock::new();

    fn isolate() {
        HOME.get_or_init(|| {
            let home = tempfile::tempdir().unwrap();
            std::env::set_var("HOME", home.path());
            std::env::set_var("XDG_CONFIG_HOME", home.path());
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            home
        });
    }

    /// The test's own git in `cwd`, with an invented identity; stdout,
    /// trimmed.
    fn scratch(cwd: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C")
            .env("GIT_AUTHOR_NAME", "Flow Tester")
            .env("GIT_AUTHOR_EMAIL", "flows@example.invalid")
            .env("GIT_COMMITTER_NAME", "Flow Tester")
            .env("GIT_COMMITTER_EMAIL", "flows@example.invalid")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[tokio::test]
    async fn a_branch_moved_since_it_was_read_refuses_the_update() {
        isolate();
        let dir = tempfile::tempdir().unwrap();
        scratch(dir.path(), &["init", "-q", "-b", "main", "shop-meta"]);
        let root = dir.path().join("shop-meta");
        scratch(&root, &["commit", "-q", "--allow-empty", "-m", "c1"]);
        let c1 = scratch(&root, &["rev-parse", "HEAD"]);
        scratch(&root, &["commit", "-q", "--allow-empty", "-m", "c2"]);
        let c2 = scratch(&root, &["rev-parse", "HEAD"]);
        scratch(&root, &["update-ref", "refs/heads/flows/a", &c1]);
        scratch(&root, &["update-ref", "refs/heads/main", &c1]);
        let git = MetaGit::open(&root).await.unwrap();
        let zero = git.object_format_zero().await.unwrap();
        assert_eq!(zero, "0".repeat(40));
        // Moved since it was read: refused, and the branch stays.
        let main_first = c1.clone();
        let e = git
            .update_ref("flows/a", &c2, &zero, "m")
            .await
            .unwrap_err();
        assert!(matches!(e, FlowsError::FlowChanged), "{e:?}");
        let e = git.update_ref("flows/a", &c2, &c2, "m").await.unwrap_err();
        assert!(matches!(e, FlowsError::FlowChanged), "{e:?}");
        assert_eq!(
            scratch(&root, &["rev-parse", "refs/heads/flows/a"]),
            main_first
        );
        // Made from nothing, then refused from nothing.
        git.update_ref("flows/b", &c2, &zero, "m").await.unwrap();
        let e = git
            .update_ref("flows/b", &c2, &zero, "m")
            .await
            .unwrap_err();
        assert!(matches!(e, FlowsError::FlowChanged), "{e:?}");
        // A refusal that is not the compare-and-swap: flows/c cannot be made beside flows/c/d.
        scratch(&root, &["update-ref", "refs/heads/flows/c/d", &c1]);
        let e = git
            .update_ref("flows/c", &c2, &zero, "m")
            .await
            .unwrap_err();
        assert!(
            matches!(
                e,
                FlowsError::Git {
                    step: "move the flow's branch",
                    status: Some(128)
                }
            ),
            "{e:?}"
        );
        // A link to main is moved itself, never main.
        scratch(
            &root,
            &["symbolic-ref", "refs/heads/flows/s", "refs/heads/main"],
        );
        git.update_ref("flows/s", &c2, &c1, "m").await.unwrap();
        assert_eq!(scratch(&root, &["rev-parse", "refs/heads/main"]), c1);
    }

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
    fn a_listing_longer_than_its_bound_is_never_taken_as_whole() {
        assert!(whole(&[b'x'; 10], 10, READ_META).is_ok());
        assert!(matches!(
            whole(&[b'x'; 11], 10, READ_META),
            Err(FlowsError::Git {
                step: "read META",
                status: None
            })
        ));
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
