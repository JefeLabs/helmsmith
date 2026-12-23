use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::Component;

use helmsmith_protocol::agent_files::{ChangeStatus, ChangedFile};

use super::worktree::{GITDIR_MAX, HOOK_KEYS, HOOK_KEYS_PATTERN};
use super::*;

/// How the panels' git treats a copy: `Trusted` as the panels read a copy today, git finding
/// its folders from the copy; `Guarded` trusts nothing in the copy or its git folders that
/// an agent can write, for a copy a sandboxed or container agent may have worked in.
///
/// A guarded call:
/// - takes the copy's git folders from the daemon's record ([`CopyRecord`]), never from the
///   copy's `.git` file or its entry's `commondir`, which the agent can rewrite: its entry
///   in the repository's git folder, the repository's common git folder (found from the
///   repository's registered folder) and the copy's folder ([`GitFolders`]);
/// - fetches nothing: no lazy fetch of a missing object, and no transport allowed, so no
///   remote named in a configuration runs a command;
/// - reads no attributes of the copy (`.gitattributes` anywhere in it, in its index, and
///   `info/attributes`), so no filter, diff driver or text conversion is chosen: the
///   repository's empty tree is the only source of attributes (`--attr-source`), with no
///   attributes file of the person's (`core.attributesFile=/dev/null`) or of the system's
///   (`GIT_ATTR_NOSYSTEM`), and Git LFS's smudge skipped;
/// - never looks into a repository nested in the copy behind a gitlink (its own git folder is
///   the agent's): `--ignore-submodules=dirty` on both diffs, which still list the gitlink.
///
/// A guarded copy answers as git could not read it, and runs nothing more, when its row
/// names no entry, when its `.git` file does not name that entry (the panels would show what
/// the agent does not see), when the repository's configuration turns on
/// `extensions.worktreeConfig` (the entry's own configuration would then be read; a
/// repository using `git sparse-checkout` has it on), when a configuration of the repository's
/// holds an `includeIf` ([`has_conditional_includes`]), when the common folder's
/// `info/attributes` is there and not empty (`--attr-source` does not cover it), and when its
/// git refuses `--attr-source` (a git older than 2.40). A repository that is a partial clone
/// reads the same way whenever a diff needs an object it has not fetched, and so does a
/// folder inside a gitlink (Files answers it 409): git takes it for a repository of its own.
/// A guarded read never runs unguarded.
#[derive(Clone, PartialEq, Eq)]
pub enum ContentGit {
    Trusted,
    Guarded(CopyRecord),
}

impl fmt::Debug for ContentGit {
    /// The variant only: the record's paths are the person's own.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Trusted => "Trusted",
            Self::Guarded(_) => "Guarded",
        })
    }
}

/// What the daemon recorded of a copy, for a guarded read ([`ContentGit`]).
#[derive(Clone, PartialEq, Eq)]
pub struct CopyRecord {
    /// The folder the copy's repository is registered at; `None` when the store has no such
    /// repository.
    pub repository: Option<PathBuf>,
    /// The copy's entry under `<common git folder>/worktrees/`, as its row names it.
    pub entry: Option<String>,
    /// The copy's folder, as its row names it.
    pub work_tree: PathBuf,
}

/// Where git finds a copy's folders when the daemon gives them: its git folder (the copy's
/// entry in the repository's git folder), the repository's common git folder and its work
/// tree. [`Self::apply`] is the one place a command is given them.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct GitFolders {
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    pub work_tree: PathBuf,
}

impl GitFolders {
    /// Gives `cmd`, made by [`isolated_command`] (which takes out the `GIT_DIR`,
    /// `GIT_WORK_TREE` and `GIT_COMMON_DIR` the daemon may inherit), these folders, so git
    /// reads no `.git` file and no `commondir`: `GIT_DIR` and `GIT_WORK_TREE`, as
    /// `--git-dir` and `--work-tree` set them (`git(1)`), with a path that is not UTF-8 given
    /// whole, and `GIT_COMMON_DIR`. Nothing is fetched: no lazy fetch of a missing object
    /// (`GIT_NO_LAZY_FETCH`, git 2.45 and later) and no transport allowed at all (an empty
    /// `GIT_ALLOW_PROTOCOL`, which every git this daemon runs honours, and which overrides
    /// any `protocol.*.allow` of a configuration).
    pub(crate) fn apply(&self, cmd: &mut Command) {
        cmd.env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.work_tree)
            .env("GIT_COMMON_DIR", &self.common_dir)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "");
    }
}

/// What a guarded git call is given.
pub(super) struct Guard {
    /// `--attr-source=<the repository's empty tree>`; `None` only while the guard is made.
    attr_source: Option<String>,
    pub(super) folders: GitFolders,
}

/// The error of a guarded read that cannot be guarded.
fn not_guarded() -> GitError {
    GitError::Failed { status: None }
}

impl ContentGit {
    /// The guard of git in `folder`, the copy or a folder in it (`top` as [`ignored_names`]
    /// takes it): none when `Trusted`. When `Guarded`, from the record alone:
    /// - its folders ([`CopyRecord::folders`]);
    /// - the common folder's `info/attributes` must be absent or an empty file;
    /// - the common folder's configuration must not turn on `extensions.worktreeConfig`;
    /// - neither the repository's configuration nor the copy's entry's own holds a conditional
    ///   include ([`has_conditional_includes`]);
    /// - and the empty tree's id is the repository's own (a SHA-256 repository gets its own).
    ///
    /// # Errors
    ///
    /// `TimedOut` past [`local_timeout`]; `NotInstalled` when git cannot be started;
    /// `ConditionalSettings` for a conditional include; `Failed` for every other refusal above
    /// and for any other failure while it is made.
    pub(super) async fn guard(&self, folder: &Path, top: &Path) -> Result<Option<Guard>, GitError> {
        let ContentGit::Guarded(record) = self else {
            return Ok(None);
        };
        let mut guard = Guard {
            attr_source: None,
            folders: record.folders().await?,
        };
        let common = guard.folders.common_dir.clone();
        // Looked at once, before the commands run, and never again: it is in the
        // repository's own git folder, found from its registered folder, whose `info/` no
        // sandbox can write.
        let info = common.join("info").join("attributes");
        match tokio::fs::symlink_metadata(&info).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(meta) if meta.is_file() && meta.len() == 0 => {}
            _ => return Err(not_guarded()),
        }
        // As git reads its extensions: the file itself, with no file it includes; run in the
        // common folder, never through the copy, and given from there, so a path that is not
        // UTF-8 is never mangled.
        let extension = read_in(
            &common,
            &common,
            None,
            &[
                "config",
                "--file",
                "config",
                "--no-includes",
                "--type=bool",
                "--get",
                "extensions.worktreeConfig",
            ],
        )
        .await
        .map_err(kept_or_not_guarded)?;
        let on = match extension.status.code() {
            Some(0) => extension.stdout_text() != "false",
            Some(1) => false,
            _ => true,
        };
        if on {
            return Err(not_guarded());
        }
        if has_conditional_includes(&guard.folders).await? {
            return Err(GitError::ConditionalSettings);
        }
        // From nothing on stdin and with no path, so no attributes are looked up.
        let tree = read_in(
            folder,
            top,
            Some(&guard),
            &["hash-object", "-t", "tree", "--stdin"],
        )
        .await?;
        tree.ok()?;
        guard.attr_source = Some(format!("--attr-source={}", tree.stdout_text()));
        Ok(Some(guard))
    }
}

