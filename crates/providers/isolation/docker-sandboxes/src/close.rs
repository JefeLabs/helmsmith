//! The question before a close, and the start sweep.
//!
//! A close asks the agent's sandbox whether it holds work this computer
//! lacks: it starts the sandbox, brings the branch here, asks git inside, and
//! always stops the sandbox again. The sweep, run when the daemon starts,
//! removes the sandboxes of agents that are gone and clears the key and the
//! placeholders of those that are kept. Both start from the daemon's own
//! files, not from sbx's list of sandboxes; that list is read only to tell a
//! sandbox that is gone from one that could not be reached. Neither holds a
//! repository's lock while calling a piece that takes it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use helmsmith_protocol::ids::AgentId;
use tokio::time::Instant;

use super::back::{
    bring_back, call_answer, forget_secrets, locked_call, locked_call_until, remove_secrets,
    Brought, LockedUntil,
};
use super::create::{git_args, is_gone, remove_sandbox, start_args, stop_args};
use super::env::SbxConfig;
use super::name::{is_sandbox_name, sandbox_name};
use super::others::{bring_back_others_at_close, clone_is_gone};
use super::runner::{call_sbx, SbxCall, SbxCallError, SbxOut, SbxOutput, SBX_CALL_FOR};
use super::state::{self, AgentFile};
use helmsmith_contracts::isolation::{inside_clone, Undelivered, CANNOT_ASK};
use helmsmith_kernel::git::{is_commit_id, HostGit};
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::repo_lock::RepoLocks;

/// All the close's question has, the waits for a repository's lock included.
pub const UNDELIVERED_FOR: Duration = Duration::from_secs(20);

/// The most one call inside the sandbox has in the close's question, within
/// what is left of [`UNDELIVERED_FOR`].
pub const ASKED_CALL_FOR: Duration = Duration::from_secs(10);

/// The most of `git status --porcelain` that is kept: only whether it said
/// anything is read.
const STATUS_MAX: usize = 1024 * 1024;

/// The most of `git rev-parse HEAD` that is kept.
const HEAD_MAX: usize = 1024;

/// Said when the sandbox holds changes that are not committed.
pub const HELD_UNCOMMITTED: &str = "This agent's sandbox holds changes that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them.";

/// Said when the sandbox holds commits this computer's `branch` lacks and
/// they are kept here under the sandbox's `name`.
#[must_use]
pub fn held_commits(branch: &str, name: &str) -> String {
    held_commits_at(branch, &format!("refs/sandboxes/{name}/{branch}"))
}

/// [`held_commits`], the commits being under the ref `reference` (one the
/// way back kept, `refs/sandboxes/<name>/kept/<n>/<branch>`, or the waiting
/// ref itself).
#[must_use]
pub fn held_commits_at(branch: &str, reference: &str) -> String {
    format!("This agent's sandbox holds commits that are not on this computer's {branch}. They are under {reference} until the agent is closed. Close it and discard them only if you do not need them.")
}

/// Said when the sandbox holds commits this computer's `branch` lacks and
/// they could not be copied here.
#[must_use]
pub fn held_not_copied(branch: &str) -> String {
    format!("This agent's sandbox holds commits that are not on this computer's {branch}, and they could not be copied here. Close it and discard them only if you do not need them.")
}

/// [`HELD_UNCOMMITTED`] for the copy `repo` of another repository of the
/// set.
#[must_use]
pub fn held_uncommitted_in(repo: &str) -> String {
    format!("This agent's sandbox holds changes in {repo} that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them.")
}

/// [`held_commits`] for the copy `repo` of another repository of the set,
/// whose ref is in that repository.
#[must_use]
pub fn held_commits_in(branch: &str, repo: &str, name: &str) -> String {
    held_commits_in_at(branch, repo, &format!("refs/sandboxes/{name}/{branch}"))
}

/// [`held_commits_in`], the commits being under the ref `reference` of that
/// repository ([`held_commits_at`]).
#[must_use]
pub fn held_commits_in_at(branch: &str, repo: &str, reference: &str) -> String {
    format!("This agent's sandbox holds commits in {repo} that are not on this computer's {branch}. They are under {reference} there until the agent is closed. Close it and discard them only if you do not need them.")
}

