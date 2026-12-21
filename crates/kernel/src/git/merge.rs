//! A step's work merged into a run's working copy, under the guarded read of
//! [`super::agent_folder`]: the copy's folders from its record, no hook, no
//! attribute, filter or merge driver of the repository, nothing fetched.
//!
//! git looks a configured merge driver up by name before its own, even under
//! `merge.default=text` (a `merge.text.driver` in the repository's
//! configuration would run). So a merge, and its abort, read their attributes
//! from a fixed tree whose only entry is `.gitattributes` holding `* merge`:
//! a path whose `merge` attribute is set takes git's own text merge, and no
//! driver name is looked up. The repository's own attributes, the person's
//! and the system's are not read at all.

use std::path::Path;

use tokio::process::Command;

use super::agent_folder::{
    copy_hooks, entry_is_the_copys, guarded_args, guarded_command, has_conditional_includes,
    read_in, stop_above, without_gitlinks, ContentGit, CopyRecord, Guard,
};
use super::{
    commit_identity, is_commit_id, isolated, isolated_command_with, local_timeout, run, run_capped,
    GitError, HooksOff, OUTPUT_MAX,
};

/// The bytes of the merge tree's one file, `.gitattributes`.
pub const MERGE_ATTRIBUTES: &str = "* merge\n";

/// The most refs whose reflogs [`unpublished_not_own`] reads.
const MAX_REFLOGS: usize = 1_000;

/// What [`merge_into_copy`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// The merge commit made on the copy's branch.
    Merged { commit: String },
    /// The commit is in the copy's history already: nothing to do.
    AlreadyIn,
    /// The same lines changed: the merge was aborted, the copy as it was.
    Conflict,
    /// The copy has changes that are not committed: nothing run.
    NotClean,
    /// A merge is in progress in the copy: nothing run.
    Unfinished,
    /// The guard refused (its refusals, a gitlink, a hook it cannot switch
    /// off): nothing run.
    NotGuarded,
    /// The repository has no `user.name` or `user.email`: nothing run.
    NoIdentity,
}

/// Whether the index of the copy `record` names holds a gitlink (a nested
/// repository), listed under the guard from the record's folders. A copy
/// the guard will not read, or whose index cannot be listed, is taken as
/// holding one: nothing of it could be merged safely.
///
/// # Errors
///
/// `TimedOut`, `NotInstalled`, `Io`.
pub async fn has_gitlinks(record: &CopyRecord) -> Result<bool, GitError> {
    let content = ContentGit::Guarded(record.clone());
    let guard = match content.guard(&record.work_tree, &record.work_tree).await {
        Ok(Some(guard)) => guard,
        Err(e @ (GitError::TimedOut | GitError::NotInstalled | GitError::Io(_))) => return Err(e),
        Ok(None) | Err(_) => return Ok(true),
    };
    Ok(!without_gitlinks(record, &guard).await?)
}