impl CopyRecord {
    /// The copy's folders from the record: the common folder git gives for the repository's
    /// registered folder (never asked in the copy), the entry under its `worktrees/` (a
    /// plain name), and the row's folder, whose `.git` file must name that entry.
    ///
    /// # Errors
    ///
    /// `TimedOut` and `NotInstalled` as git gives them; `Failed` for no repository, no entry
    /// or one that is not a plain name, a common folder git does not give as an absolute
    /// path, a `.git` file that names another git folder, and any other failure.
    async fn folders(&self) -> Result<GitFolders, GitError> {
        let (Some(repository), Some(entry)) = (&self.repository, &self.entry) else {
            return Err(not_guarded());
        };
        let mut parts = Path::new(entry).components();
        if !matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(_)), None)
        ) {
            return Err(not_guarded());
        }
        let common = read_only(
            repository,
            None,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await
        .map_err(kept_or_not_guarded)?;
        common.ok().map_err(|_| not_guarded())?;
        let common = common.stdout.strip_suffix(b"\n").unwrap_or(&common.stdout);
        let common = Path::new(OsStr::from_bytes(common));
        if !common.is_absolute() {
            return Err(not_guarded());
        }
        let git_dir = common.join("worktrees").join(entry);
        if !git_file_names(&self.work_tree, &git_dir).await {
            return Err(not_guarded());
        }
        Ok(GitFolders {
            git_dir,
            common_dir: common.to_path_buf(),
            work_tree: self.work_tree.clone(),
        })
    }
}

/// `e`, of git run while a guard is made, as the guarded read answers it: git's time and a
/// git that is not installed as they are, and anything else (a registered folder that is
/// gone included) as a read that cannot be guarded, so it is that copy's alone.
fn kept_or_not_guarded(e: GitError) -> GitError {
    match e {
        GitError::TimedOut | GitError::NotInstalled => e,
        _ => not_guarded(),
    }
}

/// Whether `work_tree`'s `.git` is a file (never a link) whose `gitdir:` line names
/// `git_dir`, compared on canonical paths; a relative line is read from `work_tree`. At most
/// [`GITDIR_MAX`] of it is read, and a pipe is never waited on.
async fn git_file_names(work_tree: &Path, git_dir: &Path) -> bool {
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    options.custom_flags(
        (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW)
            .bits()
            .cast_signed(),
    );
    let Ok(file) = options.open(work_tree.join(".git")).await else {
        return false;
    };
    if !file.metadata().await.is_ok_and(|meta| meta.is_file()) {
        return false;
    }
    let mut text = Vec::new();
    if file.take(GITDIR_MAX).read_to_end(&mut text).await.is_err() {
        return false;
    }
    let line = text.split(|b| *b == b'\n').next().unwrap_or_default();
    let Some(named) = line.strip_prefix(b"gitdir: ") else {
        return false;
    };
    let named = named.trim_ascii_end();
    // An absolute line replaces `work_tree` whole.
    let named = work_tree.join(OsStr::from_bytes(named));
    match (
        tokio::fs::canonicalize(named).await,
        tokio::fs::canonicalize(git_dir).await,
    ) {
        (Ok(named), Ok(entry)) => named == entry,
        _ => false,
    }
}

/// What [`remove_worktree_if_clean`] did with a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanRemoval {
    /// It was clean, and is removed: its folder and its registration, its
    /// branch kept.
    Removed,
    /// It has changes that are not committed (an untracked file counts), so
    /// it stays.
    NotClean,
    /// It could not be checked without running its repository's own
    /// programs, so it stays.
    NotChecked,
    /// Its folder is gone.
    Gone,
}

/// Removes the copy `record` names when it is clean, never recursively, its
/// branch kept. Its folders come from the record, never from the copy's
/// `.git` file or its entry's `commondir`, and it is read under the guarded
/// read in full ([`ContentGit::Guarded`]):
/// - the guard is made first: a repository whose configuration holds a
///   conditional include is `NotChecked` ([`has_conditional_includes`]);
/// - the hooks the copy's configuration names are read in the copy
///   ([`copy_hooks`]), each to be switched off by name; a name that cannot be
///   is `NotChecked`;
/// - the copy's index is listed (`git ls-files -s -z`): a gitlink (a
///   repository nested in the copy, whose own configuration and attributes
///   are the agent's) is `NotChecked`;
/// - `git status --porcelain=v1 -z --untracked-files=all
///   --ignore-submodules=dirty` in the copy; anything it prints is
///   `NotClean`;
/// - the entry's `commondir` and `gitdir` must be plain files naming the
///   recorded common folder and this copy, else `NotChecked`;
/// - then `git worktree remove --force -- <copy>`, run in the repository's
///   registered folder with the same attributes guard, every hook off, the
///   common folder pinned (`GIT_COMMON_DIR`), nothing fetched: `--force`,
///   because the copy was just found clean, so git runs no status of its own
///   through the entry.
///
/// A copy the guard refuses (no entry, a `.git` file that names another, a
/// non-empty `info/attributes`, `extensions.worktreeConfig` on, a conditional
/// include, a git older than 2.40) is `NotChecked` and stays, as is one git
/// fails to remove.
///
/// # Errors
///
/// `TimedOut` past [`local_timeout`]; `NotInstalled` when git cannot be
/// started; `Io` when it cannot be run.
pub async fn remove_worktree_if_clean(record: &CopyRecord) -> Result<CleanRemoval, GitError> {
    match tokio::fs::symlink_metadata(&record.work_tree).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(CleanRemoval::Gone),
        Ok(meta) if meta.is_dir() => {}
        Ok(_) | Err(_) => return Ok(CleanRemoval::NotChecked),
    }
    let Some(repository) = record.repository.clone() else {
        return Ok(CleanRemoval::NotChecked);
    };
    let content = ContentGit::Guarded(record.clone());
    let guard = match content.guard(&record.work_tree, &record.work_tree).await {
        Ok(Some(guard)) => guard,
        Ok(None) => return Ok(CleanRemoval::NotChecked),
        Err(e @ (GitError::TimedOut | GitError::NotInstalled)) => return Err(e),
        Err(_) => return Ok(CleanRemoval::NotChecked),
    };
    // The hooks the copy's configuration names, read in the copy, switched
    // off by name too: a git that runs hooks from its configuration ignores
    // the switch by event. The guard refused any conditional include, so the
    // repository's folder, where the removal runs, reads the same names. A
    // name that cannot be switched off leaves the copy as it is.
    let Ok(hooks) = copy_hooks(&guard.folders).await else {
        return Ok(CleanRemoval::NotChecked);
    };
    if !without_gitlinks(record, &guard).await? {
        return Ok(CleanRemoval::NotChecked);
    }
    let status = read_in(
        &record.work_tree,
        &record.work_tree,
        Some(&guard),
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ],
    )
    .await?;
    if !status.status.success() {
        return Ok(CleanRemoval::NotChecked);
    }
    if !status.stdout.is_empty() {
        return Ok(CleanRemoval::NotClean);
    }
    let Some(attr_source) = guard.attr_source.as_deref() else {
        return Ok(CleanRemoval::NotChecked);
    };
    // Checked last, just before the remove. What is written in the copy or
    // its entry between this check and the remove is not seen: a file the
    // agent writes then is removed with the copy, and an entry rewritten then
    // leads nowhere, since the remove runs no status through it and is given
    // the common folder itself.
    if !entry_is_the_copys(&guard.folders).await {
        return Ok(CleanRemoval::NotChecked);
    }
    let removed = run(
        remove_command(&repository, &hooks, attr_source, &guard.folders),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await?;
    Ok(if removed.status.success() {
        CleanRemoval::Removed
    } else {
        CleanRemoval::NotChecked
    })
}