/// [`held_not_copied`] for the copy `repo` of another repository of the set.
#[must_use]
pub fn held_not_copied_in(branch: &str, repo: &str) -> String {
    format!("This agent's sandbox holds commits in {repo} that are not on this computer's {branch}, and they could not be copied here. Close it and discard them only if you do not need them.")
}

fn cannot_ask() -> Undelivered {
    Undelivered::Held(CANNOT_ASK.to_owned())
}

/// Whether the file's name is this daemon's name for the agent's sandbox.
pub(super) fn is_the_agents(config: &SbxConfig, id: AgentId, state: &AgentFile) -> bool {
    is_sandbox_name(&state.name) && state.name == sandbox_name(&config.paths.home, id)
}

/// What one `git` run inside the sandbox said.
enum Inside {
    /// Exit 0, and what it printed.
    Said(Vec<u8>),
    /// It printed more than was kept.
    Much,
    /// Anything else.
    Failed,
}

/// One repository of the agent's sandbox, as the question asks it: its
/// copy's folder inside the sandbox, its folder on this computer, its branch
/// there, and the copy's name for another repository of the set (`None` for
/// the agent's own).
struct Asked {
    inside: PathBuf,
    repository: PathBuf,
    branch: String,
    copy: Option<String>,
}

impl Asked {
    /// Changes that are not committed: said as today for the agent's own
    /// repository, naming the copy for another.
    fn uncommitted(&self) -> Undelivered {
        Undelivered::Held(match &self.copy {
            None => HELD_UNCOMMITTED.to_owned(),
            Some(copy) => held_uncommitted_in(copy),
        })
    }

    /// Commits the branch lacks, kept under the ref `reference`.
    fn commits_at(&self, reference: &str) -> Undelivered {
        Undelivered::Held(match &self.copy {
            None => held_commits_at(&self.branch, reference),
            Some(copy) => held_commits_in_at(&self.branch, copy, reference),
        })
    }

    /// Commits the branch lacks that could not be copied here.
    fn not_copied(&self) -> Undelivered {
        Undelivered::Held(match &self.copy {
            None => held_not_copied(&self.branch),
            Some(copy) => held_not_copied_in(&self.branch, copy),
        })
    }
}

/// The repositories of the agent's sandbox, in the order they are asked:
/// its own (whose clone sits at the repository's path inside), then each
/// other repository of its set (cloned at `/home/agent/repos/<name>`).
fn asked_in_order(state: &AgentFile, repository: &Path, branch: &str) -> Vec<Asked> {
    let own = Asked {
        inside: repository.to_path_buf(),
        repository: repository.to_path_buf(),
        branch: branch.to_owned(),
        copy: None,
    };
    let others = state.others.iter().map(|other| Asked {
        inside: inside_clone(&other.name),
        repository: other.repository.clone(),
        branch: other.branch.clone(),
        copy: Some(other.name.clone()),
    });
    std::iter::once(own).chain(others).collect()
}

/// `git <git>` inside the sandbox's copy at `folder`, which must be running,
/// within `timeout`.
async fn inside(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    folder: &Path,
    git: &[&str],
    (max, timeout): (usize, Duration),
) -> Inside {
    let answer = call_sbx(
        file,
        SbxCall {
            args: git_args(name, folder, git),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep { max },
            timeout,
        },
    )
    .await;
    match answer {
        Ok(out) if out.code == Some(0) => Inside::Said(out.stdout),
        Err(SbxCallError::TooLarge) => Inside::Much,
        _ => Inside::Failed,
    }
}

/// The agent's sandbox, which sbx no longer has: what only the refs fetched
/// from it hold, in each repository in order ([`asked_in_order`]); the first
/// that holds commits its branch lacks decides. They are read before any
/// removal, which deletes them.
async fn asked_of_every_ref(config: &SbxConfig, name: &str, order: &[Asked]) -> Undelivered {
    for asked in order {
        let answer = asked_of_the_refs(config, asked, name).await;
        if answer != Undelivered::Nothing {
            return answer;
        }
    }
    Undelivered::Nothing
}