/// The copy's guard (which refuses a repository whose configuration holds a
/// conditional include) and the hooks the copy's configuration names, read
/// in the copy as its git reads them, switched off by name; `None` when
/// either cannot be had, so nothing may run.
async fn merge_guard(record: &CopyRecord) -> Result<Option<(Guard, HooksOff)>, GitError> {
    let content = ContentGit::Guarded(record.clone());
    let guard = match content.guard(&record.work_tree, &record.work_tree).await {
        Ok(Some(guard)) => guard,
        Err(e @ (GitError::TimedOut | GitError::NotInstalled | GitError::Io(_))) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let Ok(hooks) = copy_hooks(&guard.folders).await else {
        return Ok(None);
    };
    Ok(Some((guard, hooks)))
}

/// Whether the copy is still as the guard found it, looked at again just
/// before git writes in it: its entry is the copy's, and no conditional
/// include has been added to a configuration meanwhile.
async fn still_guarded(guard: &Guard) -> Result<bool, GitError> {
    Ok(entry_is_the_copys(&guard.folders).await
        && !has_conditional_includes(&guard.folders).await?)
}

/// `git <args>` in the copy under `guard`, for a merge or its abort: the
/// hooks off by event and by name (`hooks`), every attribute read from the
/// merge tree `tree` (never the repository's, the person's or the
/// system's), the copy's folders from its record, nothing fetched, and git
/// never looking for a repository above the copy.
pub(super) fn merge_command(
    record: &CopyRecord,
    guard: &Guard,
    hooks: &HooksOff,
    tree: &str,
    args: &[&str],
) -> Command {
    let attr_source = format!("--attr-source={tree}");
    let mut all: Vec<&str> = vec![attr_source.as_str()];
    all.extend(guarded_args());
    all.extend(args.iter().copied());
    let mut cmd = isolated_command_with(&record.work_tree, hooks, &all);
    guard.folders.apply(&mut cmd);
    cmd.env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    stop_above(&mut cmd, &record.work_tree);
    cmd
}

/// `git <args>` under `guard` with `input` on its standard input, in the copy.
async fn guarded_with_input(
    record: &CopyRecord,
    guard: &Guard,
    args: &[&str],
    input: &str,
) -> Result<Option<String>, GitError> {
    let mut cmd = guarded_command(&record.work_tree, Some(guard), args);
    stop_above(&mut cmd, &record.work_tree);
    let ran = run(cmd, local_timeout(), Some(input.as_bytes()), OUTPUT_MAX).await?;
    Ok(ran.status.success().then(|| ran.stdout_text()))
}

/// The merge tree, written into the repository's objects under the guard: a
/// tree whose one entry is `.gitattributes` (mode `100644`) holding
/// [`MERGE_ATTRIBUTES`]. Its id.
pub(super) async fn merge_tree(
    record: &CopyRecord,
    guard: &Guard,
) -> Result<Option<String>, GitError> {
    let hashed = ["hash-object", "-w", "--no-filters", "--stdin"];
    let Some(blob) = guarded_with_input(record, guard, &hashed, MERGE_ATTRIBUTES).await? else {
        return Ok(None);
    };
    let entry = format!("100644 blob {blob}\t.gitattributes\n");
    guarded_with_input(record, guard, &["mktree"], &entry).await
}

/// The copy's `HEAD` commit, read under the guard.
async fn head_of(record: &CopyRecord, guard: &Guard) -> Result<Option<String>, GitError> {
    let read = read_in(
        &record.work_tree,
        &record.work_tree,
        Some(guard),
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
    )
    .await?;
    Ok(read.status.success().then(|| read.stdout_text()))
}

/// The commit a merge in progress in the copy merges (`MERGE_HEAD` in the
/// record's git folder; one that is not a plain file reads as an unknown
/// merge); none when no merge is in progress.
async fn merging(guard: &Guard) -> Option<String> {
    let path = guard.folders.git_dir.join("MERGE_HEAD");
    let meta = tokio::fs::symlink_metadata(&path).await.ok()?;
    if !meta.is_file() || meta.len() > 1_024 {
        return Some(String::new());
    }
    let text = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    Some(text.lines().next().unwrap_or_default().trim().to_owned())
}

/// Whether the commit's tree (every path, recursively) holds a gitlink; a
/// listing past [`OUTPUT_MAX`], or one that fails, is taken as holding one.
async fn commit_has_gitlinks(
    record: &CopyRecord,
    guard: &Guard,
    commit: &str,
) -> Result<bool, GitError> {
    let listed = read_in(
        &record.work_tree,
        &record.work_tree,
        Some(guard),
        &["ls-tree", "-r", "-z", "--full-tree", commit],
    )
    .await?;
    if !listed.status.success() || listed.stdout.len() as u64 >= OUTPUT_MAX {
        return Ok(true);
    }
    Ok(listed
        .stdout
        .split(|b| *b == 0)
        .any(|entry| entry.starts_with(b"160000 ")))
}

/// Whether the copy has a change that is not committed, tracked or not, by
/// the guarded status; a status that fails is taken as one.
async fn has_changes(record: &CopyRecord, guard: &Guard) -> Result<bool, GitError> {
    let status = read_in(
        &record.work_tree,
        &record.work_tree,
        Some(guard),
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ],
    )
    .await?;
    Ok(!status.status.success() || !status.stdout.is_empty())
}