/// Whether the copy's index, listed under `guard`, holds no gitlink. An
/// index that cannot be listed, or whose listing reaches [`OUTPUT_MAX`], is
/// taken as holding one.
pub(super) async fn without_gitlinks(record: &CopyRecord, guard: &Guard) -> Result<bool, GitError> {
    let listed = read_in(
        &record.work_tree,
        &record.work_tree,
        Some(guard),
        &["ls-files", "-s", "-z"],
    )
    .await?;
    if !listed.status.success() || listed.stdout.len() as u64 >= OUTPUT_MAX {
        return Ok(false);
    }
    Ok(!listed
        .stdout
        .split(|b| *b == 0)
        .any(|entry| entry.starts_with(b"160000 ")))
}

/// Whether the entry's `commondir` is a plain file naming `folders`' common
/// folder, and its `gitdir` a plain file naming `<copy>/.git`, each compared
/// on canonical paths, a relative line read from the entry.
pub(super) async fn entry_is_the_copys(folders: &GitFolders) -> bool {
    let entry = &folders.git_dir;
    let (Some(common), Some(gitdir)) = (
        first_line_of(&entry.join("commondir")).await,
        first_line_of(&entry.join("gitdir")).await,
    ) else {
        return false;
    };
    let Some(copy) = gitdir.strip_suffix(b"/.git") else {
        return false;
    };
    let common = entry.join(OsStr::from_bytes(&common));
    let copy = entry.join(OsStr::from_bytes(copy));
    match (
        tokio::fs::canonicalize(common).await,
        tokio::fs::canonicalize(&folders.common_dir).await,
        tokio::fs::canonicalize(copy).await,
        tokio::fs::canonicalize(&folders.work_tree).await,
    ) {
        (Ok(named), Ok(recorded), Ok(copy), Ok(work_tree)) => {
            named == recorded && copy == work_tree
        }
        _ => false,
    }
}

