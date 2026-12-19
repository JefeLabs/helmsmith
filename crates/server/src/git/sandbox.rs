//! The git this computer runs in a person's repository for a sandboxed
//! agent's tool, every call with its guards: no transport but `file` and no
//! lazy fetch, every hook off by event and by name, no alternate refs
//! command, no automatic maintenance. A guard that cannot be made refuses the
//! step.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use helmsmith_protocol::sandbox::is_sandbox_name;
use tokio::process::Command;

use super::exec::{
    isolated_command, local_timeout, program_version, refuse_option_like, run, Ran, OUTPUT_MAX,
};
use super::worktree::{HOOK_KEYS, HOOK_KEYS_PATTERN};
use super::{branch_name_refused, is_commit_id, GitError};
use crate::child_env::set_sandbox_env;

/// The time an sbx call other than `create`, a turn or the record has.
pub const SBX_CALL_FOR: Duration = Duration::from_secs(30);

/// The time `create` has: the first one pulls the kit's image.
pub const SBX_CREATE_FOR: Duration = Duration::from_secs(300);

/// The first git whose guards can all be made: `GIT_NO_LAZY_FETCH` is read
/// from git 2.45, and an older git ignores it without a word.
pub const GUARDS_FROM: (u32, u32, u32) = (2, 45, 0);

/// Whether a git that said `version` takes every guard. A version that could
/// not be read does not.
#[must_use]
pub fn guards_hold_on(version: Option<(u32, u32, u32)>) -> bool {
    version.is_some_and(|version| version >= GUARDS_FROM)
}

/// What the isolated git sets itself, for a git given an exact environment
/// (which starts from nothing, so the isolated git's own settings are given
/// again).
pub const GIT_OWN_ENV: [(&str, &str); 8] = [
    ("GIT_TERMINAL_PROMPT", "0"),
    ("LC_ALL", "C"),
    ("LANGUAGE", "C"),
    ("GIT_EDITOR", ":"),
    ("GIT_ASKPASS", ""),
    ("GCM_INTERACTIVE", "never"),
    ("GIT_LITERAL_PATHSPECS", "1"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
];

/// Why no guarded git can be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unguarded {
    /// The git here is older than [`GUARDS_FROM`], or did not say its version.
    GitTooOld,
    /// The names the configuration gives hooks could not be read.
    ConfigUnread,
}

impl Unguarded {
    /// The words a person reads for the refusal, the last part of a
    /// sentence. Names the version needed and never a path.
    #[must_use]
    pub fn line(self) -> &'static str {
        match self {
            Unguarded::GitTooOld => {
                "this computer's git is older than 2.45, or did not say its version"
            }
            Unguarded::ConfigUnread => "the repository's git configuration could not be read",
        }
    }
}

/// What in a repository's configuration keeps a Strands Box agent from being limited to its
/// own folders ([`HostGit::box_limits`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxLimits {
    /// `extensions.worktreeConfig` is on: a copy's own entry, which the agent writes, would
    /// hold configuration git reads.
    pub worktree_config: bool,
    /// The refs are not kept as files (`extensions.refStorage` other than `files`): a branch
    /// has no folder of its own to grant.
    pub other_refs: bool,
}

/// A guarded git over one repository, opened once for a sequence of steps.
/// It holds the names the repository's configuration gives hooks and, for
/// a git given an exact environment, that environment, so it has no `Debug`.
pub struct HostGit {
    root: PathBuf,
    /// Each hook name the configuration defines, as bytes, in git's order.
    hooks: Vec<OsString>,
    /// `None`: the daemon's own git environment, less what the isolated git
    /// removes. `Some`: exactly these, [`GIT_OWN_ENV`] and the guards'
    /// variables.
    env: Option<Vec<(OsString, OsString)>>,
}

impl HostGit {
    /// Opens a guarded git over `root`: asks git's version (never kept) and
    /// reads the hook names the configuration gives, which `command` then
    /// switches off by name. `env` is the exact environment for a git that
    /// must have no more than that; `None` is the isolated git's.
    ///
    /// # Errors
    /// [`Unguarded::GitTooOld`] when git is older than [`GUARDS_FROM`] or
    /// does not say its version; [`Unguarded::ConfigUnread`] when the hook
    /// names cannot be read (the read fails, times out or is cut).
    pub async fn open(
        root: &Path,
        env: Option<&[(OsString, OsString)]>,
    ) -> Result<HostGit, Unguarded> {
        let version = program_version().await.ok().flatten();
        if !guards_hold_on(version) {
            return Err(Unguarded::GitTooOld);
        }
        let mut host = HostGit {
            root: root.to_path_buf(),
            hooks: Vec::new(),
            env: env.map(<[_]>::to_vec),
        };
        host.hooks = host.hook_names().await?;
        Ok(host)
    }