/// Whether the copy `record` names is settled: no merge in progress in it,
/// and no change that is not committed, tracked or not, by the guarded
/// status. A copy the guard will not read is not settled.
///
/// # Errors
///
/// `TimedOut`, `NotInstalled`, `Io`.
pub async fn copy_settled(record: &CopyRecord) -> Result<bool, GitError> {
    let Some((guard, _hooks)) = merge_guard(record).await? else {
        return Ok(false);
    };
    if merging(&guard).await.is_some() {
        return Ok(false);
    }
    Ok(!has_changes(record, &guard).await?)
}

/// Merges `commit` (a full commit id) into the copy `record` names: `merge
/// --no-ff --no-edit --no-verify -m <message> <commit>` under the guard in
/// full (the copy's folders from the record, hooks off by event and by name,
/// `-c merge.default=text`, attributes from the merge tree, no attributes
/// file, `GIT_ATTR_NOSYSTEM`, LFS's smudge skipped, nothing fetched,
/// `merge.verifySignatures=false`, `rerere.enabled=false`, the identity read
/// from the repository and given with `-c`). Before it, in order: no merge
/// in progress (`Unfinished`), the copy's index and `commit`'s tree hold no
/// gitlink, the copy is clean, and the entry is the copy's with no
/// conditional include added to a configuration since the guard was made.
/// A repository whose configuration holds a conditional include is
/// `NotGuarded` before anything runs in the copy. A conflict is aborted
/// ([`abort_merge`]).
///
/// # Errors
///
/// `UnsafeArgument` (`commit` not a full id, `message` starting with `-`);
/// `TimedOut`; `NotInstalled`; `Io`.
pub async fn merge_into_copy(
    record: &CopyRecord,
    commit: &str,
    message: &str,
) -> Result<MergeOutcome, GitError> {
    if !is_commit_id(commit) || message.starts_with('-') {
        return Err(GitError::UnsafeArgument);
    }
    let Some((guard, hooks)) = merge_guard(record).await? else {
        return Ok(MergeOutcome::NotGuarded);
    };
    if merging(&guard).await.is_some() {
        return Ok(MergeOutcome::Unfinished);
    }
    if !without_gitlinks(record, &guard).await?
        || commit_has_gitlinks(record, &guard, commit).await?
    {
        return Ok(MergeOutcome::NotGuarded);
    }
    if has_changes(record, &guard).await? {
        return Ok(MergeOutcome::NotClean);
    }
    let Some(repository) = record.repository.as_deref() else {
        return Ok(MergeOutcome::NotGuarded);
    };
    let (Some(name), Some(email)) = commit_identity(repository).await? else {
        return Ok(MergeOutcome::NoIdentity);
    };
    let Some(tip) = head_of(record, &guard).await? else {
        return Ok(MergeOutcome::NotGuarded);
    };
    let contained = read_in(
        &record.work_tree,
        &record.work_tree,
        Some(&guard),
        &["merge-base", "--is-ancestor", commit, &tip],
    )
    .await?;
    if contained.status.code() == Some(0) {
        return Ok(MergeOutcome::AlreadyIn);
    }
    let Some(tree) = merge_tree(record, &guard).await? else {
        return Ok(MergeOutcome::NotGuarded);
    };
    // Checked last, just before git writes in the copy.
    if !still_guarded(&guard).await? {
        return Ok(MergeOutcome::NotGuarded);
    }
    let user_name = format!("user.name={name}");
    let user_email = format!("user.email={email}");
    let args = [
        "-c",
        &user_name,
        "-c",
        &user_email,
        "-c",
        "merge.verifySignatures=false",
        "-c",
        "rerere.enabled=false",
        "merge",
        "--no-ff",
        "--no-edit",
        "--no-verify",
        "-m",
        message,
        commit,
    ];
    let cmd = merge_command(record, &guard, &hooks, &tree, &args);
    let merged = run(cmd, local_timeout(), None, OUTPUT_MAX).await?;
    if merged.status.success() {
        let Some(made) = head_of(record, &guard).await? else {
            return Ok(MergeOutcome::NotGuarded);
        };
        return Ok(MergeOutcome::Merged { commit: made });
    }
    // A conflict: nothing of it is kept. A merge that failed and left nothing
    // to abort (it never began) is not a conflict.
    if abort_merge(record, &tip, commit).await? {
        Ok(MergeOutcome::Conflict)
    } else {
        Ok(MergeOutcome::NotGuarded)
    }
}