/// Whether the repository's configuration (`config` in the common folder), or the copy's
/// entry's own (`config.worktree`, read only with `extensions.worktreeConfig`, which the guard
/// refuses, and looked at all the same), holds an `includeIf` section, in itself or in a file
/// it includes with a plain `include`: git's own parser lists the keys (`git config --file
/// <file> --includes --name-only --get-regexp ^includeif\.`), run in the folder of the file.
///
/// A conditional include gives the copy's git a configuration the repository's folder does
/// not see (`onbranch:` on the run's branch, `gitdir:` in a linked worktree's entry), and its
/// condition can change while a command runs (`onbranch:` during a merge): a hook defined
/// there would run on a git that knows no switch by event (2.54). So a copy whose repository
/// has one is not guarded at all. Any answer but "none" (a file git cannot read, a time out)
/// is taken as one.
///
/// # Errors
///
/// `TimedOut` and `NotInstalled` as git gives them.
pub(super) async fn has_conditional_includes(folders: &GitFolders) -> Result<bool, GitError> {
    for (folder, file) in [
        (&folders.common_dir, "config"),
        (&folders.git_dir, "config.worktree"),
    ] {
        let listed = read_in(
            folder,
            folder,
            None,
            &[
                "config",
                "--file",
                file,
                "--includes",
                "--name-only",
                "--get-regexp",
                r"^includeif\.",
            ],
        )
        .await
        .map_err(kept_or_not_guarded);
        match listed {
            Ok(ran) if ran.status.code() == Some(1) => {}
            Ok(_) | Err(GitError::Failed { .. }) => return Ok(true),
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

/// The hooks the copy's configuration defines by name, each to be switched off by name
/// ([`HooksOff`]), read where the copy's own git reads them: in the copy, with its folders
/// from the record ([`GitFolders::apply`]), so an include git applies there is applied to
/// the read too. The names are taken as the untrusted checkout takes its own
/// ([`hooks_switched_off`]).
///
/// # Errors
///
/// `NotSafe` when the read fails or a name is not one an argument can hold.
pub(super) async fn copy_hooks(folders: &GitFolders) -> Result<HooksOff, GitError> {
    let mut read = HOOK_KEYS.to_vec();
    read.push(HOOK_KEYS_PATTERN);
    let mut cmd = isolated_command(&folders.work_tree, &read);
    folders.apply(&mut cmd);
    stop_above(&mut cmd, &folders.work_tree);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    HooksOff::strict(cmd).await
}

/// The first line of `path` (at most [`GITDIR_MAX`] of it read), its line
/// end trimmed, when it is a plain file: never a link, and a pipe is never
/// waited on.
async fn first_line_of(path: &Path) -> Option<Vec<u8>> {
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    options.custom_flags(
        (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW)
            .bits()
            .cast_signed(),
    );
    let file = options.open(path).await.ok()?;
    if !file.metadata().await.is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let mut text = Vec::new();
    file.take(GITDIR_MAX).read_to_end(&mut text).await.ok()?;
    let line = text.split(|b| *b == b'\n').next().unwrap_or_default();
    Some(line.trim_ascii_end().to_vec())
}

/// `git worktree remove --force -- <copy>` in `repository`, with `hooks` off
/// by name, the attributes guard (`attr_source`, no attributes file of the
/// person's or of the system's), the common folder pinned to the recorded
/// one, and nothing fetched. Its removal writes no index, so no index hook
/// has an event to fire on.
pub(super) fn remove_command(
    repository: &Path,
    hooks: &HooksOff,
    attr_source: &str,
    folders: &GitFolders,
) -> Command {
    let place = folders.work_tree.to_string_lossy().into_owned();
    let mut cmd = isolated_command_with(
        repository,
        hooks,
        &[
            attr_source,
            "-c",
            "core.attributesFile=/dev/null",
            "worktree",
            "remove",
            "--force",
            "--",
            &place,
        ],
    );
    stop_above(&mut cmd, repository);
    cmd.env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_COMMON_DIR", &folders.common_dir)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "");
    cmd
}

/// What every guarded command is given before its own arguments, beside its attribute
/// source: no attributes file of the person's, and git's own text merge.
///
/// `merge.default=text` keeps a merge from taking a driver a configuration sets as the
/// default; it is not enough alone (a configured `merge.text.driver` is looked up by name
/// before git's own), so a merge also reads its attributes from a fixed tree (see
/// [`super::merge`]). No other program a configuration names runs in a merge: as git 2.40's
/// `git help config` lists them, `diff.external` and `diff.<driver>.command` are read by
/// `diff` alone, `diff.<driver>.textconv` by `diff`, `log` and `blame` (and through
/// attributes, which are not read), `merge.tool` and `mergetool.<tool>.cmd` by `git
/// mergetool` alone, `filter.<driver>.clean`, `smudge` and `process` through attributes
/// only, `gpg.program` only to check or make a signature (`merge.verifySignatures=false`
/// and `commit.gpgSign=false` are given), `core.editor` and `sequence.editor` never with
/// `--no-edit` and `GIT_EDITOR=:`, `core.fsmonitor` is given `false`, and hooks are off by
/// event and by name.
pub(super) fn guarded_args() -> [&'static str; 4] {
    [
        "-c",
        "core.attributesFile=/dev/null",
        "-c",
        "merge.default=text",
    ]
}

/// [`isolated_command`] for `args` in `folder`, with `guard`'s options before the command and
/// its folders and environment when there is one. Every command, guarded or not, is given
/// `-c merge.default=text` ([`guarded_args`]).
pub(super) fn guarded_command(folder: &Path, guard: Option<&Guard>, args: &[&str]) -> Command {
    let Some(guard) = guard else {
        let all: Vec<&str> = ["-c", "merge.default=text"]
            .into_iter()
            .chain(args.iter().copied())
            .collect();
        return isolated_command(folder, &all);
    };
    let all: Vec<&str> = guard
        .attr_source
        .as_deref()
        .into_iter()
        .chain(guarded_args())
        .chain(args.iter().copied())
        .collect();
    let mut cmd = isolated_command(folder, &all);
    guard.folders.apply(&mut cmd);
    cmd.env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    cmd
}

/// The names among `names`, entries of `folder`, that git ignores there: `git check-ignore -z
/// --stdin`, run in `folder` with the names NUL-separated on its input, so the rules of the
/// repository `folder` is in apply (a nested repository's own inside it). `top` is the folder
/// of the agent, or of the working copy, that `folder` is (or is in), canonical: git never
/// looks for a repository above it ([`stop_above`]). A tracked entry is never ignored. It
/// takes no lock and writes no index (`GIT_OPTIONAL_LOCKS=0`), so the agent's own git can run
/// in the same folder meanwhile. No git runs for no names. `content` says how the copy's
/// content is treated ([`ContentGit`]).
///
/// # Errors
///
/// `TimedOut` past [`local_timeout`]; `NotInstalled` when git cannot be started; `Io` of
/// kind `NotFound` when it cannot be started because `folder` is gone (git is not recorded
/// as missing then); `Failed` when git fails (what it printed is not kept), when `top`
/// has no repository of its own, and when a guarded read cannot be guarded;
/// `ConditionalSettings` when a guarded read refuses a repository that includes settings by
/// condition; `Io` when it cannot be run.
pub async fn ignored_names(
    folder: &Path,
    top: &Path,
    names: &[String],
    content: &ContentGit,
) -> Result<HashSet<String>, GitError> {
    if names.is_empty() {
        return Ok(HashSet::new());
    }
    let guard = content.guard(folder, top).await?;
    // Each name after `./`, so one that starts with `:` is never read as pathspec magic.
    // `check-ignore` refuses all magic, so every setting that asks for it is taken out:
    // `GIT_LITERAL_PATHSPECS`, and the glob, noglob and icase ones the daemon may inherit.
    // Without literal magic, git first matches each name against the index as a pattern to
    // tell whether it is tracked: a name holding `*`, `?` or `[` can match a tracked path,
    // and an ignored file with such a name is then listed. That only ever shows more.
    let mut input = Vec::new();
    for name in names {
        input.extend_from_slice(b"./");
        input.extend_from_slice(name.as_bytes());
        input.push(0);
    }
    let mut cmd = guarded_command(folder, guard.as_ref(), &["check-ignore", "-z", "--stdin"]);
    stop_above(&mut cmd, top);
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .env_remove("GIT_LITERAL_PATHSPECS")
        .env_remove("GIT_GLOB_PATHSPECS")
        .env_remove("GIT_NOGLOB_PATHSPECS")
        .env_remove("GIT_ICASE_PATHSPECS");
    let ran = match run(cmd, local_timeout(), Some(&input), OUTPUT_MAX).await {
        Ok(ran) => ran,
        Err(e) => return Err(not_started_in(folder, e).await),
    };
    match ran.status.code() {
        // Each ignored name as it was given, `./` first, ended by NUL.
        Some(0) => Ok(ran
            .stdout
            .split(|b| *b == 0)
            .filter_map(|given| given.strip_prefix(b"./"))
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect()),
        // None of them is ignored.
        Some(1) => Ok(HashSet::new()),
        status => Err(GitError::Failed { status }),
    }
}

/// Stops `cmd`'s search for a repository above `top`, an agent's or a working copy's folder,
/// canonical: `GIT_CEILING_DIRECTORIES`, set after [`isolated_command`] took out the one the
/// daemon inherits, names the folder [`ceiling_of`] gives. So a folder that has lost its own
/// `.git` reads as no repository, never as the repository of a folder above it that is kept
/// in git (a home folder, say). A registered repository's folder, and a copy's, is its
/// repository's root, so git finds every repository it found before.
pub(super) fn stop_above(cmd: &mut Command, top: &Path) {
    if let Some(ceiling) = ceiling_of(top) {
        cmd.env("GIT_CEILING_DIRECTORIES", ceiling);
    }
}

/// The folder git must not look into for `top`'s repository: the one above it. git reads
/// `GIT_CEILING_DIRECTORIES` as a list split at `:`, so when that folder's path holds a `:`,
/// the nearest folder above it whose path holds none; `None` for a `top` with no folder
/// above it. git compares the ceiling with its working folder after resolving links in both,
/// and `top` is canonical already.
fn ceiling_of(top: &Path) -> Option<&Path> {
    top.ancestors().skip(1).find(|folder| {
        folder.is_absolute() && !folder.as_os_str().as_encoded_bytes().contains(&b':')
    })
}

/// `git <args>` run in `folder`, a working copy's own folder, while the agent's own git may
/// run there: isolated, never looking for a repository above `folder` ([`stop_above`]), and
/// taking no lock (`GIT_OPTIONAL_LOCKS=0`), for at most [`local_timeout`]; guarded by `guard`
/// when there is one ([`ContentGit`]).
async fn read_only(folder: &Path, guard: Option<&Guard>, args: &[&str]) -> Result<Ran, GitError> {
    read_in(folder, folder, guard, args).await
}

/// [`read_only`] in `folder`, which is `top` or a folder in it: git never looks for a
/// repository above `top`.
pub(super) async fn read_in(
    folder: &Path,
    top: &Path,
    guard: Option<&Guard>,
    args: &[&str],
) -> Result<Ran, GitError> {
    let mut cmd = guarded_command(folder, guard, args);
    stop_above(&mut cmd, top);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    match run(cmd, local_timeout(), None, OUTPUT_MAX).await {
        Ok(ran) => Ok(ran),
        Err(e) => Err(not_started_in(folder, e).await),
    }
}

/// [`missing_program`] for git that could not run in `folder`, which the agent may remove at
/// any moment (a build's folder, or its own): a start that failed because `folder` is no
/// longer a folder is no missing git, so the error stays `Io` of kind `NotFound` and git is
/// not recorded as missing. The caller answers it as a path that is not there.
async fn not_started_in(folder: &Path, e: GitError) -> GitError {
    match e {
        GitError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            let there = tokio::fs::metadata(folder)
                .await
                .is_ok_and(|meta| meta.is_dir());
            if there {
                missing_program(GitError::Io(io))
            } else {
                GitError::Io(io)
            }
        }
        e => missing_program(e),
    }
}

/// The commit (or tree) the changes of `folder`, a working copy's own folder, are counted
/// from: where its `HEAD` left `base` (`git merge-base`); when `base` names no branch or
/// commit there, or shares no commit with `HEAD`, `HEAD`'s own commit; and when `HEAD` names
/// a branch with no commit yet (one begun with `--orphan`), the empty tree, so every file is
/// added. git never looks for a repository above `folder` ([`read_only`]). `content` says how
/// the copy's content is treated ([`ContentGit`]).
///
/// # Errors
///
/// `TimedOut` past [`local_timeout`]; `NotInstalled` when git cannot be started; `Io` of
/// kind `NotFound` when it cannot be started because `folder` is gone (git is not recorded
/// as missing then); `Failed` when git fails (what it printed is not kept), when `folder`
/// has no repository of its own, when `HEAD` names a commit that is not there, and when a
/// guarded read cannot be guarded; `ConditionalSettings` as [`ignored_names`]; `Io` when it
/// cannot be run.
pub async fn start_of(folder: &Path, base: &str, content: &ContentGit) -> Result<String, GitError> {
    Ok(start_from(folder, base, content).await?.commit)
}

/// Where [`start_of`] counts a copy's changes from, and whether that is its `HEAD` (or the
/// empty tree) because `base` was not found there or shares no commit with `HEAD`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub commit: String,
    pub from_head: bool,
}

/// [`start_of`], saying whether it fell back from `base`.
///
/// # Errors
///
/// As [`start_of`].
pub async fn start_from(
    folder: &Path,
    base: &str,
    content: &ContentGit,
) -> Result<Start, GitError> {
    let guard = content.guard(folder, folder).await?;
    let guard = guard.as_ref();
    // A name that starts with `-` names no branch, and is counted from `HEAD` as one.
    if let Ok(base) = branch_or_commit(base) {
        let ran = read_only(folder, guard, &["merge-base", &base, "HEAD"]).await?;
        if ran.status.success() {
            return Ok(Start {
                commit: ran.stdout_text(),
                from_head: false,
            });
        }
    }
    let head = read_only(folder, guard, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    if head.status.success() {
        return Ok(Start {
            commit: head.stdout_text(),
            from_head: true,
        });
    }
    if !head_is_unborn(folder, guard).await? {
        return Err(GitError::Failed {
            status: head.status.code(),
        });
    }
    // The empty tree's id, from nothing on stdin and written nowhere: the repository's own
    // hash names it.
    let ran = read_only(folder, guard, &["hash-object", "-t", "tree", "--stdin"]).await?;
    ran.ok()?;
    Ok(Start {
        commit: ran.stdout_text(),
        from_head: true,
    })
}

/// What a reviewer's copy did since the commit its branch was cut from
/// ([`review_changes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewChange {
    /// Its `HEAD` is that commit, and its work tree holds that commit's files and nothing
    /// else.
    Unchanged,
    /// A commit, a changed or removed file, or any file that commit does not hold (ignored
    /// ones too, and one whose name is not UTF-8).
    Changed,
    /// That commit is not there: nothing is known.
    BaseUnknown,
    /// The check cannot stand on its own here: that commit holds a gitlink (a nested
    /// repository, which the check never enters), or the repository's own attributes file
    /// (`info/attributes`, which no option turns off) is not empty. Nothing is known.
    NotChecked,
}

/// What the copy in `folder` did since `base`, the full commit id the daemon recorded when
/// it cut the copy: a check of its own, not the panels' listing, with no merge base. `HEAD`
/// must still be `base`. The work tree is compared with `base` through a fresh index built from it in a
/// file of its own (`GIT_INDEX_FILE`), so nothing the copy's own index says (assume-unchanged,
/// skip-worktree) hides a change; every file that index does not hold is a change, ignored
/// ones too, with no exclude of the copy's, but `daemon_files` (paths from the copy's top the
/// daemon itself writes there). No text conversion or external diff runs. `content` says how
/// the copy's content is treated ([`ContentGit`]).
///
/// # Errors
///
/// `UnsafeArgument` for a `base` that is not a full commit id; otherwise as [`start_of`];
/// an output past what git may print here.
pub async fn review_changes(
    folder: &Path,
    base: &str,
    daemon_files: &[&str],
    content: &ContentGit,
) -> Result<ReviewChange, GitError> {
    if !is_commit_id(base) {
        return Err(GitError::UnsafeArgument);
    }
    let guard = content.guard(folder, folder).await?;
    let guard = guard.as_ref();
    let commit = format!("{base}^{{commit}}");
    let found = read_only(
        folder,
        guard,
        &["rev-parse", "--verify", "--quiet", &commit],
    )
    .await?;
    if !found.status.success() {
        return Ok(ReviewChange::BaseUnknown);
    }
    // Compared with the recorded commit itself, never through a merge base: a `HEAD` that
    // moved (a commit, a reset, an orphan branch) is a change.
    let head = read_only(folder, guard, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    if !head.status.success() || head.stdout_text() != base {
        return Ok(ReviewChange::Changed);
    }
    // Nothing of the repository's settings steers the check: attributes are read from the
    // empty tree, and the repository's own attributes file, which no option turns off, must
    // be empty.
    let attr_source = match guard.and_then(|guard| guard.attr_source.clone()) {
        Some(attr_source) => attr_source,
        None => {
            let tree = read_only(folder, guard, &["hash-object", "-t", "tree", "--stdin"]).await?;
            tree.ok()?;
            format!("--attr-source={}", tree.stdout_text())
        }
    };
    let common = match guard {
        Some(guard) => guard.folders.common_dir.clone(),
        None => {
            let common = read_only(
                folder,
                None,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )
            .await?;
            common.ok()?;
            PathBuf::from(common.stdout_text())
        }
    };
    match tokio::fs::symlink_metadata(common.join("info").join("attributes")).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Ok(meta) if meta.is_file() && meta.len() == 0 => {}
        _ => return Ok(ReviewChange::NotChecked),
    }
    let index =
        std::env::temp_dir().join(format!("helmsmith-review-{}.index", uuid::Uuid::new_v4()));
    let checked =
        compare_with_index(folder, (guard, &attr_source), base, daemon_files, &index).await;
    let _ = tokio::fs::remove_file(&index).await;
    checked
}

/// The settings every git of [`review_changes`]' comparison runs with, whatever the
/// repository's say: no attributes file of the person's (nor, by `GIT_ATTR_NOSYSTEM`, of the
/// system's), every mode and link looked at as it is, no line ending converted, and no cache
/// or split index of its own.
const REVIEW_SETTINGS: [&str; 14] = [
    "-c",
    "core.attributesFile=/dev/null",
    "-c",
    "core.fileMode=true",
    "-c",
    "core.autocrlf=false",
    "-c",
    "core.symlinks=true",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "core.splitIndex=false",
    "-c",
    "core.ignoreStat=false",
];

/// [`review_changes`]' comparison, with the fresh index at `index`, attributes read from
/// `attr_source` (`--attr-source=<the empty tree>`).
async fn compare_with_index(
    folder: &Path,
    (guard, attr_source): (Option<&Guard>, &str),
    base: &str,
    daemon_files: &[&str],
    index: &Path,
) -> Result<ReviewChange, GitError> {
    let with_index = |args: &[&str]| {
        let all: Vec<&str> = [attr_source]
            .into_iter()
            .chain(REVIEW_SETTINGS)
            .chain(args.iter().copied())
            .collect();
        let mut cmd = guarded_command(folder, guard, &all);
        stop_above(&mut cmd, folder);
        cmd.env("GIT_INDEX_FILE", index)
            .env("GIT_ATTR_NOSYSTEM", "1");
        cmd
    };
    let read = run(
        with_index(&["read-tree", base]),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await;
    let read = match read {
        Ok(ran) => ran,
        Err(e) => return Err(not_started_in(folder, e).await),
    };
    read.ok()?;
    // A nested repository is never entered, so a commit that holds one cannot be checked:
    // as `without_gitlinks` does for a removal, from the fresh index alone.
    let staged = run(
        with_index(&["ls-files", "-s", "-z"]),
        local_timeout(),
        None,
        OUTPUT_MAX,
    )
    .await;
    let staged = match staged {
        Ok(ran) => ran,
        Err(e) => return Err(not_started_in(folder, e).await),
    };
    if !staged.status.success()
        || staged.stdout.len() as u64 >= OUTPUT_MAX
        || staged
            .stdout
            .split(|b| *b == 0)
            .any(|entry| entry.starts_with(b"160000 "))
    {
        return Ok(ReviewChange::NotChecked);
    }
    // No gitlink is left to look into, and none is ever entered, in either mode.
    let diff = [
        "diff",
        "--quiet",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
        base,
        "--",
    ];
    let compared = run(with_index(&diff), local_timeout(), None, OUTPUT_MAX).await;
    let compared = match compared {
        Ok(ran) => ran,
        Err(e) => return Err(not_started_in(folder, e).await),
    };
    match compared.status.code() {
        Some(0) => {}
        Some(1) => return Ok(ReviewChange::Changed),
        status => return Err(GitError::Failed { status }),
    }
    // Every file the fresh index does not hold, ignored ones too: no `--exclude-standard`,
    // only the daemon's own files left out.
    let excludes: Vec<String> = daemon_files
        .iter()
        .map(|f| format!("--exclude=/{f}"))
        .collect();
    let others: Vec<&str> = ["ls-files", "--others", "-z"]
        .into_iter()
        .chain(excludes.iter().map(String::as_str))
        .collect();
    let listed = run(with_index(&others), local_timeout(), None, OUTPUT_MAX).await;
    let listed = match listed {
        Ok(ran) => ran,
        Err(e) => return Err(not_started_in(folder, e).await),
    };
    listed.ok()?;
    Ok(if listed.stdout.is_empty() {
        ReviewChange::Unchanged
    } else {
        ReviewChange::Changed
    })
}

/// Whether `folder`'s `HEAD` names a branch with no commit yet: it names a branch
/// (`symbolic-ref -q`), and that branch names nothing (`rev-parse --verify -q`). A `HEAD`
/// naming a commit that is not there resolves, and is not one.
async fn head_is_unborn(folder: &Path, guard: Option<&Guard>) -> Result<bool, GitError> {
    let branch = read_only(folder, guard, &["symbolic-ref", "-q", "HEAD"]).await?;
    if !branch.status.success() {
        return Ok(false);
    }
    let resolved = read_only(folder, guard, &["rev-parse", "--verify", "-q", "HEAD"]).await?;
    Ok(!resolved.status.success())
}

/// What changed in `folder`'s tracked files since commit `start`, the folder as it is now:
/// `git diff` with `--name-status` and with `--numstat` (`-z`, renames found, no external
/// diff or text conversion), joined by [`parse_tracked`]. Neither refreshes the index
/// (`diff.autoRefreshIndex=false`) nor takes a lock, so the agent's own git may run
/// meanwhile. `content` says how the copy's content is treated ([`ContentGit`]): a guarded
/// diff never looks inside a repository nested behind a gitlink (`--ignore-submodules=dirty`),
/// and still lists the gitlink.
///
/// # Errors
///
/// `UnsafeArgument` for a `start` that starts with `-`; otherwise as [`start_of`], `Failed`
/// when git fails.
pub async fn tracked_changes(
    folder: &Path,
    start: &str,
    content: &ContentGit,
) -> Result<Vec<ChangedFile>, GitError> {
    refuse_option_like(start)?;
    let guard = content.guard(folder, folder).await?;
    let guard = guard.as_ref();
    let nested: &[&str] = if guard.is_some() {
        &["--ignore-submodules=dirty"]
    } else {
        &[]
    };
    let diff = |format| -> Vec<&str> {
        [
            "-c",
            "diff.autoRefreshIndex=false",
            "diff",
            format,
            "-z",
            "-M",
        ]
        .into_iter()
        .chain(["--no-ext-diff", "--no-textconv"])
        .chain(nested.iter().copied())
        .chain([start, "--"])
        .collect()
    };
    let name_status = read_only(folder, guard, &diff("--name-status")).await?;
    name_status.ok()?;
    let numstat = read_only(folder, guard, &diff("--numstat")).await?;
    numstat.ok()?;
    Ok(parse_tracked(&name_status.stdout, &numstat.stdout))
}

/// What an entry of a commit's tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeEntryKind {
    File,
    Link,
    Submodule,
    Folder,
}

/// One entry of a commit's tree: what it is, its object's id, and a file's size in bytes (0
/// for anything else).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub kind: TreeEntryKind,
    pub id: String,
    pub size: u64,
}