/// What only the refs fetched into `asked`'s repository from the sandbox
/// `name` hold of its branch: commits when any ref under
/// `refs/sandboxes/<name>/` (the waiting ref, and each one a way back kept
/// rather than rewind it) is neither the branch's commit nor one of its
/// ancestors. The first such ref, in git's order, is named.
async fn asked_of_the_refs(config: &SbxConfig, asked: &Asked, name: &str) -> Undelivered {
    let env = config.env.call_env(&[]);
    let Ok(host) = HostGit::open(&asked.repository, Some(env.as_slice())).await else {
        return cannot_ask();
    };
    let Ok(refs) = host.refs_of_sandbox(name).await else {
        return cannot_ask();
    };
    for (reference, commit) in &refs {
        match host.is_on_branch(commit, &asked.branch).await {
            Ok(true) => {}
            Ok(false) => return asked.commits_at(reference),
            Err(_) => return cannot_ask(),
        }
    }
    Undelivered::Nothing
}

/// What is left before `until` for one call inside, at most `most`; `None`
/// when nothing is left.
fn left_for_a_call(until: Instant, most: Duration) -> Option<Duration> {
    let left = until.saturating_duration_since(Instant::now()).min(most);
    (!left.is_zero()).then_some(left)
}

/// With the sandbox running and its branches brought here, whether the copy
/// of `asked` inside holds work this computer lacks; the first of these that
/// holds decides:
/// - changes that are not committed (`git status --porcelain`);
/// - a head, or a tip of its branch inside, whose commits that repository's
///   branch here lacks (both read by one `git rev-parse`): commits under the
///   ref that holds that commit, else commits not copied;
/// - its refs ([`asked_of_the_refs`]).
///
/// A way back that failed at this close (`not_copied`) holds the copy only
/// when one of these holds or a read inside failed: when the copy was read
/// and shows nothing beyond this computer's branch, the branch holds nothing
/// to copy. Another repository's clone whose place is verifiably absent
/// ([`clone_is_gone`]) answers from its refs; one there that cannot be read
/// cannot ask. Each call inside, the questions about a clone's place
/// included, has what is left before `until`, at most
/// [`SbxConfig::asked_call_for`]; one with nothing left is not made, and one
/// that is cut cannot ask.
async fn asked_inside(
    file: &Path,
    config: &SbxConfig,
    name: &str,
    (asked, not_copied): (&Asked, bool),
    until: Instant,
) -> Undelivered {
    let folder = asked.inside.as_path();
    let Some(left) = left_for_a_call(until, config.asked_call_for) else {
        return cannot_ask();
    };
    let status = ["status", "--porcelain"];
    match inside(file, config, name, folder, &status, (STATUS_MAX, left)).await {
        Inside::Said(said) if said.is_empty() => {}
        Inside::Said(_) | Inside::Much => return asked.uncommitted(),
        Inside::Failed => {
            let call_for = || left_for_a_call(until, config.asked_call_for);
            return match &asked.copy {
                Some(copy) if clone_is_gone(file, config, (name, copy), &call_for).await => {
                    asked_of_the_refs(config, asked, name).await
                }
                _ => cannot_ask(),
            };
        }
    }
    let Some(left) = left_for_a_call(until, config.asked_call_for) else {
        return cannot_ask();
    };
    let tip = format!("refs/heads/{}^{{commit}}", asked.branch);
    let heads = ["rev-parse", "HEAD", tip.as_str()];
    let Inside::Said(said) = inside(file, config, name, folder, &heads, (HEAD_MAX, left)).await
    else {
        return if not_copied {
            asked.not_copied()
        } else {
            cannot_ask()
        };
    };
    let said = String::from_utf8_lossy(&said);
    let commits: Vec<&str> = said.lines().map(str::trim).collect();
    if commits.len() != 2 || !commits.iter().all(|commit| is_commit_id(commit)) {
        return cannot_ask();
    }
    match held_by_the_commits(config, asked, name, &commits).await {
        Undelivered::Nothing => asked_of_the_refs(config, asked, name).await,
        held => held,
    }
}