/// `merge --abort` in the copy, under the same guard and merge tree, only
/// when the copy's `HEAD` is `tip` and its `MERGE_HEAD` (read from the
/// record's git folder) is `merging_commit`: a merge of that very commit cut
/// short. `Ok(false)` when either differs, or when nothing can be run safely
/// (nothing run).
///
/// # Errors
///
/// `UnsafeArgument` (`tip` or `merging_commit` not a full id); `TimedOut`;
/// `NotInstalled`; `Io`.
pub async fn abort_merge(
    record: &CopyRecord,
    tip: &str,
    merging_commit: &str,
) -> Result<bool, GitError> {
    if !is_commit_id(tip) || !is_commit_id(merging_commit) {
        return Err(GitError::UnsafeArgument);
    }
    let Some((guard, hooks)) = merge_guard(record).await? else {
        return Ok(false);
    };
    if merging(&guard).await.as_deref() != Some(merging_commit) {
        return Ok(false);
    }
    if head_of(record, &guard).await?.as_deref() != Some(tip) {
        return Ok(false);
    }
    let Some(tree) = merge_tree(record, &guard).await? else {
        return Ok(false);
    };
    if !still_guarded(&guard).await? {
        return Ok(false);
    }
    let cmd = merge_command(record, &guard, &hooks, &tree, &["merge", "--abort"]);
    let aborted = run(cmd, local_timeout(), None, OUTPUT_MAX).await?;
    Ok(aborted.status.success())
}

/// Whether `commit` is in the history of the local branch `branch`
/// (`merge-base --is-ancestor`), read isolated.
///
/// # Errors
///
/// `UnsafeArgument` (`commit` not a full id, `branch` starting with `-`);
/// `TimedOut`, `NotInstalled`, `Failed`.
pub async fn is_merged_into(
    repo_root: &Path,
    commit: &str,
    branch: &str,
) -> Result<bool, GitError> {
    if !is_commit_id(commit) || branch.starts_with('-') {
        return Err(GitError::UnsafeArgument);
    }
    let reference = format!("refs/heads/{branch}");
    let ran = isolated(
        repo_root,
        &["merge-base", "--is-ancestor", commit, &reference],
    )
    .await?;
    match ran.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        status => Err(GitError::Failed { status }),
    }
}

/// The commit `refs/heads/<branch>` names in the registered repository, read
/// isolated: never a copy's `HEAD` or `.git` file, which its agent can
/// rewrite. `None` when there is no such branch.
///
/// # Errors
///
/// `UnsafeArgument` (`branch` starting with `-`); `TimedOut`,
/// `NotInstalled`, `Failed`.
pub async fn branch_tip(repo_root: &Path, branch: &str) -> Result<Option<String>, GitError> {
    if branch.starts_with('-') {
        return Err(GitError::UnsafeArgument);
    }
    let reference = format!("refs/heads/{branch}^{{commit}}");
    let ran = isolated(repo_root, &["rev-parse", "--verify", "--quiet", &reference]).await?;
    match ran.status.code() {
        Some(0) => Ok(Some(ran.stdout_text())),
        Some(1) => Ok(None),
        status => Err(GitError::Failed { status }),
    }
}