    /// The repository's own git folder (`--git-common-dir`, absolute and
    /// canonical): the same for a repository and each of its linked
    /// worktrees.
    ///
    /// # Errors
    /// A folder that is not in a git repository (`NotAGitRepo`), or git's
    /// failure.
    pub async fn git_folder(&self) -> Result<PathBuf, GitError> {
        let cmd = self.command(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
        let ran = run(cmd, local_timeout(), None, OUTPUT_MAX).await?;
        if !ran.status.success() {
            return Err(
                if String::from_utf8_lossy(&ran.stderr).contains("not a git repository") {
                    GitError::NotAGitRepo
                } else {
                    GitError::Failed {
                        status: ran.status.code(),
                    }
                },
            );
        }
        let text = ran.stdout_text();
        let Some(line) = text.lines().next().filter(|line| !line.is_empty()) else {
            return Err(GitError::NotAGitRepo);
        };
        Ok(tokio::fs::canonicalize(line).await?)
    }

    /// Runs a guarded git command and gives what it printed.
    async fn ran(&self, args: &[&str]) -> Result<Ran, GitError> {
        run(self.command(args), local_timeout(), None, OUTPUT_MAX).await
    }

    /// What in the repository's own configuration keeps a Strands Box agent from being
    /// limited to its own folders, read as git reads its extensions: the repository's
    /// configuration file alone (`--local`), with no file it includes. A key given more than
    /// once is read by its last value, as git reads it; a value that is not a boolean is
    /// never taken as off.
    ///
    /// # Errors
    /// git's failure, a value of `extensions.worktreeConfig` that is not a boolean included.
    pub async fn box_limits(&self) -> Result<BoxLimits, GitError> {
        let worktree = self
            .ran(&[
                "config",
                "--local",
                "--no-includes",
                "--type=bool",
                "--get",
                "extensions.worktreeConfig",
            ])
            .await?;
        let worktree_config = match worktree.status.code() {
            Some(0) => worktree.stdout_text() != "false",
            Some(1) => false,
            status => return Err(GitError::Failed { status }),
        };
        let refs = self
            .ran(&[
                "config",
                "--local",
                "--no-includes",
                "--get",
                "extensions.refStorage",
            ])
            .await?;
        let other_refs = match refs.status.code() {
            Some(0) => refs.stdout_text() != "files",
            Some(1) => false,
            status => return Err(GitError::Failed { status }),
        };
        Ok(BoxLimits {
            worktree_config,
            other_refs,
        })
    }

    /// Whether `name` is usable as the name of a local branch: the rules
    /// `git::is_valid_branch_name` applies before git runs (an empty name,
    /// `@`, a leading `-`, whitespace or a control character, `..`, `@{`, a
    /// trailing `/` or `.lock`), then `git check-ref-format --branch`, of
    /// which only the exit status is read. A name the rules refuse never
    /// reaches git.
    ///
    /// # Errors
    /// Git's own failure to run.
    pub async fn valid_branch_name(&self, name: &str) -> Result<bool, GitError> {
        if branch_name_refused(name) {
            return Ok(false);
        }
        let ran = self.ran(&["check-ref-format", "--branch", name]).await?;
        Ok(ran.status.success())
    }

    /// The full commit id `rev` names: `rev-parse --verify --end-of-options
    /// <rev>^{commit}`, so an annotated tag is read through to its commit and
    /// a tree or a missing name is no commit.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `rev` that starts with `-`;
    /// [`GitError::Failed`] for a name that is no commit.
    pub async fn commit_of(&self, rev: &str) -> Result<String, GitError> {
        refuse_option_like(rev)?;
        let spec = format!("{rev}^{{commit}}");
        let ran = self
            .ran(&["rev-parse", "--verify", "--end-of-options", &spec])
            .await?;
        ran.ok()?;
        let id = ran.stdout_text();
        if is_commit_id(&id) {
            Ok(id)
        } else {
            Err(GitError::Failed { status: None })
        }
    }

    /// The commit the local branch spelled exactly `branch` points at, `None`
    /// when there is no such branch: one `for-each-ref` of
    /// `refs/heads/<branch>`, of which only that ref, byte for byte, counts,
    /// so a pattern, another spelling or a tag is never taken for it. The
    /// caller checks `branch` with [`Self::valid_branch_name`] first.
    ///
    /// # Errors
    /// Git's failure.
    pub async fn branch_commit(&self, branch: &str) -> Result<Option<String>, GitError> {
        let reference = format!("refs/heads/{branch}");
        let ran = self
            .ran(&[
                "for-each-ref",
                "--format=%(objectname) %(refname)",
                &reference,
            ])
            .await?;
        ran.ok()?;
        Ok(ran.stdout_text().lines().find_map(|line| {
            let (commit, listed) = line.split_once(' ')?;
            (listed == reference && is_commit_id(commit)).then(|| commit.to_owned())
        }))
    }

    /// Makes the local branch `branch` at `commit` and nothing else:
    /// `update-ref refs/heads/<branch> <commit> ""`, a create-only write (the
    /// empty old value is "must not exist") that sets no tracking and no
    /// `branch.*` setting and, being plumbing, never recurses into
    /// submodules, as the porcelain branch command can from configuration.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `branch` that [`Self::valid_branch_name`]
    /// refuses, or a `commit` that is not a full commit id (the all-zero id
    /// is none: git takes it as "delete" and succeeds with nothing made);
    /// [`GitError::Failed`] when git refuses (a taken name, a tree, a missing
    /// object), with nothing made.
    pub async fn create_branch(&self, branch: &str, commit: &str) -> Result<(), GitError> {
        let all_zero = commit.bytes().all(|b| b == b'0');
        if !is_commit_id(commit) || all_zero || !self.valid_branch_name(branch).await? {
            return Err(GitError::UnsafeArgument);
        }
        let reference = format!("refs/heads/{branch}");
        self.ran(&["update-ref", &reference, commit, ""])
            .await?
            .ok()
    }

    /// Deletes the local branch `branch` only while it points at `commit`
    /// (a full commit id): `update-ref -d refs/heads/<branch> <commit>`.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `branch` that starts with `-` or a
    /// `commit` that is not a full commit id (the all-zero id is none: git
    /// takes it as "must not exist", so it would delete nothing and
    /// report success); [`GitError::Failed`] for a branch that moved on or is
    /// gone, which is not touched.
    pub async fn delete_branch_at(&self, branch: &str, commit: &str) -> Result<(), GitError> {
        refuse_option_like(branch)?;
        if !is_commit_id(commit) || commit.bytes().all(|b| b == b'0') {
            return Err(GitError::UnsafeArgument);
        }
        let reference = format!("refs/heads/{branch}");
        self.ran(&["update-ref", "-d", &reference, commit])
            .await?
            .ok()
    }

    /// `user.name` and `user.email` as git reads them in the repository (its
    /// own, else the person's), as [`commit_identity`] reads them but under
    /// the guards: `rev-parse --git-dir`, then `config --get` of each. A key
    /// that is not set (exit 1) or is empty is `None`.
    ///
    /// # Errors
    /// A folder that is not in a git repository, or a read git fails.
    pub async fn identity(&self) -> Result<(Option<String>, Option<String>), GitError> {
        self.ran(&["rev-parse", "--git-dir"]).await?.ok()?;
        Ok((
            self.config_value("user.name").await?,
            self.config_value("user.email").await?,
        ))
    }

    /// The first non-empty line `config --get <key>` prints; `None` for a key
    /// that is not set (exit 1) or is empty.
    async fn config_value(&self, key: &str) -> Result<Option<String>, GitError> {
        let ran = self.ran(&["config", "--get", key]).await?;
        match ran.status.code() {
            Some(0) => Ok(String::from_utf8_lossy(&ran.stdout)
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(str::to_owned)),
            Some(1) => Ok(None),
            status => Err(GitError::Failed { status }),
        }
    }

    /// Whether the repository's own git folder has `objects/info/alternates`:
    /// any entry there counts, a link or an empty file too, and it is read
    /// without following a link.
    ///
    /// # Errors
    /// [`Self::git_folder`]'s, or a read of the folder that fails for a
    /// reason other than the entry not being there.
    pub async fn borrows_objects(&self) -> Result<bool, GitError> {
        let alternates = self.git_folder().await?.join("objects/info/alternates");
        match tokio::fs::symlink_metadata(alternates).await {
            Ok(_) => Ok(true),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(false)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Deletes every ref under `prefix`, which must be `refs/sandboxes/<a
    /// sandbox's name>/` and nothing else: `for-each-ref
    /// --format=%(refname) <prefix>`, then `update-ref -d` for each. Gives
    /// how many were deleted.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for any other prefix (git is not run);
    /// [`GitError::Failed`] for a ref git would not delete, which stops the
    /// deletion there.
    pub async fn delete_refs_under(&self, prefix: &str) -> Result<usize, GitError> {
        let one_sandbox = prefix
            .strip_prefix("refs/sandboxes/")
            .and_then(|rest| rest.strip_suffix('/'))
            .is_some_and(is_sandbox_name);
        if !one_sandbox {
            return Err(GitError::UnsafeArgument);
        }
        let listed = self
            .ran(&["for-each-ref", "--format=%(refname)", prefix])
            .await?;
        listed.ok()?;
        let text = String::from_utf8_lossy(&listed.stdout).into_owned();
        let mut deleted = 0;
        for reference in text.lines().filter(|line| line.starts_with(prefix)) {
            self.ran(&["update-ref", "-d", reference]).await?.ok()?;
            deleted += 1;
        }
        Ok(deleted)
    }

    /// Each ref under `refs/sandboxes/<sandbox>/`, with its commit, in git's
    /// order: `for-each-ref --format=%(objectname) %(refname) <that prefix>`,
    /// of which only the refs under it count.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `sandbox` that is not a sandbox's
    /// name (git is not run); git's failure.
    pub async fn refs_of_sandbox(&self, sandbox: &str) -> Result<Vec<(String, String)>, GitError> {
        if !is_sandbox_name(sandbox) {
            return Err(GitError::UnsafeArgument);
        }
        let prefix = format!("refs/sandboxes/{sandbox}/");
        let ran = self
            .ran(&["for-each-ref", "--format=%(objectname) %(refname)", &prefix])
            .await?;
        ran.ok()?;
        Ok(ran
            .stdout_text()
            .lines()
            .filter_map(|line| {
                let (commit, reference) = line.split_once(' ')?;
                (reference.starts_with(&prefix) && is_commit_id(commit))
                    .then(|| (reference.to_owned(), commit.to_owned()))
            })
            .collect())
    }

    /// Keeps `commit` (a full commit id) under
    /// `refs/sandboxes/<sandbox>/kept/<n>/<branch>`, `<n>` one more than the
    /// highest number kept for `branch` (1 for the first): `update-ref -m
    /// "smithagents: a waiting commit kept" <ref> <commit> <the zero id>`,
    /// which makes the ref only while there is none. Gives the ref.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] (git is not run) for a `sandbox` that is
    /// not a sandbox's name, a `commit` that is not a full commit id, or a
    /// `branch` the rules refuse, that could be part of a refspec, or that is
    /// `kept` or starts with `kept/` (its waiting ref would sit among the kept
    /// ones); git's failure, as when the ref was made meanwhile.
    pub async fn keep_ref(
        &self,
        sandbox: &str,
        branch: &str,
        commit: &str,
    ) -> Result<String, GitError> {
        let in_a_refspec = |c: char| matches!(c, ':' | '*' | '?' | '[' | '\\' | '^' | '~');
        let among_kept = branch == "kept" || branch.starts_with("kept/");
        let usable = is_commit_id(commit) && !commit.bytes().all(|b| b == b'0');
        if !is_sandbox_name(sandbox)
            || branch_name_refused(branch)
            || branch.contains(in_a_refspec)
            || among_kept
            || !usable
        {
            return Err(GitError::UnsafeArgument);
        }
        let kept = format!("refs/sandboxes/{sandbox}/kept/");
        let highest = self
            .refs_of_sandbox(sandbox)
            .await?
            .iter()
            .filter_map(|(reference, _)| {
                let (number, rest) = reference.strip_prefix(&kept)?.split_once('/')?;
                (rest == branch).then(|| number.parse::<u64>().ok())?
            })
            .max()
            .unwrap_or(0);
        let reference = format!("{kept}{}/{branch}", highest.saturating_add(1));
        let none = "0".repeat(commit.len());
        self.ran(&[
            "update-ref",
            "-m",
            "smithagents: a waiting commit kept",
            &reference,
            commit,
            &none,
        ])
        .await?
        .ok()?;
        Ok(reference)
    }

    /// Deletes `reference`, a ref [`HostGit::keep_ref`] made (under
    /// `refs/sandboxes/<a sandbox's name>/kept/`), only while it is at
    /// `commit`: `update-ref -d <reference> <commit>`.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for any other ref or a `commit` that is
    /// not a full commit id (git is not run); [`GitError::Failed`] when the
    /// ref is not at `commit`.
    pub async fn delete_kept_at(&self, reference: &str, commit: &str) -> Result<(), GitError> {
        let in_a_refspec = |c: char| matches!(c, ':' | '*' | '?' | '[' | '\\' | '^' | '~');
        let kept = reference
            .strip_prefix("refs/sandboxes/")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(sandbox, rest)| {
                is_sandbox_name(sandbox)
                    && rest.starts_with("kept/")
                    && !rest.contains(in_a_refspec)
            });
        let usable = is_commit_id(commit) && !commit.bytes().all(|b| b == b'0');
        if !kept || !usable {
            return Err(GitError::UnsafeArgument);
        }
        self.ran(&["update-ref", "-d", reference, commit])
            .await?
            .ok()
    }

    /// Whether git takes the address `/sandbox/<sandbox>` as it is: `ls-remote
    /// --upload-pack=<upload_pack> --get-url /sandbox/<sandbox>` prints the
    /// address after the repository's `url.<base>.insteadOf` settings, and
    /// only that line, byte for byte, is `true`. Nothing is fetched and no
    /// command runs.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `sandbox` that is not a sandbox's
    /// name; git's failure.
    pub async fn sandbox_address(
        &self,
        upload_pack: &str,
        sandbox: &str,
    ) -> Result<bool, GitError> {
        if !is_sandbox_name(sandbox) {
            return Err(GitError::UnsafeArgument);
        }
        let address = format!("/sandbox/{sandbox}");
        let ran = self
            .ran(&[
                "ls-remote",
                &format!("--upload-pack={upload_pack}"),
                "--get-url",
                &address,
            ])
            .await?;
        ran.ok()?;
        Ok(ran.stdout == format!("{address}\n").as_bytes())
    }

    /// Fetches the sandbox's branch and nothing else, into
    /// `refs/sandboxes/<sandbox>/<branch>`: `fetch --no-tags
    /// --no-recurse-submodules --no-prune --no-write-fetch-head
    /// --no-auto-maintenance --upload-pack=<upload_pack> /sandbox/<sandbox>
    /// +refs/heads/<branch>:refs/sandboxes/<sandbox>/<branch>`, given a URL and
    /// no remote's name, so no `remote.*` setting is read. Gives the commit
    /// the fetched ref is at, `None` when it is not there. It runs the fetch
    /// only: the address question and the alternates refusal are the
    /// caller's.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `sandbox` that is not a sandbox's
    /// name or a `branch` that could be an option, a path or part of a
    /// refspec; [`GitError::Failed`] when the fetch fails; [`GitError::TimedOut`].
    pub async fn fetch_sandbox_branch(
        &self,
        upload_pack: &str,
        sandbox: &str,
        branch: &str,
    ) -> Result<Option<String>, GitError> {
        let in_a_refspec = |c: char| matches!(c, ':' | '*' | '?' | '[' | '\\' | '^' | '~');
        if !is_sandbox_name(sandbox) || branch_name_refused(branch) || branch.contains(in_a_refspec)
        {
            return Err(GitError::UnsafeArgument);
        }
        let ours = format!("refs/sandboxes/{sandbox}/{branch}");
        let ran = run(
            self.command(&[
                "fetch",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-prune",
                "--no-write-fetch-head",
                "--no-auto-maintenance",
                &format!("--upload-pack={upload_pack}"),
                &format!("/sandbox/{sandbox}"),
                &format!("+refs/heads/{branch}:{ours}"),
            ]),
            SBX_CALL_FOR,
            None,
            OUTPUT_MAX,
        )
        .await?;
        ran.ok()?;
        self.ref_commit(&ours).await
    }

    /// `git bundle verify <bundle>` in the repository: whether git takes the
    /// bundle and the repository holds every commit it starts from. Only the
    /// exit status is read.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a path that is not valid text or does
    /// not start with `/`; git's failure to run.
    pub async fn verify_bundle(&self, bundle: &Path) -> Result<bool, GitError> {
        let path = bundle_path(bundle)?;
        let ran = self.ran(&["bundle", "verify", path]).await?;
        Ok(ran.status.success())
    }

    /// Fetches `refs/heads/<branch>` of `bundle` and nothing else into
    /// `refname`, which must be under `refs/sandboxes/`: `fetch --no-tags
    /// --no-recurse-submodules --no-prune --no-write-fetch-head
    /// --no-auto-maintenance <bundle> +refs/heads/<branch>:<refname>`, given a
    /// path and no remote's name. Gives the commit the ref is at after it,
    /// `None` when it is not there. The bundle's verification is the
    /// caller's.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `bundle` that is not valid text or
    /// does not start with `/`, a `branch` that could be an option, a path or
    /// part of a refspec, or a `refname` that is not under `refs/sandboxes/`
    /// or could be part of a refspec; [`GitError::Failed`] when the fetch
    /// fails; [`GitError::TimedOut`].
    pub async fn fetch_bundle(
        &self,
        bundle: &Path,
        branch: &str,
        refname: &str,
    ) -> Result<Option<String>, GitError> {
        let path = bundle_path(bundle)?;
        let in_a_refspec = |c: char| matches!(c, ':' | '*' | '?' | '[' | '\\' | '^' | '~');
        let usable_ref = refname
            .strip_prefix("refs/sandboxes/")
            .is_some_and(|rest| !rest.is_empty() && !rest.contains(in_a_refspec));
        if branch_name_refused(branch) || branch.contains(in_a_refspec) || !usable_ref {
            return Err(GitError::UnsafeArgument);
        }
        let ran = run(
            self.command(&[
                "fetch",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-prune",
                "--no-write-fetch-head",
                "--no-auto-maintenance",
                path,
                &format!("+refs/heads/{branch}:{refname}"),
            ]),
            SBX_CREATE_FOR,
            None,
            OUTPUT_MAX,
        )
        .await?;
        ran.ok()?;
        self.ref_commit(refname).await
    }

    /// The commit the ref spelled exactly `refname` points at, `None` when
    /// there is none: one `for-each-ref` of it, of which only that ref, byte
    /// for byte, counts.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a name that starts with `-`; git's
    /// failure.
    pub async fn ref_commit(&self, refname: &str) -> Result<Option<String>, GitError> {
        refuse_option_like(refname)?;
        let ran = self
            .ran(&["for-each-ref", "--format=%(objectname) %(refname)", refname])
            .await?;
        ran.ok()?;
        Ok(ran.stdout_text().lines().find_map(|line| {
            let (commit, listed) = line.split_once(' ')?;
            (listed == refname && is_commit_id(commit)).then(|| commit.to_owned())
        }))
    }

    /// Moves the local branch `branch` from `old` to `new`, both full commit
    /// ids, and only while it is at `old`: `update-ref -m "smithagents: the
    /// sandbox's commits" refs/heads/<branch> <new> <old>`. Not a
    /// fast-forward check: the old head stays in the branch's reflog.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `branch` the rules refuse or an id
    /// that is not a full commit id (the all-zero id is none: git takes it as
    /// "delete" or "must not exist"); [`GitError::Failed`] when the branch is
    /// not at `old`.
    pub async fn move_branch(&self, branch: &str, new: &str, old: &str) -> Result<(), GitError> {
        let usable = |id: &str| is_commit_id(id) && !id.bytes().all(|b| b == b'0');
        if branch_name_refused(branch) || !usable(new) || !usable(old) {
            return Err(GitError::UnsafeArgument);
        }
        let reference = format!("refs/heads/{branch}");
        self.ran(&[
            "update-ref",
            "-m",
            "smithagents: the sandbox's commits",
            &reference,
            new,
            old,
        ])
        .await?
        .ok()
    }

    /// Whether a worktree of the repository (the main one or a linked one)
    /// has `branch` checked out: `worktree list --porcelain -z` has a
    /// `branch refs/heads/<branch>` field.
    ///
    /// # Errors
    /// Git's failure.
    pub async fn branch_checked_out(&self, branch: &str) -> Result<bool, GitError> {
        let ran = self.ran(&["worktree", "list", "--porcelain", "-z"]).await?;
        ran.ok()?;
        let wanted = format!("branch refs/heads/{branch}");
        Ok(ran
            .stdout
            .split(|b| *b == 0)
            .any(|field| field == wanted.as_bytes()))
    }

    /// Whether the commit `commit` (a full commit id) is the tip of the local
    /// branch `branch` or in its history: `rev-parse --verify --quiet
    /// --end-of-options` of the branch's tip and of the commit, then
    /// `merge-base --is-ancestor <commit> <tip>`. `false` when the branch is
    /// gone or the repository does not have the commit.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for a `commit` that is not a full commit
    /// id or a `branch` the rules refuse; git's failure.
    pub async fn is_on_branch(&self, commit: &str, branch: &str) -> Result<bool, GitError> {
        if !is_commit_id(commit) || branch_name_refused(branch) {
            return Err(GitError::UnsafeArgument);
        }
        let Some(tip) = self.commit_at(&format!("refs/heads/{branch}")).await? else {
            return Ok(false);
        };
        if self.commit_at(commit).await?.as_deref() != Some(commit) {
            return Ok(false);
        }
        let ran = self
            .ran(&["merge-base", "--is-ancestor", commit, &tip])
            .await?;
        match ran.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            status => Err(GitError::Failed { status }),
        }
    }

    /// Whether the repository holds both commits and `commit` is `of` or one
    /// of its ancestors: `merge-base --is-ancestor <commit> <of>`. A commit
    /// it does not hold is no ancestor.
    ///
    /// # Errors
    /// [`GitError::UnsafeArgument`] for either that is not a full commit id;
    /// git's failure.
    pub async fn is_ancestor(&self, commit: &str, of: &str) -> Result<bool, GitError> {
        if !is_commit_id(commit) || !is_commit_id(of) {
            return Err(GitError::UnsafeArgument);
        }
        for held in [commit, of] {
            if self.commit_at(held).await?.as_deref() != Some(held) {
                return Ok(false);
            }
        }
        let ran = self
            .ran(&["merge-base", "--is-ancestor", commit, of])
            .await?;
        match ran.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            status => Err(GitError::Failed { status }),
        }
    }