/// What `path`, from the repository's top, names in commit (or tree) `start` of `folder`'s
/// repository: `git ls-tree -z -l --full-tree`, with literal pathspecs, so `*` or `:(` in a
/// path names itself. `None` when it names nothing. git never looks for a repository above
/// `folder` ([`read_only`]), and `content` says how the copy's content is treated
/// ([`ContentGit`]).
///
/// # Errors
///
/// `UnsafeArgument` for a `start` that starts with `-`; otherwise as [`start_of`].
pub async fn entry_at(
    folder: &Path,
    start: &str,
    path: &str,
    content: &ContentGit,
) -> Result<Option<TreeEntry>, GitError> {
    refuse_option_like(start)?;
    let guard = content.guard(folder, folder).await?;
    let ran = read_only(
        folder,
        guard.as_ref(),
        &[
            "--literal-pathspecs",
            "ls-tree",
            "-z",
            "-l",
            "--full-tree",
            start,
            "--",
            path,
        ],
    )
    .await?;
    ran.ok()?;
    let found = records(&ran.stdout).find_map(|record| tree_entry(record, path));
    Ok(found)
}

/// One record of `ls-tree -z -l`, `<mode> <type> <id> <size>\t<path>`, when its path is
/// `path`.
fn tree_entry(record: &[u8], path: &str) -> Option<TreeEntry> {
    let tab = record.iter().position(|b| *b == b'\t')?;
    if &record[tab + 1..] != path.as_bytes() {
        return None;
    }
    let head = std::str::from_utf8(&record[..tab]).ok()?;
    let mut fields = head.split_whitespace();
    let (mode, _, id, size) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let kind = match mode {
        "100644" | "100755" => TreeEntryKind::File,
        "120000" => TreeEntryKind::Link,
        "160000" => TreeEntryKind::Submodule,
        "040000" => TreeEntryKind::Folder,
        _ => return None,
    };
    Some(TreeEntry {
        kind,
        id: id.to_owned(),
        size: size.parse().unwrap_or(0),
    })
}