/// Whether a commit of `tip`'s history that `origin` has not got, and that
/// is not in `since`'s history, is also reachable from another ref: a local
/// branch outside `own` (branch names, without `refs/heads/`), a tag,
/// `refs/stash`, a branch of a remote other than `origin`, any ref outside
/// `refs/heads/`, `refs/tags/` and `refs/remotes/`; or from any entry of the
/// reflog of such a local branch, of `refs/stash` or of such a ref; or from
/// an entry of the `HEAD` reflog of `repo_root`, or of any linked worktree
/// but the run's own copies (`own_copies`: each one's entry under the common
/// folder's `worktrees/` and its folder, as recorded when it was made), that
/// is not a commit the run made on an own branch ([`head_entries`]). The refs are
/// listed as `--exclude=<each own> --branches --tags --exclude='origin/*'
/// --remotes --glob=refs/stas[h]`: an `--exclude` applies to the next
/// `--branches` or `--remotes` only, and the bracket names `refs/stash`
/// itself; never `--all`, which would read each worktree's `HEAD`. Either
/// listing past [`OUTPUT_MAX`], or more than 1,000 reflogs to read, answers
/// `true`. A repository with reflogs turned off is read by its refs alone.
/// Nothing is fetched.
///
/// # Errors
///
/// `UnsafeArgument` (`tip` or `since` not a full id; an `own` empty,
/// starting with `-` or holding a glob character; an `own_copies` entry that
/// is not a plain name); `TimedOut`, `NotInstalled`, `Failed`.
pub async fn unpublished_not_own(
    repo_root: &Path,
    tip: &str,
    since: Option<&str>,
    own: &[&str],
    own_copies: &[(&str, &Path)],
) -> Result<bool, GitError> {
    let bad_own = own.iter().any(|name| {
        name.is_empty() || name.starts_with('-') || name.contains(['*', '?', '[', '\\'])
    });
    let bad_copy = own_copies.iter().any(|(name, _)| {
        let mut parts = Path::new(name).components();
        !matches!(
            (parts.next(), parts.next()),
            (Some(std::path::Component::Normal(_)), None)
        )
    });
    if !is_commit_id(tip) || since.is_some_and(|s| !is_commit_id(s)) || bad_own || bad_copy {
        return Err(GitError::UnsafeArgument);
    }
    let mut of_tip = vec!["rev-list", tip, "--not"];
    if let Some(since) = since {
        of_tip.push(since);
    }
    of_tip.extend(["--remotes=origin", "--"]);
    let Some(theirs) = run_capped(repo_root, &of_tip, "", OUTPUT_MAX).await? else {
        return Ok(true);
    };
    let unpublished: std::collections::HashSet<&[u8]> = lines(&theirs).collect();
    if unpublished.is_empty() {
        return Ok(false);
    }
    let excludes: Vec<String> = own.iter().map(|name| format!("--exclude={name}")).collect();
    let mut others: Vec<&str> = vec!["rev-list"];
    others.extend(excludes.iter().map(String::as_str));
    others.extend([
        "--branches",
        "--tags",
        "--exclude=origin/*",
        "--remotes",
        "--glob=refs/stas[h]",
        "--not",
        "--remotes=origin",
        "--",
    ]);
    let Some(reached) = run_capped(repo_root, &others, "", OUTPUT_MAX).await? else {
        return Ok(true);
    };
    if lines(&reached).any(|line| unpublished.contains(line)) {
        return Ok(true);
    }
    match reflog_reach(repo_root, own, own_copies).await? {
        None => Ok(true),
        Some(reach) => Ok(lines(&reach).any(|line| unpublished.contains(line))),
    }
}

/// The commits not on `origin` reachable from a place [`unpublished_not_own`]'s ref
/// listing does not read: any entry of the reflog of a local branch outside `own`, of
/// `refs/stash`, and of any ref outside `refs/heads/`, `refs/tags/` and `refs/remotes/`
/// (`refs/keep/*`, `refs/original/*`, a worktree's own refs), and the tip of each such
/// ref; and every entry of a `HEAD` reflog that is not the run's own ([`head_entries`]).
/// The tips are read with no count cap, all in the one `rev-list --stdin`, so a
/// repository with many refs of that kind (`refs/pull/*`, `refs/prefetch/*`) is read
/// whole; only a ref whose reflog git keeps (a file under `logs/`) has its reflog read,
/// and in another ref store (reftable) git is asked for every such ref's reflog.
/// `None` past [`MAX_REFLOGS`] reflogs or [`OUTPUT_MAX`] of output.
async fn reflog_reach(
    repo_root: &Path,
    own: &[&str],
    own_copies: &[(&str, &Path)],
) -> Result<Option<Vec<u8>>, GitError> {
    let (git_dir, common_dir) = git_folders(repo_root).await?;
    let store = ref_store(repo_root).await?;
    let refs = ["for-each-ref", "--format=%(refname)"];
    let Some(listed) = run_capped(repo_root, &refs, "", OUTPUT_MAX).await? else {
        return Ok(None);
    };
    let mut others: Vec<String> = Vec::new();
    let mut tips: Vec<String> = Vec::new();
    let mut owned: Vec<String> = Vec::new();
    for line in lines(&listed) {
        let name = String::from_utf8_lossy(line).into_owned();
        if let Some(branch) = name.strip_prefix("refs/heads/") {
            if own.contains(&branch) {
                owned.push(name);
            } else {
                others.push(name);
            }
        } else if name == "refs/stash" {
            others.push(name);
        } else if !name.starts_with("refs/tags/") && !name.starts_with("refs/remotes/") {
            tips.push(format!("{name}^{{commit}}"));
            // In another ref store no reflog is a file: git is asked for each.
            if !store.files || has_log_file(&git_dir, &common_dir, &name).await? {
                others.push(name);
            }
        }
    }
    if others.len().saturating_add(owned.len()) > MAX_REFLOGS {
        return Ok(None);
    }
    let mut entries = String::new();
    for name in &others {
        let Some(logged) = reflog_of(repo_root, name).await? else {
            return Ok(None);
        };
        entries.push_str(&logged);
    }
    let folders = (git_dir.as_path(), common_dir.as_path());
    let Some(head) = head_entries(repo_root, folders, store, &owned, own_copies).await? else {
        return Ok(None);
    };
    entries.push_str(&head);
    for tip in &tips {
        entries.push_str(tip);
        entries.push('\n');
    }
    if entries.len() as u64 > OUTPUT_MAX {
        return Ok(None);
    }
    if entries.trim().is_empty() {
        return Ok(Some(Vec::new()));
    }
    let reach = ["rev-list", "--stdin", "--not", "--remotes=origin", "--"];
    run_capped(repo_root, &reach, &entries, OUTPUT_MAX).await
}