    /// The commit `rev` names, `None` when it names none: `rev-parse
    /// --verify --quiet --end-of-options <rev>^{commit}`.
    async fn commit_at(&self, rev: &str) -> Result<Option<String>, GitError> {
        let ran = self
            .ran(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &format!("{rev}^{{commit}}"),
            ])
            .await?;
        match ran.status.code() {
            Some(0) => Ok(Some(ran.stdout_text()).filter(|id| !id.is_empty())),
            Some(1) => Ok(None),
            status => Err(GitError::Failed { status }),
        }
    }

    /// A git command over the repository with every guard: no alternate
    /// refs command, no transport but `file`, no lazy fetch, and every hook
    /// the configuration names off through git's own numbered settings
    /// (never `-c`, which reads a key up to its first `=` and so cannot
    /// switch off a hook named `a=b`), on top of the isolated git's own
    /// switches (no hooks folder, no automatic maintenance, every event's
    /// hooks off).
    pub(super) fn command(&self, args: &[&str]) -> Command {
        let mut all = vec!["-c", "core.alternateRefsCommand="];
        all.extend_from_slice(args);
        let mut cmd = isolated_command(&self.root, &all);
        let mut guards: Vec<(OsString, OsString)> = vec![
            ("GIT_ALLOW_PROTOCOL".into(), "file".into()),
            ("GIT_NO_LAZY_FETCH".into(), "1".into()),
        ];
        if !self.hooks.is_empty() {
            guards.push((
                "GIT_CONFIG_COUNT".into(),
                self.hooks.len().to_string().into(),
            ));
            for (i, name) in self.hooks.iter().enumerate() {
                let mut key = OsString::from("hook.");
                key.push(name);
                key.push(".enabled");
                guards.push((format!("GIT_CONFIG_KEY_{i}").into(), key));
                guards.push((format!("GIT_CONFIG_VALUE_{i}").into(), "false".into()));
            }
        }
        match &self.env {
            None => {
                cmd.envs(guards);
            }
            Some(env) => {
                let own = GIT_OWN_ENV
                    .iter()
                    .map(|(name, value)| (OsString::from(name), OsString::from(value)));
                let all: Vec<(OsString, OsString)> =
                    env.iter().cloned().chain(own).chain(guards).collect();
                set_sandbox_env(&mut cmd, &all);
            }
        }
        cmd
    }

    /// Each name the configuration gives a hook (`hook.<name>.<key>`, split
    /// at the key's last `.`), once, in git's order, as bytes: a name is
    /// never changed or left out for what it holds, since it travels in a
    /// variable and not in an argument.
    async fn hook_names(&self) -> Result<Vec<OsString>, Unguarded> {
        let mut read = HOOK_KEYS.to_vec();
        read.push(HOOK_KEYS_PATTERN);
        let ran = run(self.command(&read), local_timeout(), None, OUTPUT_MAX)
            .await
            .map_err(|_| Unguarded::ConfigUnread)?;
        match ran.status.code() {
            Some(0) => {}
            // No key matches.
            Some(1) => return Ok(Vec::new()),
            _ => return Err(Unguarded::ConfigUnread),
        }
        // An answer as long as the most kept may have been cut.
        if u64::try_from(ran.stdout.len()).unwrap_or(u64::MAX) >= OUTPUT_MAX {
            return Err(Unguarded::ConfigUnread);
        }
        let mut names: Vec<OsString> = Vec::new();
        for key in ran.stdout.split(|b| *b == 0).filter(|key| !key.is_empty()) {
            let Some(name) = key
                .strip_prefix(b"hook.")
                .and_then(|rest| rest.iter().rposition(|b| *b == b'.').map(|at| &rest[..at]))
            else {
                continue;
            };
            let name = OsStr::from_bytes(name);
            if !names.iter().any(|seen| seen == name) {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }
}

/// A bundle's path as git is given it: valid text that starts with `/`, so it
/// is never read as an option or a remote's name.
fn bundle_path(bundle: &Path) -> Result<&str, GitError> {
    bundle
        .to_str()
        .filter(|path| path.starts_with('/'))
        .ok_or(GitError::UnsafeArgument)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    use tempfile::TempDir;

    use super::super::exec::{
        parse_version, program, programs_to_test, runs_hooks_from_configuration, with_git_program,
    };
    use super::*;

    fn tmp() -> TempDir {
        tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"))
    }

    /// Runs the real git in `dir` on a scratch home with no system file, so
    /// no helper of this computer's can be asked.
    fn git_os(dir: &Path, args: &[&OsStr]) -> String {
        let home = dir.parent().unwrap_or(dir).join("scratch-home");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test User",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &home)
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap_or_else(|e| panic!("git did not start: {e}"));
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// What the real git printed for `args` in `dir`.
    fn git(dir: &Path, args: &[&str]) -> String {
        let os: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        git_os(dir, &os)
    }

    fn repo(tmp: &TempDir, name: &str) -> PathBuf {
        let dir = tmp.path().join(name);
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        git(&dir, &["init", "-b", "main"]);
        git(&dir, &["commit", "--allow-empty", "-m", "init"]);
        dir
    }

    /// The test's own plain git in `dir`, its exit code and nothing else: not
    /// checked, with `GIT_SSH_COMMAND` and `GIT_SSH` removed from that
    /// command's own environment, so a control through ssh runs
    /// `core.sshCommand` (a canary) and never a real ssh.
    fn git_may_fail(dir: &Path, args: &[&str]) -> Option<i32> {
        let home = dir.parent().unwrap_or(dir).join("scratch-home");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &home)
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_SSH_COMMAND")
            .env_remove("GIT_SSH")
            .output()
            .unwrap_or_else(|e| panic!("git did not start: {e}"))
            .status
            .code()
    }

    /// A guarded stand-in that writes `ran` and exits 1.
    fn canary(tmp: &TempDir, name: &str, ran: &Path) -> PathBuf {
        helmsmith_test_support::shell_script(
            &tmp.path().join(name),
            &format!("touch '{}'\nexit 1", ran.display()),
        )
    }

    /// A guarded stand-in that runs `git upload-pack <repo>` whatever path
    /// git hands it.
    fn upload_pack_in(tmp: &TempDir, repo: &Path) -> PathBuf {
        helmsmith_test_support::shell_script(
            &tmp.path().join("upload-pack-in"),
            &format!(
                "exec '{}' upload-pack '{}'",
                program().display(),
                repo.display()
            ),
        )
    }

    /// A guarded stand-in for git that writes each argument on a line of
    /// `<tmp>/args`, then runs `real` with them.
    fn recording_git(tmp: &TempDir, real: &Path) -> PathBuf {
        helmsmith_test_support::shell_script(
            &tmp.path().join("recording-git"),
            &format!(
                "for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done\nexec '{}' \"$@\"",
                tmp.path().join("args").display(),
                real.display()
            ),
        )
    }

    /// A git that answers `--version` with `said` and runs the real git for
    /// every other argument list.
    fn git_that_says(tmp: &TempDir, said: &str) -> PathBuf {
        let real = program();
        let path = tmp.path().join("git-that-says");
        helmsmith_test_support::shell_script(
            &path,
            &format!(
                "if [ \"$1\" = --version ]; then echo '{said}'; exit 0; fi\nexec '{}' \"$@\"",
                real.display()
            ),
        )
    }

    #[tokio::test]
    async fn a_host_git_command_carries_every_guard() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        // A name `-c` cannot hold, a plain one, and one with a byte that is not UTF-8, in that order.
        let odd = |key: &[u8]| OsStr::from_bytes(key).to_owned();
        for (key, value) in [
            (OsString::from("hook.a=b.event"), "reference-transaction"),
            (OsString::from("hook.a=b.command"), "true"),
            (OsString::from("hook.plain.event"), "pre-commit"),
            (OsString::from("hook.plain.command"), "true"),
            (odd(b"hook.n\xffx.event"), "pre-commit"),
            (odd(b"hook.n\xffx.command"), "true"),
        ] {
            git_os(
                &repo,
                &[OsStr::new("config"), key.as_os_str(), OsStr::new(value)],
            );
        }
        // The test's own HOME and PATH, so no person's configuration is read.
        let home = tmp.path().join("home");
        std::fs::create_dir(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        let env: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), home.into()),
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ];
        let host = HostGit::open(&repo, Some(env.as_slice()))
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let cmd = host.command(&["status"]);
        let args: Vec<&OsStr> = cmd.as_std().get_args().collect();
        let at = args
            .iter()
            .position(|a| *a == "status")
            .unwrap_or_else(|| panic!("no status argument"));
        assert_eq!(
            args[at - 2..at],
            [OsStr::new("-c"), OsStr::new("core.alternateRefsCommand=")]
        );
        assert!(
            !args
                .iter()
                .any(|a| a.as_bytes().windows(3).any(|w| w == b"a=b")
                    || a.as_bytes().contains(&0xff)),
            "a hook's name went into -c"
        );
        let env: HashMap<&OsStr, Option<&OsStr>> = cmd.as_std().get_envs().collect();
        let set = |k: &str| env.get(OsStr::new(k)).copied().flatten();
        assert_eq!(set("GIT_ALLOW_PROTOCOL"), Some(OsStr::new("file")));
        assert_eq!(set("GIT_NO_LAZY_FETCH"), Some(OsStr::new("1")));
        let count: usize = set("GIT_CONFIG_COUNT")
            .and_then(OsStr::to_str)
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("no GIT_CONFIG_COUNT"));
        let keys: Vec<&OsStr> = (0..count)
            .map(|i| {
                set(&format!("GIT_CONFIG_KEY_{i}"))
                    .unwrap_or_else(|| panic!("no key for number {i}"))
            })
            .collect();
        assert!(
            (0..count).all(|i| set(&format!("GIT_CONFIG_VALUE_{i}")) == Some(OsStr::new("false"))),
            "a value is not false"
        );
        // Containment, in the configuration's order: the command line's own
        // event switches are listed by the read too, so they are among the keys.
        let ours = [
            OsStr::new("hook.a=b.enabled"),
            OsStr::new("hook.plain.enabled"),
            OsStr::from_bytes(b"hook.n\xffx.enabled"),
        ];
        let at: Vec<usize> = ours
            .iter()
            .map(|k| {
                keys.iter()
                    .position(|x| x == k)
                    .unwrap_or_else(|| panic!("{k:?} is not switched off"))
            })
            .collect();
        assert!(
            at.windows(2).all(|w| w[0] < w[1]),
            "the names are not in the configuration's order"
        );
    }

    #[tokio::test]
    async fn a_configuration_that_cannot_be_read_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let config = repo.join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap_or_else(|e| panic!("{e}"));
        text.push_str("[hook \"broken\"\n");
        std::fs::write(&config, text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            HostGit::open(&repo, None).await.err(),
            Some(Unguarded::ConfigUnread)
        );
    }

    #[test]
    fn the_guards_hold_from_git_2_45() {
        assert!(!guards_hold_on(Some((2, 44, 9))));
        assert!(guards_hold_on(Some((2, 45, 0))));
        assert!(guards_hold_on(Some((2, 56, 1))));
        assert!(!guards_hold_on(None));
    }

    #[tokio::test]
    async fn an_older_git_or_one_that_does_not_say_its_version_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        for said in ["git version 2.44.9", "git version unknown"] {
            let stand_in = git_that_says(&tmp, said);
            assert_eq!(
                with_git_program(stand_in, HostGit::open(&repo, None))
                    .await
                    .err(),
                Some(Unguarded::GitTooOld),
                "{said}"
            );
        }
        assert!(
            HostGit::open(&repo, None).await.is_ok(),
            "the real git here is refused"
        );
    }

    /// A git that says it is 2.50.0 and prints `OUTPUT_MAX` bytes for
    /// everything else, so the read of the hook names is cut.
    fn git_that_prints_too_much(tmp: &TempDir) -> PathBuf {
        let path = tmp.path().join("git-that-prints-too-much");
        helmsmith_test_support::shell_script(
            &path,
            &format!(
                "if [ \"$1\" = --version ]; then echo 'git version 2.50.0'; exit 0; fi\nhead -c {OUTPUT_MAX} /dev/zero"
            ),
        )
    }

    /// A git that says it is 2.50.0 once and then removes itself, so the next
    /// time it is asked to start it cannot be.
    fn git_that_cannot_start_twice(tmp: &TempDir) -> PathBuf {
        let path = tmp.path().join("git-that-cannot-start-twice");
        helmsmith_test_support::shell_script(
            &path,
            "if [ \"$1\" = --version ]; then echo 'git version 2.50.0'; rm -f -- \"$0\"; exit 0; fi\nexit 0",
        )
    }

    #[tokio::test]
    async fn a_cut_answer_to_the_hook_names_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let stand_in = git_that_prints_too_much(&tmp);
        assert_eq!(
            with_git_program(stand_in, HostGit::open(&repo, None))
                .await
                .err(),
            Some(Unguarded::ConfigUnread)
        );
    }

    #[tokio::test]
    async fn a_git_that_cannot_be_started_for_the_hook_names_gives_no_host_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let stand_in = git_that_cannot_start_twice(&tmp);
        assert_eq!(
            with_git_program(stand_in.clone(), HostGit::open(&repo, None))
                .await
                .err(),
            Some(Unguarded::ConfigUnread)
        );
        assert!(!stand_in.exists(), "the stand-in was not run once");
    }

    #[test]
    fn the_exact_environment_repeats_what_the_isolated_git_sets() {
        let cmd = isolated_command(Path::new("/"), &["status"]);
        let set: std::collections::BTreeSet<(OsString, OsString)> = cmd
            .as_std()
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
            .collect();
        let own: std::collections::BTreeSet<(OsString, OsString)> = GIT_OWN_ENV
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        assert_eq!(set, own);
    }

    /// The exact environment a test gives a `HostGit`: a scratch home of its
    /// own, no system file and the `PATH`.
    fn host_env(tmp: &TempDir) -> Vec<(OsString, OsString)> {
        let home = tmp.path().join("scratch-home");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("no home: {e}"));
        vec![
            ("HOME".into(), home.into()),
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ]
    }

    /// A git that logs each call (an `ARGS` line with every argument in
    /// brackets, then the guard variables it was given) and then runs the
    /// real git.
    fn git_that_logs(tmp: &TempDir, log: &Path) -> PathBuf {
        let real = program();
        let path = tmp.path().join("git-that-logs");
        helmsmith_test_support::shell_script(
            &path,
            &format!(
                "printf ARGS >> '{log}'\nfor a in \"$@\"; do printf ' [%s]' \"$a\" >> '{log}'; done\nprintf '\\n' >> '{log}'\nenv | grep -E '^GIT_(ALLOW_PROTOCOL|NO_LAZY_FETCH|CONFIG_)' >> '{log}'\nexec '{real}' \"$@\"",
                log = log.display(),
                real = real.display()
            ),
        )
    }

    /// Runs `f` over a `HostGit` opened with the test's own environment, every
    /// git of it the logging stand-in. Gives `f`'s answer and the log's path.
    async fn logged<T, Fut>(
        tmp: &TempDir,
        repo: &Path,
        f: impl FnOnce(HostGit) -> Fut,
    ) -> (T, PathBuf)
    where
        Fut: std::future::Future<Output = T>,
    {
        // A hook defined by name, which every call must switch off by name.
        git(repo, &["config", "hook.plain.event", "pre-commit"]);
        git(repo, &["config", "hook.plain.command", "true"]);
        let log = tmp.path().join("calls.log");
        let stand_in = git_that_logs(tmp, &log);
        let env = host_env(tmp);
        let answer = with_git_program(stand_in, async {
            let host = HostGit::open(repo, Some(env.as_slice()))
                .await
                .unwrap_or_else(|e| panic!("{e:?}"));
            f(host).await
        })
        .await;
        (answer, log)
    }

    fn log_text(log: &Path) -> String {
        std::fs::read_to_string(log).unwrap_or_else(|e| panic!("no log: {e}"))
    }

    /// The last logged call that has `verb` as an argument: its `ARGS` line,
    /// and the guard variables it ran with.
    fn call_of(log: &Path, verb: &str) -> (String, String) {
        let mut calls: Vec<(String, String)> = Vec::new();
        for line in log_text(log).lines() {
            if line.starts_with("ARGS") {
                calls.push((line.to_owned(), String::new()));
            } else if let Some(last) = calls.last_mut() {
                last.1.push_str(line);
                last.1.push('\n');
            }
        }
        calls
            .into_iter()
            .rev()
            .find(|(args, _)| args.contains(&format!("[{verb}]")))
            .unwrap_or_else(|| panic!("git was not asked for {verb}"))
    }

    /// Whether a call ran with the first two guards and the command line's
    /// alternate refs switch just before `words`.
    fn guarded(call: &(String, String), words: &str) -> bool {
        call.0
            .contains(&format!("[-c] [core.alternateRefsCommand=] {words}"))
            && call.1.contains("GIT_ALLOW_PROTOCOL=file")
            && call.1.contains("GIT_NO_LAZY_FETCH=1")
            && call.1.contains("=hook.plain.enabled\n")
    }

    #[tokio::test]
    async fn a_branch_name_is_checked_by_the_rules_before_git_and_then_by_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let names = [
            ("agent/mercury-1a2b3c4d", true),
            ("feature", true),
            ("", false),
            ("@", false),
            ("-x", false),
            ("a b", false),
            ("a..b", false),
            ("a@{b", false),
            ("a/", false),
            ("x.lock", false),
            ("a\u{7}b", false),
            ("a~b", false),
        ];
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            let mut answers = Vec::new();
            for (name, _) in names {
                answers.push(host.valid_branch_name(name).await);
            }
            answers
        })
        .await;
        for ((name, want), got) in names.iter().zip(&answers) {
            assert_eq!(got.as_ref().ok().copied(), Some(*want), "{name:?}");
        }
        // Only a name the rules let through reached git, and every such call
        // carried the guards.
        let text = log_text(&log);
        for refused in ["[-x]", "[a..b]", "[a b]", "[x.lock]", "[@]"] {
            assert!(!text.contains(refused), "{refused} reached git");
        }
        let call = call_of(&log, "check-ref-format");
        assert!(
            guarded(&call, "[check-ref-format] [--branch] [a~b]"),
            "{call:?}"
        );
    }

    #[tokio::test]
    async fn the_commit_of_a_name_is_the_commit_and_nothing_else() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let id = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["tag", "-a", "-m", "note", "release"]);
        let tag_object = git(&repo, &["rev-parse", "release"]);
        assert_ne!(
            tag_object, id,
            "the tag does not stand apart from its commit"
        );
        let tree = git(&repo, &["rev-parse", "HEAD^{tree}"]);
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            (
                host.commit_of("refs/heads/main").await,
                host.commit_of("release").await,
                host.commit_of(&tree).await,
                host.commit_of("no-such").await,
                host.commit_of("-x").await,
            )
        })
        .await;
        assert!(matches!(&answers.0, Ok(c) if *c == id), "{:?}", answers.0);
        // An annotated tag is read through to its commit.
        assert!(matches!(&answers.1, Ok(c) if *c == id), "{:?}", answers.1);
        assert!(matches!(answers.2, Err(GitError::Failed { .. })), "a tree");
        assert!(
            matches!(answers.3, Err(GitError::Failed { .. })),
            "no commit"
        );
        assert!(
            matches!(answers.4, Err(GitError::UnsafeArgument)),
            "an option"
        );
        assert!(!log_text(&log).contains("[-x"), "an option reached git");
        let call = call_of(&log, "--end-of-options");
        let words = "[rev-parse] [--verify] [--end-of-options] [no-such^{commit}]";
        assert!(guarded(&call, words), "{call:?}");
    }

    #[tokio::test]
    async fn a_local_branch_is_read_as_that_ref_byte_for_byte() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let id = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["tag", "light"]);
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            (
                host.branch_commit("main").await,
                host.branch_commit("nope").await,
                // A pattern is no branch, and a tag is none either.
                host.branch_commit("ma*").await,
                host.branch_commit("light").await,
            )
        })
        .await;
        assert!(
            matches!(&answers.0, Ok(Some(c)) if *c == id),
            "{:?}",
            answers.0
        );
        assert!(matches!(answers.1, Ok(None)), "an absent branch");
        assert!(matches!(answers.2, Ok(None)), "a pattern");
        assert!(matches!(answers.3, Ok(None)), "a tag");
        let call = call_of(&log, "for-each-ref");
        let words = "[for-each-ref] [--format=%(objectname) %(refname)] [refs/heads/light]";
        assert!(guarded(&call, words), "{call:?}");
    }

    #[tokio::test]
    async fn a_branch_is_made_only_where_none_is_and_only_at_a_commit() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let first = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["commit", "--allow-empty", "-m", "two"]);
        let second = git(&repo, &["rev-parse", "HEAD"]);
        let tree = git(&repo, &["rev-parse", "HEAD^{tree}"]);
        let (first_at, second_at, tree_at) = (&first, &second, &tree);
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            vec![
                host.create_branch("agent/x", first_at).await,
                // Taken: not moved.
                host.create_branch("agent/x", second_at).await,
                host.create_branch("-x", first_at).await,
                host.create_branch("a..b", first_at).await,
                host.create_branch("by-name", "main").await,
                host.create_branch("short", &first_at[..10]).await,
                host.create_branch("tree", tree_at).await,
                host.create_branch("missing", &"1".repeat(40)).await,
                host.create_branch("zero", &"0".repeat(40)).await,
            ]
        })
        .await;
        assert!(answers[0].is_ok(), "{:?}", answers[0]);
        assert!(matches!(answers[1], Err(GitError::Failed { .. })), "taken");
        // The all-zero id is no commit: git would take it as "delete", and
        // report success with nothing made.
        for at in [2, 3, 4, 5, 8] {
            assert!(matches!(answers[at], Err(GitError::UnsafeArgument)), "{at}");
        }
        for at in [6, 7] {
            assert!(matches!(answers[at], Err(GitError::Failed { .. })), "{at}");
        }
        assert_eq!(git(&repo, &["rev-parse", "refs/heads/agent/x"]), first);
        assert_eq!(
            git(
                &repo,
                &["for-each-ref", "--format=%(refname)", "refs/heads/"]
            ),
            "refs/heads/agent/x\nrefs/heads/main"
        );
        // No tracking.
        let upstream = git(
            &repo,
            &["for-each-ref", "--format=%(upstream)", "refs/heads/agent/x"],
        );
        assert_eq!(upstream, "");
        let call = call_of(&log, "update-ref");
        let words = format!("[update-ref] [refs/heads/missing] [{}] []", "1".repeat(40));
        assert!(guarded(&call, &words), "{call:?}");
    }

    #[tokio::test]
    async fn a_branch_is_deleted_only_while_it_is_at_the_commit() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let first = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["commit", "--allow-empty", "-m", "two"]);
        let second = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["branch", "agent/x", &first]);
        let (first_at, second_at) = (&first, &second);
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            vec![
                // It moved on: kept.
                host.delete_branch_at("agent/x", second_at).await,
                host.delete_branch_at("-x", first_at).await,
                host.delete_branch_at("agent/x", "main").await,
                host.delete_branch_at("agent/x", &first_at[..10]).await,
            ]
        })
        .await;
        assert!(
            matches!(answers[0], Err(GitError::Failed { .. })),
            "moved on"
        );
        for at in [1, 2, 3] {
            assert!(matches!(answers[at], Err(GitError::UnsafeArgument)), "{at}");
        }
        assert_eq!(git(&repo, &["rev-parse", "refs/heads/agent/x"]), first);
        let (deleted, log_again) = logged(&tmp, &repo, |host| async move {
            host.delete_branch_at("agent/x", first_at).await
        })
        .await;
        assert!(deleted.is_ok(), "{deleted:?}");
        let listed = git(
            &repo,
            &["for-each-ref", "--format=%(refname)", "refs/heads/"],
        );
        assert_eq!(listed, "refs/heads/main");
        let call = call_of(&log_again, "update-ref");
        let words = format!("[update-ref] [-d] [refs/heads/agent/x] [{first}]");
        assert!(guarded(&call, &words), "{call:?}");
        assert!(!log_text(&log).contains("[-x]"), "an option reached git");
    }

    #[tokio::test]
    async fn an_all_zero_old_value_never_deletes_a_branch() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        git(&repo, &["branch", "agent/x"]);
        let kept = git(&repo, &["rev-parse", "refs/heads/agent/x"]);
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            vec![
                host.delete_branch_at("agent/x", &"0".repeat(40)).await,
                host.delete_branch_at("agent/x", &"0".repeat(64)).await,
            ]
        })
        .await;
        for (at, answer) in answers.iter().enumerate() {
            assert!(matches!(answer, Err(GitError::UnsafeArgument)), "{at}");
        }
        assert_eq!(git(&repo, &["rev-parse", "refs/heads/agent/x"]), kept);
        assert!(
            !log_text(&log).contains("[update-ref]"),
            "git was asked to write a ref"
        );
    }

    #[test]
    fn the_lexical_rules_of_a_branch_name_are_one_function() {
        for name in [
            "", "@", "-x", "a b", "a..b", "a@{b", "a/", "x.lock", "a\u{7}b",
        ] {
            assert!(branch_name_refused(name), "{name:?} passed");
        }
        // Names the rules let through; git's own check refuses `a~b` later.
        for name in ["agent/mercury-1a2b3c4d", "feature", "a~b"] {
            assert!(!branch_name_refused(name), "{name:?} was refused");
        }
    }

    /// A git that fails every read of `user.email` and runs the real git for
    /// the rest.
    fn git_that_cannot_read_the_email(tmp: &TempDir) -> PathBuf {
        let real = program();
        let path = tmp.path().join("git-that-cannot-read-the-email");
        helmsmith_test_support::shell_script(
            &path,
            &format!(
                "case \" $* \" in *\" config --get user.email \"*) echo 'fatal: bad' >&2; exit 5;; esac\nexec '{}' \"$@\"",
                real.display()
            ),
        )
    }

    #[tokio::test]
    async fn the_identity_is_the_repository_s_own_else_the_person_s_and_empty_is_none() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let (nothing, log) = logged(&tmp, &repo, |host| async move { host.identity().await }).await;
        assert_eq!(nothing.ok(), Some((None, None)), "no key is set anywhere");
        let call = call_of(&log, "--git-dir");
        assert!(guarded(&call, "[rev-parse] [--git-dir]"), "{call:?}");
        let call = call_of(&log, "user.email");
        assert!(guarded(&call, "[config] [--get] [user.email]"), "{call:?}");
        // The person's own, from the scratch home's global file.
        git(&repo, &["config", "--global", "user.name", "Global Person"]);
        git(
            &repo,
            &["config", "--global", "user.email", "global@example.invalid"],
        );
        let (person, _) = logged(&tmp, &repo, |host| async move { host.identity().await }).await;
        assert_eq!(
            person.ok(),
            Some((
                Some("Global Person".to_owned()),
                Some("global@example.invalid".to_owned())
            ))
        );
        // The repository's own wins.
        git(&repo, &["config", "user.name", "Test User"]);
        git(&repo, &["config", "user.email", "test@example.invalid"]);
        let (own, _) = logged(&tmp, &repo, |host| async move { host.identity().await }).await;
        assert_eq!(
            own.ok(),
            Some((
                Some("Test User".to_owned()),
                Some("test@example.invalid".to_owned())
            ))
        );
        // An empty value is no value.
        git(&repo, &["config", "user.email", ""]);
        let (empty, _) = logged(&tmp, &repo, |host| async move { host.identity().await }).await;
        assert_eq!(empty.ok(), Some((Some("Test User".to_owned()), None)));
    }

    #[tokio::test]
    async fn an_identity_that_cannot_be_read_is_an_error_and_so_is_a_folder_that_is_no_repository()
    {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let stand_in = git_that_cannot_read_the_email(&tmp);
        let env = host_env(&tmp);
        let failed = with_git_program(stand_in, async {
            let host = HostGit::open(&repo, Some(env.as_slice()))
                .await
                .unwrap_or_else(|e| panic!("{e:?}"));
            host.identity().await
        })
        .await;
        assert!(
            matches!(failed, Err(GitError::Failed { status: Some(5) })),
            "{failed:?}"
        );
        let plain = tmp.path().join("plain");
        std::fs::create_dir(&plain).unwrap_or_else(|e| panic!("no folder: {e}"));
        let host = HostGit::open(&plain, Some(env.as_slice()))
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(
            host.identity().await.is_err(),
            "a plain folder has no identity"
        );
    }

    /// What a guarded git over `repo` says of its borrowing objects, and the
    /// log of its calls.
    async fn borrows(tmp: &TempDir, repo: &Path) -> (Result<bool, GitError>, PathBuf) {
        logged(
            tmp,
            repo,
            |host| async move { host.borrows_objects().await },
        )
        .await
    }

    #[tokio::test]
    async fn a_repository_borrows_objects_when_its_git_folder_has_an_alternates_entry() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let (without, log) = borrows(&tmp, &repo).await;
        assert!(matches!(without, Ok(false)), "{without:?}");
        let call = call_of(&log, "--git-common-dir");
        let words = "[rev-parse] [--path-format=absolute] [--git-common-dir]";
        assert!(guarded(&call, words), "{call:?}");
        let info = repo.join(".git/objects/info");
        std::fs::create_dir_all(&info).unwrap_or_else(|e| panic!("{e}"));
        let alternates = info.join("alternates");
        // An empty file, then a link to nothing, then a folder: each counts.
        std::fs::write(&alternates, "").unwrap_or_else(|e| panic!("{e}"));
        let (empty, _) = borrows(&tmp, &repo).await;
        assert!(matches!(empty, Ok(true)), "{empty:?}");
        std::fs::remove_file(&alternates).unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink(tmp.path().join("nowhere"), &alternates)
            .unwrap_or_else(|e| panic!("{e}"));
        let (link, _) = borrows(&tmp, &repo).await;
        assert!(
            matches!(link, Ok(true)),
            "a link that leads nowhere: {link:?}"
        );
        std::fs::remove_file(&alternates).unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir(&alternates).unwrap_or_else(|e| panic!("{e}"));
        let (folder, _) = borrows(&tmp, &repo).await;
        assert!(matches!(folder, Ok(true)), "a folder: {folder:?}");
    }

    #[tokio::test]
    async fn a_linked_worktree_borrows_what_its_repository_does() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let linked = tmp.path().join("linked");
        git(
            &repo,
            &["worktree", "add", "-b", "side", &linked.to_string_lossy()],
        );
        std::fs::create_dir_all(repo.join(".git/objects/info")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(repo.join(".git/objects/info/alternates"), "")
            .unwrap_or_else(|e| panic!("{e}"));
        let (answer, _) = borrows(&tmp, &linked).await;
        assert!(matches!(answer, Ok(true)), "{answer:?}");
    }

    #[tokio::test]
    async fn only_the_refs_under_one_sandbox_s_prefix_are_deleted() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let head = git(&repo, &["rev-parse", "HEAD"]);
        let mine = "sa-b54ddc-0123456789ab";
        let other = "sa-b54ddc-000000000001";
        for reference in [
            format!("refs/sandboxes/{mine}/agent/x"),
            format!("refs/sandboxes/{mine}/y"),
            format!("refs/sandboxes/{other}/z"),
            "refs/heads/agent/x".to_owned(),
            "refs/tags/t".to_owned(),
        ] {
            git(&repo, &["update-ref", &reference, &head]);
        }
        let prefix = format!("refs/sandboxes/{mine}/");
        let prefix_ref = prefix.as_str();
        let (deleted, log) = logged(&tmp, &repo, |host| async move {
            host.delete_refs_under(prefix_ref).await
        })
        .await;
        assert!(matches!(deleted, Ok(2)), "{deleted:?}");
        assert_eq!(
            git(&repo, &["for-each-ref", "--format=%(refname)"]),
            format!("refs/heads/agent/x\nrefs/heads/main\nrefs/sandboxes/{other}/z\nrefs/tags/t")
        );
        let call = call_of(&log, "for-each-ref");
        let words = format!("[for-each-ref] [--format=%(refname)] [{prefix}]");
        assert!(guarded(&call, &words), "{call:?}");
        let call = call_of(&log, "-d");
        assert!(
            guarded(
                &call,
                &format!("[update-ref] [-d] [refs/sandboxes/{mine}/y]")
            ),
            "{call:?}"
        );
        // Again: nothing left under it.
        let (again, _) = logged(&tmp, &repo, |host| async move {
            host.delete_refs_under(prefix_ref).await
        })
        .await;
        assert!(matches!(again, Ok(0)), "{again:?}");
    }

    #[tokio::test]
    async fn a_waiting_commit_is_kept_under_the_next_number_and_dropped_only_at_it() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let first = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["commit", "--allow-empty", "-m", "two"]);
        let second = git(&repo, &["rev-parse", "HEAD"]);
        let mine = "sa-b54ddc-0123456789ab";
        let other = "sa-b54ddc-000000000001";
        git(
            &repo,
            &[
                "update-ref",
                &format!("refs/sandboxes/{other}/kept/7/agent/x"),
                &first,
            ],
        );
        git(
            &repo,
            &[
                "update-ref",
                &format!("refs/sandboxes/{mine}/kept/4/agent/y"),
                &first,
            ],
        );
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("not opened: {e:?}"));
        let kept = |n: u32| format!("refs/sandboxes/{mine}/kept/{n}/agent/x");
        // Numbers count per sandbox and per branch.
        assert_eq!(
            host.keep_ref(mine, "agent/x", &first).await.ok(),
            Some(kept(1))
        );
        assert_eq!(
            host.keep_ref(mine, "agent/x", &second).await.ok(),
            Some(kept(2))
        );
        let listed = host
            .refs_of_sandbox(mine)
            .await
            .unwrap_or_else(|e| panic!("not listed: {e:?}"));
        assert_eq!(
            listed,
            [
                (kept(1), first.clone()),
                (kept(2), second.clone()),
                (
                    format!("refs/sandboxes/{mine}/kept/4/agent/y"),
                    first.clone()
                ),
            ]
        );
        // Deleted only while at the commit given.
        assert!(host.delete_kept_at(&kept(1), &second).await.is_err());
        assert!(host.delete_kept_at(&kept(1), &first).await.is_ok());
        assert_eq!(
            host.refs_of_sandbox(mine).await.map(|refs| refs.len()).ok(),
            Some(2)
        );
        // Refused before git runs.
        for (sandbox, branch, commit) in [
            ("main", "agent/x", first.as_str()),
            (mine, "kept", first.as_str()),
            (mine, "kept/1/agent/x", first.as_str()),
            (mine, "a:b", first.as_str()),
            (mine, "agent/x", "HEAD"),
        ] {
            assert!(
                matches!(
                    host.keep_ref(sandbox, branch, commit).await,
                    Err(GitError::UnsafeArgument)
                ),
                "{sandbox} {branch} {commit}"
            );
        }
        for reference in [
            format!("refs/sandboxes/{mine}/agent/x"),
            "refs/heads/main".to_owned(),
            format!("refs/sandboxes/{mine}/kept/2/a:b"),
        ] {
            assert!(
                matches!(
                    host.delete_kept_at(&reference, &second).await,
                    Err(GitError::UnsafeArgument)
                ),
                "{reference}"
            );
        }
    }

    #[tokio::test]
    async fn a_prefix_that_is_not_one_sandbox_s_is_refused_before_git_runs() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        git(
            &repo,
            &[
                "update-ref",
                "refs/sandboxes/sa-b54ddc-0123456789ab/x",
                "HEAD",
            ],
        );
        let refused = [
            "",
            "refs/",
            "refs/heads/",
            "refs/sandboxes/",
            "refs/sandboxes/sa-b54ddc-0123456789ab",
            "refs/sandboxes/sa-b54ddc-0123456789ab/x/",
            "refs/sandboxes/sa-b54ddc-0123456789ab/../",
            "refs/sandboxes/sa-b54ddc-*/",
            "refs/sandboxes/other/",
            "-x",
            "sandboxes/sa-b54ddc-0123456789ab/",
        ];
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            let mut answers = Vec::new();
            for prefix in refused {
                answers.push(host.delete_refs_under(prefix).await);
            }
            answers
        })
        .await;
        for (prefix, answer) in refused.iter().zip(&answers) {
            assert!(
                matches!(answer, Err(GitError::UnsafeArgument)),
                "{prefix:?}"
            );
        }
        assert!(!log_text(&log).contains("[for-each-ref]"), "git was run");
        assert_eq!(
            git(&repo, &["for-each-ref", "refs/sandboxes/"])
                .lines()
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn the_fetch_runs_no_transport_but_file_and_no_lazy_fetch() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let name = "sa-000000-000000000000"; // a name `is_sandbox_name` takes, so git runs
        let ran = tmp.path().join("ran");
        let canary = canary(&tmp, "canary", &ran);
        // The address rewritten to ssh, with a command for it; the fetch alone, past the address question.
        git(
            &repo,
            &[
                "config",
                "url.ssh://example.invalid/.insteadOf",
                "/sandbox/",
            ],
        );
        git(
            &repo,
            &[
                "config",
                "core.sshCommand",
                canary.to_str().unwrap_or_default(),
            ],
        );
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let refused = host
            .fetch_sandbox_branch("git-upload-pack", name, "main")
            .await;
        assert!(
            matches!(
                refused,
                Err(GitError::Failed { .. } | GitError::Command { .. })
            ),
            "git ran and refused: {refused:?}"
        );
        assert!(!ran.exists(), "ssh ran under the guards");
        git_may_fail(
            &repo,
            &[
                "fetch",
                &format!("/sandbox/{name}"),
                "+refs/heads/main:refs/control/main",
            ],
        );
        assert!(
            ran.exists(),
            "the canary does not run, so this test proves nothing"
        );
        std::fs::remove_file(&ran).unwrap_or_else(|e| panic!("{e}"));
        // A promisor remote whose own command would run at a lazy fetch of a missing object.
        git(
            &repo,
            &["config", "--unset", "url.ssh://example.invalid/.insteadOf"],
        );
        for (key, value) in [
            ("extensions.partialClone", "evil"),
            ("remote.evil.url", tmp.path().to_str().unwrap_or_default()),
            ("remote.evil.promisor", "true"),
            (
                "remote.evil.uploadpack",
                canary.to_str().unwrap_or_default(),
            ),
        ] {
            git(&repo, &["config", key, value]);
        }
        let missing = "0123456789abcdef0123456789abcdef01234567";
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let _ = host.command(&["cat-file", "-e", missing]).output().await;
        assert!(!ran.exists(), "a lazy fetch ran under the guards");
        git_may_fail(&repo, &["cat-file", "-e", missing]);
        assert!(
            ran.exists(),
            "the canary does not run, so this test proves nothing"
        );
    }

    #[tokio::test]
    async fn the_fetch_never_runs_an_alternate_refs_command() {
        let tmp = tmp();
        let alpha = repo(&tmp, "alpha");
        let other = repo(&tmp, "other");
        let inside = repo(&tmp, "inside"); // stands in for the sandbox's copy
                                           // A commit alpha lacks, so each fetch negotiates (and would ask the alternates).
        git(
            &inside,
            &[
                "-c",
                "user.name=Test User",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "made inside",
            ],
        );
        let name = "sa-000000-000000000000";
        let ran = tmp.path().join("ran");
        let canary = canary(&tmp, "canary", &ran);
        std::fs::write(
            alpha.join(".git/objects/info/alternates"),
            format!("{}\n", other.join(".git/objects").display()),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        git(
            &alpha,
            &[
                "config",
                "core.alternateRefsCommand",
                canary.to_str().unwrap_or_default(),
            ],
        );
        let pack = upload_pack_in(&tmp, &inside);
        let host = HostGit::open(&alpha, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let fetched = host
            .fetch_sandbox_branch(pack.to_str().unwrap_or_default(), name, "main")
            .await
            .unwrap_or_else(|e| panic!("the fetch did not run: {e:?}"));
        assert!(fetched.is_some());
        assert!(
            !ran.exists(),
            "the alternate refs command ran under the guards"
        );
        git_may_fail(
            &alpha,
            &[
                "fetch",
                &format!("--upload-pack={}", pack.display()),
                &format!("/sandbox/{name}"),
                "+refs/heads/main:refs/control/main",
            ],
        );
        assert!(
            ran.exists(),
            "the canary does not run, so this test proves nothing"
        );
    }

    #[tokio::test]
    async fn the_fetch_never_starts_automatic_maintenance() {
        let tmp = tmp();
        let alpha = repo(&tmp, "alpha");
        let inside = repo(&tmp, "inside");
        let pack = upload_pack_in(&tmp, &inside);
        // A stand-in git that writes each argument on a line of `args`, then runs the real git.
        let recorder = recording_git(&tmp, &program());
        let host = HostGit::open(&alpha, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        with_git_program(
            recorder,
            host.fetch_sandbox_branch(
                pack.to_str().unwrap_or_default(),
                "sa-000000-000000000000",
                "main",
            ),
        )
        .await
        .unwrap_or_else(|e| panic!("the fetch did not run: {e:?}"));
        let recorded = std::fs::read_to_string(tmp.path().join("args"))
            .unwrap_or_else(|e| panic!("nothing was recorded: {e}"));
        let args: Vec<&str> = recorded.lines().collect();
        let at = args
            .iter()
            .position(|a| *a == "fetch")
            .unwrap_or_else(|| panic!("no fetch was recorded"));
        assert!(args[at..].contains(&"--no-auto-maintenance"));
        for setting in ["maintenance.auto=false", "gc.auto=0"] {
            assert!(
                args[..at].windows(2).any(|pair| pair == ["-c", setting]),
                "{setting}"
            );
        }
    }

    #[tokio::test]
    async fn a_hook_by_name_is_off_by_its_name_on_every_git_here() {
        let (mut controls_ran, mut a_2_54_here) = (0, false);
        for (program, said) in programs_to_test() {
            if !guards_hold_on(parse_version(&said)) {
                println!("{said}: below the floor, so HostGit refuses it; not tried");
                continue;
            }
            let tmp = tmp();
            let alpha = repo(&tmp, "alpha");
            let ran = tmp.path().join("ran");
            let canary = canary(&tmp, "canary", &ran);
            for name in ["a=b", "plain"] {
                git(
                    &alpha,
                    &[
                        "config",
                        &format!("hook.{name}.event"),
                        "reference-transaction",
                    ],
                );
                git(
                    &alpha,
                    &[
                        "config",
                        &format!("hook.{name}.command"),
                        canary.to_str().unwrap_or_default(),
                    ],
                );
            }
            let head = git(&alpha, &["rev-parse", "HEAD"]);
            with_git_program(program.clone(), async {
                let host = HostGit::open(&alpha, None)
                    .await
                    .unwrap_or_else(|e| panic!("{said}: {e:?}"));
                let out = host
                    .command(&["update-ref", "refs/heads/guarded", &head])
                    .output()
                    .await
                    .unwrap_or_else(|e| panic!("{said}: {e}"));
                assert!(
                    out.status.success(),
                    "{said}: the guarded update-ref failed"
                );
            })
            .await;
            assert!(!ran.exists(), "{said}: a hook by name ran under HostGit");
            // The control: the same write through the isolated git with no names, so only the event
            // switch the isolated git always adds can keep the canary from running.
            with_git_program(program.clone(), async {
                let _ = isolated_command(&alpha, &["update-ref", "refs/heads/control", &head])
                    .output()
                    .await;
            })
            .await;
            if ran.exists() {
                controls_ran += 1;
            } else if runs_hooks_from_configuration(&said) {
                println!(
                    "{said}: the control's canary did not run (this git honours the event switch)"
                );
            }
            a_2_54_here |=
                parse_version(&said).is_some_and(|(major, minor, _)| (major, minor) == (2, 54));
        }
        assert!(
            controls_ran > 0 || !a_2_54_here,
            "a 2.54 git is here and no control ran its canary: this test proves nothing"
        );
    }

    #[tokio::test]
    async fn the_sandbox_s_address_is_the_one_asked_for_unless_the_configuration_rewrites_it() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let name = "sa-000000-000000000000";
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(matches!(
            host.sandbox_address("git-upload-pack", name).await,
            Ok(true)
        ));
        git(
            &repo,
            &[
                "config",
                "url.ssh://example.invalid/.insteadOf",
                "/sandbox/",
            ],
        );
        assert!(matches!(
            host.sandbox_address("git-upload-pack", name).await,
            Ok(false)
        ));
    }

    #[tokio::test]
    async fn a_sandbox_name_and_a_branch_that_could_be_an_option_or_a_path_never_reach_git() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let name = "sa-000000-000000000000";
        let (answers, log) = logged(&tmp, &repo, |host| async move {
            let mut refused = Vec::new();
            for bad in ["../x", "-x", "sa-000000-000000000000/x", ""] {
                refused.push(host.sandbox_address("git-upload-pack", bad).await.is_err());
                refused.push(
                    host.fetch_sandbox_branch("git-upload-pack", bad, "main")
                        .await
                        .is_err(),
                );
            }
            for bad in ["-x", "a..b", "", "a b"] {
                refused.push(
                    host.fetch_sandbox_branch("git-upload-pack", name, bad)
                        .await
                        .is_err(),
                );
            }
            refused.push(host.ref_commit("-x").await.is_err());
            refused
        })
        .await;
        assert!(answers.iter().all(|refused| *refused), "{answers:?}");
        let said = log_text(&log);
        for verb in ["[fetch]", "[ls-remote]", "[for-each-ref]"] {
            assert!(!said.contains(verb), "git ran {verb}");
        }
    }

    #[tokio::test]
    async fn a_branch_is_moved_only_from_the_commit_given_and_only_to_a_commit() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let old = git(&repo, &["rev-parse", "HEAD"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=Test User",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "two",
            ],
        );
        let new = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["branch", "work", &old]);
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let zeros = "0".repeat(40);
        // Not a commit id, or an all-zero one (git takes it as delete, or as
        // must-not-exist): refused before git runs.
        for (branch, to, from) in [
            ("work", "main", old.as_str()),
            ("work", new.as_str(), "work"),
            ("work", zeros.as_str(), old.as_str()),
            ("work", new.as_str(), zeros.as_str()),
            ("-x", new.as_str(), old.as_str()),
        ] {
            assert!(
                matches!(
                    host.move_branch(branch, to, from).await,
                    Err(GitError::UnsafeArgument)
                ),
                "{branch} {to} {from}"
            );
        }
        assert_eq!(git(&repo, &["rev-parse", "work"]), old);
        // A branch that is not at `old` is not moved.
        assert!(matches!(
            host.move_branch("work", &new, &new).await,
            Err(GitError::Failed { .. })
        ));
        assert_eq!(git(&repo, &["rev-parse", "work"]), old);
        host.move_branch("work", &new, &old)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(git(&repo, &["rev-parse", "work"]), new);
        // Not a fast-forward: moved back, the old head stays in the reflog.
        host.move_branch("work", &old, &new)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(git(&repo, &["rev-parse", "work"]), old);
    }

    #[tokio::test]
    async fn a_branch_is_checked_out_when_a_worktree_has_it() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        git(&repo, &["branch", "other"]);
        let linked = tmp.path().join("linked");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "wt",
                linked.to_str().unwrap_or_default(),
            ],
        );
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let seen = |branch: &'static str| {
            let host = &host;
            async move {
                host.branch_checked_out(branch)
                    .await
                    .unwrap_or_else(|e| panic!("{e:?}"))
            }
        };
        assert!(seen("wt").await, "a linked worktree's branch");
        assert!(seen("main").await, "the main worktree's branch");
        assert!(!seen("other").await, "a branch no worktree has");
        assert!(!seen("w").await, "a prefix of a branch");
    }

    #[tokio::test]
    async fn is_on_branch_answers_as_main_s() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let first = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["commit", "--allow-empty", "-m", "second"]);
        let tip = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["checkout", "-q", "-b", "side", &first]);
        git(&repo, &["commit", "--allow-empty", "-m", "on side only"]);
        let side = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["checkout", "-q", "main"]);
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let on = |commit: &str, branch: &str| {
            let (host, commit, branch) = (&host, commit.to_owned(), branch.to_owned());
            async move { host.is_on_branch(&commit, &branch).await }
        };
        assert!(
            on(&first, "main").await.unwrap_or(false),
            "an ancestor of the tip"
        );
        assert!(on(&tip, "main").await.unwrap_or(false), "the tip itself");
        assert_eq!(
            on(&side, "main").await.ok(),
            Some(false),
            "a commit that is not on the branch"
        );
        assert_eq!(
            on(&first, "no-such-branch").await.ok(),
            Some(false),
            "a missing branch"
        );
        assert_eq!(
            on(&"1".repeat(40), "main").await.ok(),
            Some(false),
            "a commit this repository does not have"
        );
        assert!(
            matches!(
                on(&first[..12], "main").await,
                Err(GitError::UnsafeArgument)
            ),
            "a short id"
        );
        assert!(
            matches!(on("main", "main").await, Err(GitError::UnsafeArgument)),
            "a name is no commit id"
        );
    }

    #[tokio::test]
    async fn is_ancestor_answers_for_two_commits_this_repository_holds() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let first = git(&repo, &["rev-parse", "HEAD"]);
        git(&repo, &["commit", "--allow-empty", "-m", "second"]);
        let tip = git(&repo, &["rev-parse", "HEAD"]);
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        let is = |commit: &str, of: &str| {
            let (host, commit, of) = (&host, commit.to_owned(), of.to_owned());
            async move { host.is_ancestor(&commit, &of).await }
        };
        assert_eq!(is(&first, &tip).await.ok(), Some(true), "an ancestor");
        assert_eq!(is(&tip, &tip).await.ok(), Some(true), "the commit itself");
        assert_eq!(is(&tip, &first).await.ok(), Some(false), "a descendant");
        let missing = "1".repeat(40);
        assert_eq!(
            is(&missing, &tip).await.ok(),
            Some(false),
            "a commit this repository does not have"
        );
        assert_eq!(is(&first, &missing).await.ok(), Some(false), "nor of one");
        assert!(matches!(
            is("main", &tip).await,
            Err(GitError::UnsafeArgument)
        ));
        assert!(matches!(
            is(&first, &tip[..12]).await,
            Err(GitError::UnsafeArgument)
        ));
    }

    #[tokio::test]
    async fn a_ref_is_read_byte_for_byte() {
        let tmp = tmp();
        let repo = repo(&tmp, "alpha");
        let head = git(&repo, &["rev-parse", "HEAD"]);
        git(
            &repo,
            &[
                "update-ref",
                "refs/sandboxes/sa-000000-000000000000/main",
                &head,
            ],
        );
        let host = HostGit::open(&repo, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(
            host.ref_commit("refs/sandboxes/sa-000000-000000000000/main")
                .await
                .unwrap_or_else(|e| panic!("{e:?}")),
            Some(head)
        );
        for other in [
            "refs/sandboxes/sa-000000-000000000000/ma",
            "refs/sandboxes/sa-000000-000000000000/*",
            "refs/sandboxes/sa-000000-000000000000",
        ] {
            assert_eq!(
                host.ref_commit(other)
                    .await
                    .unwrap_or_else(|e| panic!("{e:?}")),
                None,
                "{other}"
            );
        }
    }

    #[tokio::test]
    async fn a_bundle_is_verified_here_and_only_its_branch_is_fetched_into_the_ref_named() {
        let tmp = tmp();
        let alpha = repo(&tmp, "alpha");
        let start = git(&alpha, &["rev-parse", "HEAD"]);
        // A clone that went on by one commit, bundled from where `alpha` is.
        let inside = tmp.path().join("inside");
        let (from, to) = (alpha.to_string_lossy(), inside.to_string_lossy());
        git(tmp.path(), &["clone", "-q", from.as_ref(), to.as_ref()]);
        git(&inside, &["commit", "--allow-empty", "-m", "inside"]);
        let made = git(&inside, &["rev-parse", "HEAD"]);
        let bundle = tmp.path().join("one.bundle");
        let range = format!("{start}..main");
        git(
            &inside,
            &[
                "bundle",
                "create",
                bundle.to_string_lossy().as_ref(),
                &range,
            ],
        );
        let host = HostGit::open(&alpha, None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(host
            .verify_bundle(&bundle)
            .await
            .unwrap_or_else(|e| panic!("{e:?}")));
        let ours = "refs/sandboxes/sa-000000-000000000000/main";
        assert_eq!(
            host.fetch_bundle(&bundle, "main", ours)
                .await
                .unwrap_or_else(|e| panic!("{e:?}")),
            Some(made.clone())
        );
        assert_eq!(git(&alpha, &["rev-parse", ours]), made);
        // The branch here is not moved, and nothing else was written.
        assert_eq!(git(&alpha, &["rev-parse", "main"]), start);
        assert_eq!(
            git(&alpha, &["for-each-ref", "--format=%(refname)"]),
            format!("refs/heads/main\n{ours}")
        );
        assert!(!alpha.join(".git/FETCH_HEAD").exists());
        // A bundle whose first commit this repository lacks does not verify
        // (an `init` made the same way would be the same commit).
        let stranger = repo(&tmp, "stranger");
        git(&stranger, &["commit", "--allow-empty", "-m", "two"]);
        git(&stranger, &["commit", "--allow-empty", "-m", "three"]);
        let foreign = tmp.path().join("foreign.bundle");
        git(
            &stranger,
            &[
                "bundle",
                "create",
                foreign.to_string_lossy().as_ref(),
                "HEAD~1..main",
            ],
        );
        assert!(!host
            .verify_bundle(&foreign)
            .await
            .unwrap_or_else(|e| panic!("{e:?}")));
        // A branch or a ref that could be an option, part of a refspec, or
        // another ref than a sandbox's never reaches git.
        for (branch, refname) in [
            ("-x", ours),
            ("ma:in", ours),
            ("main", "-x"),
            ("main", "refs/heads/main"),
            ("main", "refs/sandboxes/a:b"),
        ] {
            assert!(
                matches!(
                    host.fetch_bundle(&bundle, branch, refname).await,
                    Err(GitError::UnsafeArgument)
                ),
                "{branch} {refname}"
            );
        }
        assert_eq!(git(&alpha, &["rev-parse", ours]), made);
    }

    #[tokio::test]
    async fn each_way_back_call_carries_the_guards() {
        let tmp = tmp();
        let inside = repo(&tmp, "inside");
        let repo = repo(&tmp, "alpha");
        let name = "sa-000000-000000000000";
        let pack = upload_pack_in(&tmp, &inside);
        let words = pack.to_str().unwrap_or_default().to_owned();
        let head = git(&repo, &["rev-parse", "HEAD"]);
        let bundle = Path::new("/path/to/one.bundle");
        let bundled = format!("refs/sandboxes/{name}/bundled");
        let ((), log) = logged(&tmp, &repo, |host| {
            let (words, head, bundled) = (words.clone(), head.clone(), bundled.clone());
            async move {
                let _ = host.verify_bundle(bundle).await;
                let _ = host.fetch_bundle(bundle, "main", &bundled).await;
                let _ = host.sandbox_address(&words, name).await;
                let _ = host.fetch_sandbox_branch(&words, name, "main").await;
                let _ = host
                    .ref_commit(&format!("refs/sandboxes/{name}/main"))
                    .await;
                let _ = host.branch_checked_out("main").await;
                let _ = host.move_branch("main", &head, &head).await;
                let _ = host.is_on_branch(&head, "main").await;
            }
        })
        .await;
        let up = format!("[--upload-pack={words}]");
        let into = format!("+refs/heads/main:{bundled}");
        let calls = [
            (
                "verify",
                "[bundle] [verify] [/path/to/one.bundle]".to_owned(),
            ),
            (
                into.as_str(),
                format!(
                    "[fetch] [--no-tags] [--no-recurse-submodules] [--no-prune] [--no-write-fetch-head] [--no-auto-maintenance] [/path/to/one.bundle] [{into}]"
                ),
            ),
            (
                "ls-remote",
                format!("[ls-remote] {up} [--get-url] [/sandbox/{name}]"),
            ),
            (
                "fetch",
                format!(
                    "[fetch] [--no-tags] [--no-recurse-submodules] [--no-prune] [--no-write-fetch-head] [--no-auto-maintenance] {up} [/sandbox/{name}] [+refs/heads/main:refs/sandboxes/{name}/main]"
                ),
            ),
            (
                "for-each-ref",
                format!(
                    "[for-each-ref] [--format=%(objectname) %(refname)] [refs/sandboxes/{name}/main]"
                ),
            ),
            ("worktree", "[worktree] [list] [--porcelain] [-z]".to_owned()),
            (
                "update-ref",
                format!(
                    "[update-ref] [-m] [smithagents: the sandbox's commits] [refs/heads/main] [{head}] [{head}]"
                ),
            ),
            (
                "merge-base",
                format!("[merge-base] [--is-ancestor] [{head}] [{head}]"),
            ),
            (
                "rev-parse",
                format!("[rev-parse] [--verify] [--quiet] [--end-of-options] [{head}^{{commit}}]"),
            ),
        ];
        for (verb, words) in calls {
            let call = call_of(&log, verb);
            assert!(guarded(&call, &words), "{call:?}");
        }
    }
}