/// Whether any of `commits` (read inside the copy of `asked`) is one that
/// repository's branch here lacks: its commits, under the first ref of the
/// sandbox `name` at it (the waiting ref first), else commits that could not
/// be copied.
async fn held_by_the_commits(
    config: &SbxConfig,
    asked: &Asked,
    name: &str,
    commits: &[&str],
) -> Undelivered {
    let env = config.env.call_env(&[]);
    let Ok(host) = HostGit::open(&asked.repository, Some(env.as_slice())).await else {
        return cannot_ask();
    };
    let branch = asked.branch.as_str();
    for commit in commits {
        match host.is_on_branch(commit, branch).await {
            Ok(true) => {}
            Ok(false) => {
                let Ok(refs) = host.refs_of_sandbox(name).await else {
                    return cannot_ask();
                };
                let ours = format!("refs/sandboxes/{name}/{branch}");
                let at = |(_, copied): &&(String, String)| copied.as_str() == *commit;
                let waiting = refs
                    .iter()
                    .filter(at)
                    .find(|(reference, _)| *reference == ours);
                return match waiting.or_else(|| refs.iter().find(at)) {
                    Some((reference, _)) => asked.commits_at(reference),
                    None => asked.not_copied(),
                };
            }
            Err(_) => return cannot_ask(),
        }
    }
    Undelivered::Nothing
}

/// The question's steps, which start the sandbox (`started` says that a start
/// was asked for and may have happened, so a cut question is still stopped).
async fn ask(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    state: &mut AgentFile,
    (started, until): (&AtomicBool, Instant),
) -> Undelivered {
    let (Some(repository), Some(branch)) = (state.repository.clone(), state.branch.clone()) else {
        return Undelivered::Nothing;
    };
    let left = || until.saturating_duration_since(Instant::now());
    // The lock is had first, so that a question cut while it waits has
    // started nothing and stops nothing. `started` is set with the lock held:
    // a start the bound cuts may have happened. A step with nothing left of
    // the bound is not made.
    if left().is_zero() {
        return cannot_ask();
    }
    let Some(held) = locks
        .lock_within(&repository, config.repo_wait.min(left()))
        .await
    else {
        return cannot_ask();
    };
    let start_for = left().min(SBX_CALL_FOR);
    if start_for.is_zero() {
        return cannot_ask();
    }
    started.store(true, Ordering::SeqCst);
    let answer = call_answer(file, config, start_args(&state.name), start_for).await;
    drop(held);
    let order = asked_in_order(state, &repository, &branch);
    match answer {
        Ok(out) if out.code == Some(0) => {}
        // Only an exit sbx answered, or a file that never started, says that
        // nothing was started. A start the bound cut (or a signal ended) may
        // have happened: `started` stays set and the sandbox is stopped.
        Ok(SbxOutput { code: Some(_), .. }) | Err(SbxCallError::Spawn(_)) => {
            started.store(false, Ordering::SeqCst);
            // A sandbox someone removed by hand: its commits are under the
            // refs the daemon fetched, which a removal would delete.
            return if is_gone(file, config, &state.name, id).await {
                asked_of_every_ref(config, &state.name, &order).await
            } else {
                cannot_ask()
            };
        }
        _ => return cannot_ask(),
    }
    // What the ways back say is not said: the answer says what is held. A
    // way back that failed holds its repository when its copy cannot vouch
    // for it (`asked_inside`).
    let (own, _) = bring_back(file, config, locks, paths, id, state, false).await;
    let others = bring_back_others_at_close(file, config, locks, paths, id, state).await;
    let brought: Vec<Brought> = std::iter::once(own).chain(others).collect();
    for (at, asked) in order.iter().enumerate() {
        // A repository with no way back of its own counts as one that failed.
        let not_copied = brought.get(at).is_none_or(|b| *b == Brought::NotCopied);
        let answer = asked_inside(file, config, &state.name, (asked, not_copied), until).await;
        if answer != Undelivered::Nothing {
            return answer;
        }
    }
    Undelivered::Nothing
}