/// The reflog actions that make a commit: an entry of `HEAD`'s reflog is the
/// run's own only when it is one of these.
const OWN_ACTIONS: [&str; 3] = ["commit", "commit (merge)", "commit (amend)"];

/// The new commit of every entry of a `HEAD` reflog that is not the run's
/// own, one a line: the reflog of `HEAD` in `repo_root`, of the main
/// checkout's when `repo_root` is a linked worktree, and of every linked
/// worktree's `HEAD` but the run's own copies (`own_copies`: an entry under
/// `worktrees/` and the folder the caller recorded for it, taken as the
/// copy's only while the entry's `gitdir` still names that folder's `.git`;
/// never what a worktree's `HEAD` names now). Every line of every other reflog is
/// judged on its own. An entry is the run's own only when an own branch's
/// reflog (`owned`, full ref names) holds the very same update: the same line
/// (old id, new id, who, time and message), its action one that makes a
/// commit ([`OWN_ACTIONS`]). So a commit made with `HEAD` detached, here or
/// in another agent's copy, and then taken onto an own branch (`merge
/// --ff-only`, `reset --hard`, a merge that is not a commit of its own) is
/// not the run's own. The reflogs are read as git writes them (`logs/HEAD`
/// in a git folder, `logs/<ref>` in the common one); `repo_root`'s `HEAD`
/// reflog that git has but that is not such a file (another ref store) has
/// no entry that is the run's own. Every linked worktree read has its `HEAD`
/// commit taken too, unless an own branch's reflog shows the run made it
/// (an entry the exact-update rule takes as own), whatever its reflog
/// says; one that does not resolve fails closed (`Failed`). One with no
/// `logs/HEAD` file fails closed while reflogs are kept, or in a ref store
/// that keeps none as files; with reflogs turned off, its `HEAD` alone is
/// read. A worktree's file that cannot be read fails closed too. `None` past [`MAX_REFLOGS`] worktrees or
/// [`OUTPUT_MAX`].
async fn head_entries(
    repo_root: &Path,
    (git_dir, common_dir): (&Path, &Path),
    store: RefStore,
    owned: &[String],
    own_copies: &[(&str, &Path)],
) -> Result<Option<String>, GitError> {
    let mut own_lines = std::collections::HashSet::new();
    for name in owned {
        let Some(logged) = log_file(&common_dir.join("logs").join(name)).await? else {
            continue;
        };
        own_lines.extend(
            logged
                .lines()
                .filter(|line| OWN_ACTIONS.contains(&action_of(line)))
                .map(str::to_owned),
        );
    }
    // The commits the run made on an own branch, by those entries.
    let own_made: std::collections::HashSet<&str> = own_lines
        .iter()
        .filter_map(|line| line.split(' ').nth(1))
        .collect();
    let mut entries = String::new();
    match log_file(&git_dir.join("logs").join("HEAD")).await? {
        Some(head) => not_own_entries(&head, &own_lines, &mut entries),
        // No such file: git's own reading, if it has one, every entry taken.
        None => match reflog_of(repo_root, "HEAD").await? {
            Some(all) => entries.push_str(&all),
            None => return Ok(None),
        },
    }
    // `repo_root` is a linked worktree: the main checkout's `HEAD` too.
    if git_dir != common_dir {
        match log_file(&common_dir.join("logs").join("HEAD")).await? {
            Some(head) => not_own_entries(&head, &own_lines, &mut entries),
            None => match reflog_of(repo_root, "main-worktree/HEAD").await? {
                Some(all) => entries.push_str(&all),
                None => return Ok(None),
            },
        }
    }
    let admin = common_dir.join("worktrees");
    let mut listed = match tokio::fs::read_dir(&admin).await {
        Ok(listed) => Some(listed),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(GitError::Io(e)),
    };
    let mut read = 0_usize;
    while let Some(listed) = listed.as_mut() {
        let Some(worktree) = listed.next_entry().await.map_err(GitError::Io)? else {
            break;
        };
        let place = worktree.path();
        let name = worktree.file_name();
        let recorded = own_copies
            .iter()
            .find(|(entry, _)| name.to_str() == Some(*entry))
            .map(|(_, folder)| *folder);
        let own_copy = match recorded {
            Some(folder) => still_the_copy(&place, folder).await,
            None => false,
        };
        if place == *git_dir || own_copy {
            continue;
        }
        read = read.saturating_add(1);
        if read > MAX_REFLOGS {
            return Ok(None);
        }
        // Its `HEAD` itself, whatever its reflog says: not the run's unless
        // the run made it on an own branch (a published one drops out of the
        // reach).
        let Some(name) = name.to_str() else {
            return Err(GitError::Failed { status: None });
        };
        let at = format!("worktrees/{name}/HEAD^{{commit}}");
        let resolved = isolated(repo_root, &["rev-parse", "--verify", "--quiet", &at]).await?;
        if !resolved.status.success() {
            return Err(GitError::Failed { status: None });
        }
        let head = resolved.stdout_text();
        let head = head.trim();
        if !is_commit_id(head) {
            return Err(GitError::Failed { status: None });
        }
        if !own_made.contains(head) {
            entries.push_str(head);
            entries.push('\n');
        }
        match log_file(&place.join("logs").join("HEAD")).await? {
            Some(logged) => not_own_entries(&logged, &own_lines, &mut entries),
            // No file: in a store that keeps reflogs as files, with reflogs
            // kept, it was taken away, and in any other store none is a file:
            // either way it is not read, so the check fails closed.
            None if !store.files || store.logs_kept => {
                return Err(GitError::Failed { status: None });
            }
            None => {}
        }
        if entries.len() as u64 > OUTPUT_MAX {
            return Ok(None);
        }
    }
    if entries.len() as u64 > OUTPUT_MAX {
        return Ok(None);
    }
    Ok(Some(entries))
}