/// At most `max_bytes` of blob `id` of `folder`'s repository (`git cat-file blob`, which runs
/// no filter and no text conversion), its git run as [`read_only`] runs one.
///
/// # Errors
///
/// `UnsafeArgument` for an `id` that starts with `-`; otherwise as [`start_of`].
pub async fn blob_at(
    folder: &Path,
    id: &str,
    max_bytes: u64,
    content: &ContentGit,
) -> Result<Vec<u8>, GitError> {
    refuse_option_like(id)?;
    let guard = content.guard(folder, folder).await?;
    let mut cmd = guarded_command(folder, guard.as_ref(), &["cat-file", "blob", id]);
    stop_above(&mut cmd, folder);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    let ran = match run(cmd, local_timeout(), None, max_bytes).await {
        Ok(ran) => ran,
        Err(e) => return Err(not_started_in(folder, e).await),
    };
    ran.ok()?;
    Ok(ran.stdout)
}

/// The files in `folder` that are neither tracked nor ignored (`git ls-files --others
/// --exclude-standard -z`), each relative to it; a repository of its own inside it is one
/// path, ending in `/`. A path that is not UTF-8 is left out. `content` says how the copy's
/// content is treated ([`ContentGit`]).
///
/// # Errors
///
/// As [`tracked_changes`].
pub async fn untracked_paths(folder: &Path, content: &ContentGit) -> Result<Vec<String>, GitError> {
    let guard = content.guard(folder, folder).await?;
    let ran = read_only(
        folder,
        guard.as_ref(),
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .await?;
    ran.ok()?;
    Ok(records(&ran.stdout)
        .filter_map(|path| String::from_utf8(path.to_vec()).ok())
        .collect())
}

/// The records of git's `-z` output, each without its NUL. A last one without its NUL (the
/// output was cut) is left out.
fn records(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split_inclusive(|b| *b == 0)
        .filter_map(|record| record.strip_suffix(b"\0"))
}

/// A file's lines added and removed, as `--numstat` gives them.
#[derive(Debug, Clone, Copy)]
enum Counts {
    Lines(u64, u64),
    Binary,
}

/// The tracked changes of `git diff --name-status -z` (`<status>\0<path>\0`, and for a
/// rename `R<score>\0<old>\0<new>\0`), each with its counts from `git diff --numstat -z`
/// (`<added>\t<removed>\t<path>\0`, for a rename `<added>\t<removed>\t\0<old>\0<new>\0`,
/// `-\t-\t` for a binary file), joined on the new path, in `name_status`'s order. `T` (a type
/// change) and `U` (unmerged) are modified; a path that is not UTF-8 is left out.
pub(crate) fn parse_tracked(name_status: &[u8], numstat: &[u8]) -> Vec<ChangedFile> {
    let counts = numstat_counts(numstat);
    let mut tokens = records(name_status);
    let mut files = Vec::new();
    while let Some(status) = tokens.next() {
        let from = if matches!(status.first(), Some(b'R' | b'C')) {
            let Some(old) = tokens.next() else {
                break;
            };
            Some(old)
        } else {
            None
        };
        let Some(path) = tokens.next() else {
            break;
        };
        files.extend(changed_file(status, from, path, counts.get(path).copied()));
    }
    files
}

/// Each path's counts in `--numstat -z`'s records, by its new path.
fn numstat_counts(numstat: &[u8]) -> HashMap<&[u8], Counts> {
    let mut counts = HashMap::new();
    let mut tokens = records(numstat);
    while let Some(record) = tokens.next() {
        let mut fields = record.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            // A rename: its old path, then its new one.
            let (Some(_old), Some(new)) = (tokens.next(), tokens.next()) else {
                break;
            };
            new
        } else {
            path
        };
        let counted = if (added, removed) == (b"-".as_slice(), b"-".as_slice()) {
            Counts::Binary
        } else {
            let number = |field: &[u8]| std::str::from_utf8(field).ok()?.parse::<u64>().ok();
            let (Some(added), Some(removed)) = (number(added), number(removed)) else {
                continue;
            };
            Counts::Lines(added, removed)
        };
        counts.entry(path).or_insert(counted);
    }
    counts
}