/// Asks the agent's sandbox whether it holds work this computer lacks, as a
/// close does before the agent is closed: the sandbox is started, the
/// branch brought here and then each other repository's
/// (`bring_back_others_at_close`: no sentence said, each `remade` kept),
/// then each copy asked (`asked_inside`), the agent's own first, against
/// that repository's branch on this computer: its changes that are not
/// committed, its head and its branch's tip inside, and every ref under
/// `refs/sandboxes/<name>/` there (no way back rewinds one: it keeps what it
/// would rewind). A way back that failed holds only a copy that cannot vouch
/// for it. The first copy that holds work decides the answer; the agent's own
/// says today's sentences and another names its copy. The sandbox is always
/// stopped again when the question started it. A sandbox sbx no longer has is
/// answered from the refs fetched from it, in every repository in the same
/// order. A file that is missing, does not read or names another sandbox, a
/// step that fails, and a time-out, all give [`CANNOT_ASK`]; a folder agent
/// holds nothing, and no call is made for it. Other branches, stashes and
/// tags inside are not asked about.
///
/// One deadline bounds it all: now plus [`SbxConfig::undelivered_for`] (20 s
/// in production). Each step is given what is left of it (the repository
/// lock's wait, the start's call, each call inside, which also has at most
/// [`SbxConfig::asked_call_for`]: 10 s in production), the ways back are cut
/// by it, and a step with nothing left is not made: the question answers
/// [`CANNOT_ASK`] having started and stopped nothing it has not made. The one
/// exception is the stop of a sandbox the question started: it is never
/// skipped for lack of time, and, as nothing is shutting down, it is an
/// ordinary sbx call: it is given what is left of the deadline or
/// [`SBX_CALL_FOR`] (30 s), whichever is more, for its wait for the
/// repository's lock and its call together. So the longest a close waits for
/// this answer is `undelivered_for` plus `SBX_CALL_FOR`: 50 s in production.
/// A start the question's own bound cuts counts as a start (only an exit sbx
/// answered says it did not), so it is stopped too. A stop that is not made
/// is logged by agent id and left to the sweep.
pub async fn undelivered(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
) -> Undelivered {
    let Some(mut state) = state::read(paths, id).await else {
        return cannot_ask();
    };
    if state.repository.is_none() || state.branch.is_none() {
        return Undelivered::Nothing;
    }
    if !is_the_agents(config, id, &state) {
        return cannot_ask();
    }
    let started = AtomicBool::new(false);
    let until = Instant::now() + config.undelivered_for;
    let answer = tokio::time::timeout_at(
        until,
        ask(
            file,
            config,
            locks,
            paths,
            id,
            &mut state,
            (&started, until),
        ),
    )
    .await
    .unwrap_or_else(|_| cannot_ask());
    if started.load(Ordering::SeqCst) {
        stop_after_question(file, config, locks, &state, id, until).await;
    }
    answer
}

/// The stop of a sandbox the question started. Never skipped for lack of
/// time: it has what is left before `until` or an ordinary call's bound,
/// whichever is more. A stop that is not made is logged by agent id, and why.
async fn stop_after_question(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    state: &AgentFile,
    id: AgentId,
    until: Instant,
) {
    let stop_until = until.max(Instant::now() + SBX_CALL_FOR);
    let stop = stop_args(&state.name);
    let why = match locked_call_until(file, config, locks, state, stop, stop_until).await {
        LockedUntil::Answered(true) => return,
        LockedUntil::Answered(false) => "sbx did not stop it",
        LockedUntil::Busy => "its repository was busy",
        LockedUntil::NoTimeLeft => "no time was left",
    };
    tracing::warn!(agent_id = %id, why, "an agent's sandbox was not stopped after the close's question");
}

/// A kept agent's sandbox, after a daemon that stopped before it could clean
/// up: when its file says a secret may be held, the key and the placeholders
/// are removed (sbx stops using them from a stopped sandbox too, so nothing is
/// started for it); then the sandbox is stopped. Any exit of a stop is
/// accepted. A repository that stays busy leaves the sandbox running until
/// the next start.
async fn clear_kept(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    id: AgentId,
    mut state: AgentFile,
) {
    if !is_the_agents(config, id, &state) {
        return left(id, "its file names another sandbox");
    }
    let removed = state.secrets_held
        && remove_secrets(file, config, &state.name, &state.placeholders, None).await;
    let stop = locked_call(file, config, locks, &state, stop_args(&state.name)).await;
    if matches!(stop, LockedUntil::Busy | LockedUntil::NoTimeLeft) {
        left(id, "its repository was busy, so it was not stopped");
    }
    if removed {
        forget_secrets(&mut state);
        if state::write(paths, id, &state).await.is_err() {
            left(id, "its file could not be written");
        }
    }
}

/// Logs by agent id that something of an agent's sandbox was left as it is.
fn left(id: AgentId, why: &'static str) {
    tracing::warn!(agent_id = %id, why, "an agent's sandbox was left as it is");
}