/// Whether the worktree entry `place` is still the copy made at `folder`:
/// its `gitdir` file, a plain file, names `<folder>/.git`, compared on
/// canonical paths. A folder that is gone, or anything that cannot be read,
/// is not.
async fn still_the_copy(place: &Path, folder: &Path) -> bool {
    let gitdir = place.join("gitdir");
    let Ok(meta) = tokio::fs::symlink_metadata(&gitdir).await else {
        return false;
    };
    if !meta.is_file() || meta.len() > 4_096 {
        return false;
    }
    let Ok(text) = tokio::fs::read_to_string(&gitdir).await else {
        return false;
    };
    let named = place.join(text.lines().next().unwrap_or_default().trim_end());
    match (
        tokio::fs::canonicalize(named).await,
        tokio::fs::canonicalize(folder.join(".git")).await,
    ) {
        (Ok(named), Ok(recorded)) => named == recorded,
        _ => false,
    }
}

/// How a repository keeps its refs and reflogs ([`ref_store`]).
#[derive(Debug, Clone, Copy)]
struct RefStore {
    /// Refs kept as files (`files`), each reflog a file under `logs/`.
    files: bool,
    /// Reflogs kept for `HEAD` (`core.logAllRefUpdates` not false).
    logs_kept: bool,
}