/// One record of `--name-status`, with its counts.
fn changed_file(
    status: &[u8],
    from: Option<&[u8]>,
    path: &[u8],
    counted: Option<Counts>,
) -> Option<ChangedFile> {
    let letter = *status.first()?;
    // `--numstat` has no record for a file whose text and mode are as at the start: one
    // rewritten with its same text, which the index's stat alone calls modified. It is no
    // change. A binary file rewritten with its same bytes still has one (`-\t-`), and is
    // listed as a binary change.
    if letter == b'M' && counted.is_none() {
        return None;
    }
    let status = match letter {
        // A copy is a new file (never found: no `-C`).
        b'A' | b'C' => ChangeStatus::Added,
        b'D' => ChangeStatus::Deleted,
        b'R' => ChangeStatus::Renamed,
        _ => ChangeStatus::Modified,
    };
    let path = std::str::from_utf8(path).ok()?.to_owned();
    let from = match from {
        Some(old) if status == ChangeStatus::Renamed => {
            Some(std::str::from_utf8(old).ok()?.to_owned())
        }
        _ => None,
    };
    let (added, removed, binary) = match counted {
        Some(Counts::Lines(added, removed)) => (Some(added), Some(removed), false),
        Some(Counts::Binary) => (None, None, true),
        None => (None, None, false),
    };
    Some(ChangedFile {
        path,
        status,
        from,
        added,
        removed,
        binary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(
        path: &str,
        status: ChangeStatus,
        from: Option<&str>,
        counts: Option<(u64, u64)>,
    ) -> ChangedFile {
        ChangedFile {
            path: path.into(),
            status,
            from: from.map(Into::into),
            added: counts.map(|(added, _)| added),
            removed: counts.map(|(_, removed)| removed),
            binary: counts.is_none(),
        }
    }

    #[test]
    fn parse_tracked_reads_git_s_nul_separated_records() {
        // Last, `same.txt`, rewritten with its same text (named, never counted), and a path
        // that is not UTF-8: neither is listed.
        let name_status = [
            b"M\0a.txt\0R087\0old name.txt\0new name.txt\0D\0gone.txt\0A\0added.bin\0T\0link\0"
                .as_slice(),
            b"M\0same.txt\0M\0n\xff.txt\0",
        ]
        .concat();
        let numstat = [
            b"1\t0\ta.txt\x000\t0\t\0old name.txt\0new name.txt\x000\t1\tgone.txt\0-\t-\tadded.bin\x001\t1\tlink\0".as_slice(),
            b"1\t1\tn\xff.txt\0",
        ]
        .concat();
        assert_eq!(
            parse_tracked(&name_status, &numstat),
            [
                changed("a.txt", ChangeStatus::Modified, None, Some((1, 0))),
                changed(
                    "new name.txt",
                    ChangeStatus::Renamed,
                    Some("old name.txt"),
                    Some((0, 0))
                ),
                changed("gone.txt", ChangeStatus::Deleted, None, Some((0, 1))),
                changed("added.bin", ChangeStatus::Added, None, None),
                changed("link", ChangeStatus::Modified, None, Some((1, 1))),
            ]
        );
    }

    #[test]
    fn a_record_cut_before_its_nul_is_left_out() {
        // Git's output cut short ends inside `b.txt`'s path: `b.t` is no file of the folder.
        assert_eq!(
            parse_tracked(b"M\0a.txt\0A\0b.t", b"1\t0\ta.txt\0"),
            [changed("a.txt", ChangeStatus::Modified, None, Some((1, 0)))]
        );
    }

    /// A scratch folder, and a git program that is not there in it: nothing can start.
    fn scratch() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let program = tmp.path().join("no-git");
        (tmp, program)
    }

    fn not_found<T>(result: &Result<T, GitError>) -> bool {
        matches!(result, Err(GitError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound)
    }

    #[tokio::test]
    async fn git_that_cannot_start_in_a_folder_that_is_gone_is_no_missing_git() {
        let (tmp, program) = scratch();
        let gone = tmp.path().join("gone");
        let names = vec!["a.rs".to_owned()];
        let ignored = with_git_program(
            program.clone(),
            ignored_names(&gone, &gone, &names, &ContentGit::Trusted),
        )
        .await;
        assert!(not_found(&ignored), "check-ignore: {:?}", ignored.err());
        let start = with_git_program(program, start_of(&gone, "main", &ContentGit::Trusted)).await;
        assert!(not_found(&start), "merge-base: {:?}", start.err());
    }

    #[tokio::test]
    async fn git_that_cannot_start_in_a_folder_that_is_there_is_not_installed() {
        let (tmp, program) = scratch();
        let names = vec!["a.rs".to_owned()];
        let ignored = with_git_program(
            program,
            ignored_names(tmp.path(), tmp.path(), &names, &ContentGit::Trusted),
        )
        .await;
        assert!(
            matches!(ignored, Err(GitError::NotInstalled)),
            "{:?}",
            ignored.err()
        );
    }

    #[test]
    fn git_s_ceiling_is_the_folder_above_one_whose_path_it_can_hold() {
        let ceiling = |top: &str| ceiling_of(Path::new(top)).map(Path::to_path_buf);
        assert_eq!(
            ceiling("/path/to/worktree/shop-web"),
            Some(PathBuf::from("/path/to/worktree"))
        );
        // git splits its list at `:`: the nearest folder above whose path holds none.
        assert_eq!(
            ceiling("/path/to/my:work/shop-web"),
            Some(PathBuf::from("/path/to"))
        );
        assert_eq!(ceiling("/shop-web"), Some(PathBuf::from("/")));
        assert_eq!(ceiling("/"), None);
    }

    #[test]
    fn a_guarded_command_is_given_the_record_s_folders_and_fetches_nothing() {
        // A work tree whose path is not UTF-8 is given whole.
        let work_tree = PathBuf::from(OsStr::from_bytes(b"/path/to/worktree/shop-\xffweb"));
        let folders = GitFolders {
            git_dir: PathBuf::from("/path/to/shop-web/.git/worktrees/shop-web"),
            common_dir: PathBuf::from("/path/to/shop-web/.git"),
            work_tree: work_tree.clone(),
        };
        let mut cmd = isolated_command(Path::new("."), &["status"]);
        folders.apply(&mut cmd);
        let envs: HashMap<_, _> = cmd.as_std().get_envs().collect();
        let val = |name: &str| envs.get(OsStr::new(name)).copied().flatten();
        assert_eq!(
            val("GIT_DIR"),
            Some(OsStr::new("/path/to/shop-web/.git/worktrees/shop-web"))
        );
        assert_eq!(val("GIT_WORK_TREE"), Some(work_tree.as_os_str()));
        assert_eq!(
            val("GIT_COMMON_DIR"),
            Some(OsStr::new("/path/to/shop-web/.git"))
        );
        assert_eq!(val("GIT_NO_LAZY_FETCH"), Some(OsStr::new("1")));
        // Set, and empty: no transport is allowed.
        assert_eq!(val("GIT_ALLOW_PROTOCOL"), Some(OsStr::new("")));
    }
}