/// Removes the empty `<home>/sandboxes/<agent id>/` folder of each agent that
/// is neither kept nor has a file; a folder that holds anything stays.
async fn remove_orphan_folders(paths: &Paths, keep: &[AgentId]) {
    let Ok(mut entries) = tokio::fs::read_dir(paths.sandboxes_dir()).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<AgentId>().ok())
        else {
            continue;
        };
        let is_folder = entry.file_type().await.is_ok_and(|kind| kind.is_dir());
        let has_file = tokio::fs::symlink_metadata(state::file_of(paths, id))
            .await
            .is_ok();
        if is_folder && !keep.contains(&id) && !has_file {
            // Fails for a folder that is not empty, which stays.
            let folder: PathBuf = entry.path();
            let _ = tokio::fs::remove_dir(folder).await;
        }
    }
}

/// The start sweep: every agent's file that reads, in agent id order. Each
/// agent not in `keep` has its sandbox removed with the refs fetched from it
/// ([`remove_sandbox`], which waits for a repository's lock as long as the
/// configuration says); one whose lock was not had or whose removal was
/// refused keeps its file for the next start. Then each kept agent's sandbox
/// is cleared ([`clear_kept`]). A file that does not read is logged by agent
/// id and left, and so is its sandbox. Last, the empty folder of an agent that
/// is neither kept nor has a file is removed. Logs by agent id and outcome
/// only; never fails.
pub async fn sweep(
    file: &Path,
    config: &SbxConfig,
    locks: &RepoLocks,
    paths: &Paths,
    keep: &[AgentId],
) {
    for id in state::unreadable(paths).await {
        tracing::warn!(agent_id = %id, "an agent's sandbox file does not read: it was left, and its sandbox was not swept");
    }
    let (kept, gone): (Vec<_>, Vec<_>) = state::every(paths)
        .await
        .into_iter()
        .partition(|(id, _)| keep.contains(id));
    for (id, _) in gone {
        sweep_one(file, config, locks, id).await;
    }
    for (id, state) in kept {
        clear_kept(file, config, locks, paths, id, state).await;
    }
    remove_orphan_folders(paths, keep).await;
}

/// Removes the sandbox of one agent that is gone, logged by agent id.
async fn sweep_one(file: &Path, config: &SbxConfig, locks: &RepoLocks, id: AgentId) {
    if remove_sandbox(file, config, locks, id).await.is_ok() {
        tracing::info!(agent_id = %id, "an agent's sandbox was swept");
    } else {
        left(id, "its removal was refused");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "sa-000000-000000000000";

    #[test]
    fn held_sentences_name_the_ref_that_stays() {
        assert_eq!(
            held_commits("agent/a", NAME),
            "This agent's sandbox holds commits that are not on this computer's agent/a. They are under refs/sandboxes/sa-000000-000000000000/agent/a until the agent is closed. Close it and discard them only if you do not need them."
        );
        assert_eq!(
            held_not_copied("agent/a"),
            "This agent's sandbox holds commits that are not on this computer's agent/a, and they could not be copied here. Close it and discard them only if you do not need them."
        );
        assert_eq!(
            HELD_UNCOMMITTED,
            "This agent's sandbox holds changes that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them."
        );
        // A branch that looks like a placeholder is said as it is.
        assert!(held_not_copied("{x}").contains("computer's {x},"));
    }

    #[test]
    fn held_sentences_of_another_repository_name_it() {
        assert_eq!(
            held_uncommitted_in("shop-api"),
            "This agent's sandbox holds changes in shop-api that are not committed, and they are lost when it is closed. Send it a message to commit them, or close it and discard them."
        );
        assert_eq!(
            held_commits_in("agent/a", "shop-api", NAME),
            "This agent's sandbox holds commits in shop-api that are not on this computer's agent/a. They are under refs/sandboxes/sa-000000-000000000000/agent/a there until the agent is closed. Close it and discard them only if you do not need them."
        );
        assert_eq!(
            held_not_copied_in("agent/a", "shop-api"),
            "This agent's sandbox holds commits in shop-api that are not on this computer's agent/a, and they could not be copied here. Close it and discard them only if you do not need them."
        );
    }

    #[test]
    fn the_production_bound_of_the_question_is_twenty_seconds() {
        assert_eq!(UNDELIVERED_FOR, Duration::from_secs(20));
    }
}