/// How `repo_root` keeps its refs: `files` or not, as git says
/// (`rev-parse --show-ref-format`; `files` for a git too old to say, which
/// knows no other), and whether it keeps reflogs (`core.logAllRefUpdates`,
/// kept unless it says false).
async fn ref_store(repo_root: &Path) -> Result<RefStore, GitError> {
    let ran = isolated(repo_root, &["rev-parse", "--show-ref-format"]).await?;
    let files = !ran.status.success() || ran.stdout_text().trim() == "files";
    let kept = isolated(repo_root, &["config", "--get", "core.logAllRefUpdates"]).await?;
    let said = kept.stdout_text().trim().to_ascii_lowercase();
    let logs_kept =
        !(kept.status.success() && matches!(said.as_str(), "false" | "no" | "off" | "0"));
    Ok(RefStore { files, logs_kept })
}

/// `repo_root`'s git folder and its common folder, absolute.
async fn git_folders(
    repo_root: &Path,
) -> Result<(std::path::PathBuf, std::path::PathBuf), GitError> {
    let dirs = [
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
    ];
    let ran = isolated(repo_root, &dirs).await?;
    ran.ok()?;
    let text = ran.stdout_text();
    let mut folders = text.lines().map(std::path::PathBuf::from);
    match (folders.next(), folders.next()) {
        (Some(git_dir), Some(common_dir)) => Ok((git_dir, common_dir)),
        _ => Err(GitError::Failed { status: None }),
    }
}

/// Whether git keeps a reflog of the ref `name` as a file: under `logs/` in
/// the common folder, or in the git folder for a worktree's own ref. Only a
/// path that is not there (`NotFound`, or a part of it that is no folder) or
/// is a folder means none; any other error is `Io`, so nothing is passed over.
async fn has_log_file(git_dir: &Path, common_dir: &Path, name: &str) -> Result<bool, GitError> {
    for folder in [common_dir, git_dir] {
        match tokio::fs::symlink_metadata(folder.join("logs").join(name)).await {
            Ok(meta) if !meta.is_dir() => return Ok(true),
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => return Err(GitError::Io(e)),
        }
    }
    Ok(false)
}

/// Adds to `entries` the new commit of every line of the reflog `logged`
/// that `own_lines` does not hold, one a line.
fn not_own_entries(
    logged: &str,
    own_lines: &std::collections::HashSet<String>,
    entries: &mut String,
) {
    for line in logged.lines().filter(|line| !own_lines.contains(*line)) {
        let Some(new) = line.split(' ').nth(1) else {
            continue;
        };
        if is_commit_id(new) && new.bytes().any(|b| b != b'0') {
            entries.push_str(new);
            entries.push('\n');
        }
    }
}

/// The action of a reflog line: its message (after the tab) up to the first
/// `:`.
fn action_of(line: &str) -> &str {
    let message = line.split_once('\t').map_or("", |(_, message)| message);
    message.split(':').next().unwrap_or_default()
}

/// The text of the reflog file `path` when it is a plain file; `None` when
/// there is no such file. A file past [`OUTPUT_MAX`] is
/// `Failed`, so nothing is taken as the run's own.
async fn log_file(path: &Path) -> Result<Option<String>, GitError> {
    match tokio::fs::symlink_metadata(path).await {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() && meta.len() <= OUTPUT_MAX => {}
        _ => return Err(GitError::Failed { status: None }),
    }
    let bytes = tokio::fs::read(path).await.map_err(GitError::Io)?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// The commits of `name`'s reflog, one a line; empty for a ref with no
/// reflog (reflogs turned off); `None` past [`OUTPUT_MAX`].
async fn reflog_of(repo_root: &Path, name: &str) -> Result<Option<String>, GitError> {
    let kept = isolated(repo_root, &["reflog", "exists", name]).await?;
    if !kept.status.success() {
        return Ok(Some(String::new()));
    }
    let walk = ["log", "-g", "--format=%H", name, "--"];
    let logged = run_capped(repo_root, &walk, "", OUTPUT_MAX).await?;
    Ok(logged.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

/// The non-empty lines of git's output.
fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty())
}
