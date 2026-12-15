//! An agent's set of working copies: deciding a chat agent's set, making
//! each copy one repository at a time, saving the agent with its session and
//! its copies in one transaction, and taking back what a creation made when
//! it cannot be made whole.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use smithagents_core::agent::AgentCopy;
use smithagents_core::ids::{WorkSessionId, WorkingCopyId};

use super::agents::agent_branch;
use super::containers::Making;
use super::*;
use crate::brief::{session_append, CopyLine, SetBrief};
use crate::feedback::{readable_meta_repo, ReadMeta};
use crate::store::{CopyRow, NewCopy, UnitKey};
use crate::working_copies::{
    branch_taken, copy_failed, copy_names, in_the_way, session_members, unusable, Member, Unusable,
};

/// Where a copy of the set is, or will be.
pub(crate) enum CopyPlace {
    /// A copy made by this creation, on the unit's branch made from its
    /// `start`.
    New,
}

/// One repository of a set, decided and checked.
pub(crate) struct Planned {
    pub repo: Repo,
    /// Its copy's folder name in the unit's `worktree/` folder.
    pub name: String,
    /// The branch its changes are counted against (the row's `base`).
    pub base: String,
    /// What a new copy is cut from: a commit, `refs/heads/<base>`, or the default branch.
    pub start: String,
    pub checkout: git::Checkout,
    pub place: CopyPlace,
    /// A git error while this copy is made passes through as `ServiceError::Git`, as a single
    /// worktree's did: the primary of an agent made from a branch, or of an intent with a base branch.
    pub git_error_passes: bool,
}

/// A set decided and checked before anything is made: its members in the
/// set's order, the primary first.
pub(crate) struct SetPlan {
    /// The unit the set is made in; `None`: a new session.
    pub unit: Option<UnitKey>,
    /// The unit's branch; `None`: the agent's own ([`agent_branch`]).
    pub branch: Option<String>,
    pub members: Vec<Planned>,
    /// Live copies of the unit outside the set: kept, and named.
    pub outside: Vec<CopyRow>,
    /// META's copy name when it is in the set and is not the primary.
    pub meta: Option<String>,
    /// How many of the runtime's repositories have no copy, past the most a
    /// set holds.
    pub left_out: usize,
}

impl SetPlan {
    /// The brief's view of the set once its branch is known: every live copy, the set's first.
    pub(crate) fn brief(&self, branch: &str) -> SetBrief {
        let members = self.members.iter().map(|m| CopyLine {
            name: m.name.clone(),
            branch: branch.to_owned(),
            base: m.base.clone(),
        });
        let outside = self.outside.iter().map(|c| CopyLine {
            name: c.name.clone(),
            branch: c.branch.clone(),
            base: c.base.clone(),
        });
        SetBrief {
            copies: members.chain(outside).collect(),
            meta: self.meta.clone(),
            left_out: self.left_out,
        }
    }
}

/// What a creation holds from its reservation on: the agent's name, colour
/// and id (kept from every other choice until it is dropped), its unit, its
/// branch and the unit's `worktree/` folder.
struct Held {
    _making: Making,
    id: AgentId,
    name: String,
    color: AgentColor,
    unit: UnitKey,
    branch: String,
    worktree: PathBuf,
}

/// A copy this creation made.
struct Made {
    /// Its member's place in the set.
    at: usize,
    place: PathBuf,
    /// Its entry in the repository's git folder, read once it was made.
    git_entry: Option<String>,
    /// The commit its branch pointed at once it was made; `None` when it
    /// could not be read, and the branch is then kept by a take-back.
    made_at: Option<String>,
}

impl AgentService {
    /// A chat agent of `repo` (with source control, no sandbox) in a set of every repository
    /// of this runtime that can join it.
    ///
    /// The usable ones have source control and a folder at their path, in
    /// the order they were added: `repo` first, then the others that can
    /// join ([`Self::joinable`]), at most
    /// [`MAX_SET_COPIES`](smithagents_core::agent::MAX_SET_COPIES) (the
    /// runtime's META among them, which a row that cannot be read, or a
    /// META left out, leaves unnamed). A repository whose row cannot be read
    /// is left out, and fails nothing. Each copy is cut from its
    /// repository's default branch, but with `commit` the primary's, from
    /// that commit in a checkout that runs nothing of the content
    /// ([`git::Checkout::Untrusted`]), whose git errors pass through as a
    /// single worktree's did. `repo` is never left out: its own trouble
    /// refuses the agent.
    ///
    /// # Errors
    ///
    /// The store's; as [`Self::make_set_agent`].
    pub(super) async fn create_session_set_agent(
        &self,
        repo: Repo,
        opts: CreateAgentOptions,
        commit: Option<String>,
    ) -> Result<Agent, ServiceError> {
        let store = &self.inner.store;
        let read = store.readable_repos().await?;
        let meta = match readable_meta_repo(store, &read).await? {
            ReadMeta::Known(meta) => meta,
            ReadMeta::Unreadable => None,
        };
        let mut usable = Vec::new();
        for other in read.repos {
            if !other.is_plain() && is_folder(&other.path).await {
                usable.push(other);
            }
        }
        let usable = self.joinable(repo.id, usable).await?;
        let (members, left_out) = session_members(repo, usable, meta);
        let names = copy_names(&members, &HashMap::new());
        let meta = members
            .iter()
            .zip(&names)
            .find(|(m, _)| m.meta && !m.primary)
            .map(|(_, name)| name.clone());
        let members = members
            .into_iter()
            .zip(names)
            .map(|(member, name)| session_copy(member, name, commit.as_deref()))
            .collect();
        let plan = SetPlan {
            unit: None,
            branch: None,
            members,
            outside: Vec::new(),
            meta,
            left_out,
        };
        self.make_set_agent(plan, opts).await
    }

    /// The repositories of `usable` that can join the set of a chat agent of
    /// `primary`, in their order. Every one but `primary` is first put to the
    /// sandboxed folder agents' test, under the creation lock and before any
    /// other git touches it, and is left out when that test refuses it; then,
    /// with the lock given back, it is left out when git says its default
    /// branch names no commit (a repository with no commit yet, a default
    /// renamed). Any other answer of git (a time-out, git missing, a name
    /// git may not be given) keeps it: its copy is then made, or refused, as
    /// any other. Each one left out is logged once, by its id and a fixed
    /// class. The set's own checks still refuse a repository that a
    /// sandboxed folder agent opened since holds.
    ///
    /// # Errors
    ///
    /// The store's.
    async fn joinable(
        &self,
        primary: RepoId,
        usable: Vec<Repo>,
    ) -> Result<Vec<Repo>, ServiceError> {
        let unheld = self.not_under_folder_agents(primary, usable).await?;
        let mut joinable = Vec::with_capacity(unheld.len());
        for repo in unheld {
            if repo.id != primary && names_no_commit(&repo).await {
                LeftOut::NoCommit.log(repo.id);
                continue;
            }
            joinable.push(repo);
        }
        Ok(joinable)
    }

    /// `repos` but those, other than `primary`, the sandboxed folder agents'
    /// test refuses (an open one holds one of their git folders, or they
    /// could not be checked against it), under the creation lock as the
    /// test asks, which is held for these tests alone.
    async fn not_under_folder_agents(
        &self,
        primary: RepoId,
        repos: Vec<Repo>,
    ) -> Result<Vec<Repo>, ServiceError> {
        let store = &self.inner.store;
        self.inner
            .repo_coord
            .with_create_lock(|| async move {
                let mut kept = Vec::with_capacity(repos.len());
                for repo in repos {
                    if repo.id != primary {
                        let tested = crate::repo_coord::refuse_repo_under_folder_agents(
                            store,
                            Some(repo.id),
                            &repo.path,
                            crate::repo_coord::GIT_FOLDER_OPEN,
                            crate::repo_coord::COULD_NOT_CHECK,
                        )
                        .await;
                        match tested {
                            Ok(()) => {}
                            Err(ServiceError::Sandbox(_)) => {
                                LeftOut::FolderAgent.log(repo.id);
                                continue;
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    kept.push(repo);
                }
                Ok(kept)
            })
            .await
    }

    /// Reserves the agent's name and colour, makes the plan's new copies one repository at a
    /// time, and saves the agent, its session and its copies in one transaction; on a failure
    /// from the making on, takes back what it made.
    ///
    /// The repositories are checked (each read again, with source control,
    /// its folder there, and no sandboxed folder agent holding its git
    /// folders) under the creation lock when the name is reserved and again
    /// just before the rows are saved. No copy is made under the creation
    /// lock, and each under its own repository's git lock alone. What is
    /// taken back, after the creation lock is dropped and newest first, is
    /// only what this call made: each copy (its folder whole, then its
    /// branch while it still points at the commit it was made at), then the
    /// unit's `worktree/` folder and the unit's folder while they are empty.
    ///
    /// # Errors
    ///
    /// A set's refusals ([`ServiceError::Set`]): `repository_unusable`,
    /// `worktree_exists`, `branch_exists` and `git_error`, each logged by its
    /// code and the git error's; a git error of a copy whose errors pass
    /// through, as git gave it; the sandboxed folder agents' refusal; the
    /// store's.
    pub(crate) async fn make_set_agent(
        &self,
        plan: SetPlan,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        let held = self.reserve_set_agent(&plan).await?;
        let mut made = Vec::new();
        let mut saved = false;
        let created = self
            .make_and_save(&plan, &opts, &held, &mut made, &mut saved)
            .await;
        // Once the rows are saved, the copies are the agent's whatever
        // happens after.
        if created.is_err() && !saved {
            self.take_back_set(&plan, &held, &made).await;
        }
        created
    }

    /// What [`Self::make_set_agent`] does once the name is held: the unit's
    /// folders, each new copy in the set's order, then the agent saved.
    /// `saved` is set once the rows are stored.
    async fn make_and_save(
        &self,
        plan: &SetPlan,
        opts: &CreateAgentOptions,
        held: &Held,
        made: &mut Vec<Made>,
        saved: &mut bool,
    ) -> Result<Agent, ServiceError> {
        self.make_unit_folders(plan, held).await?;
        for (at, member) in plan.members.iter().enumerate() {
            match member.place {
                CopyPlace::New => self.make_copy(member, at, held, made).await?,
            }
        }
        self.save_set_agent(plan, opts, held, made, saved).await
    }

    /// Under the creation lock: the repositories checked, then the name,
    /// colour and id chosen and held, the unit (the plan's, or a new
    /// session) and its branch (the plan's, or the agent's own).
    async fn reserve_set_agent(&self, plan: &SetPlan) -> Result<Held, ServiceError> {
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                self.check_set_repos(&plan.members).await?;
                let open = self.inner.store.list_agents(false).await?;
                let (names, colors) = self.inner.taken(&open);
                let name = next_agent_name(&PLANETS, &names);
                let color = next_color(&colors);
                let id = AgentId::new();
                let making = Making::reserve(&self.inner, id, name.clone(), color);
                let unit = plan
                    .unit
                    .unwrap_or_else(|| UnitKey::Session(WorkSessionId::new()));
                let branch = plan
                    .branch
                    .clone()
                    .unwrap_or_else(|| agent_branch(&name, id));
                Ok(Held {
                    _making: making,
                    id,
                    name,
                    color,
                    unit,
                    worktree: self.inner.paths.unit_worktree_dir(&unit),
                    branch,
                })
            })
            .await
    }

    /// Each member's repository read again: gone, without source control or
    /// with no folder at its path is `repository_unusable`; then refused
    /// while an open sandboxed folder agent holds one of its git folders.
    /// The caller holds the creation lock.
    async fn check_set_repos(&self, members: &[Planned]) -> Result<(), ServiceError> {
        let store = &self.inner.store;
        for member in members {
            let why = match store.get_repo(member.repo.id).await? {
                None => Some(Unusable::NotOnThisRuntime),
                Some(repo) if repo.is_plain() => Some(Unusable::NoSourceControl),
                Some(repo) if !is_folder(&repo.path).await => Some(Unusable::FolderGone),
                Some(_) => None,
            };
            if let Some(why) = why {
                let refused = ServiceError::Set(unusable(Some(&member.name), why));
                tracing::debug!("{}", refused.logged());
                return Err(refused);
            }
            crate::repo_coord::refuse_repo_under_folder_agents(
                store,
                Some(member.repo.id),
                &member.repo.path,
                crate::repo_coord::GIT_FOLDER_OPEN,
                crate::repo_coord::COULD_NOT_CHECK,
            )
            .await?;
        }
        Ok(())
    }

    /// The unit's folder and its `worktree/`, made where they are missing.
    /// Either one there that is not a folder (a file, a link) is in the way
    /// of the set's first copy.
    async fn make_unit_folders(&self, plan: &SetPlan, held: &Held) -> Result<(), ServiceError> {
        let unit_dir = self.inner.paths.unit_dir(&held.unit);
        let made = tokio::fs::create_dir_all(&held.worktree).await;
        for dir in [unit_dir.as_path(), held.worktree.as_path()] {
            match tokio::fs::symlink_metadata(dir).await {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    let first = plan.members.first().map_or("", |m| m.name.as_str());
                    let refused = ServiceError::Set(in_the_way(first, &held.unit, first));
                    tracing::debug!(agent_id = %held.id, "{}", refused.logged());
                    return Err(refused);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(GitError::Io(e).into()),
            }
        }
        made.map_err(|e| GitError::Io(e).into())
    }

    /// Makes `member`'s new copy in the unit's `worktree/` folder, under its
    /// repository's git lock alone, and reads its git entry; a copy made is
    /// added to `made` before its entry is read.
    ///
    /// git makes a `-b` add's branch before it registers the copy, and keeps
    /// it when the add then fails: that branch is deleted under the same
    /// lock while it still points at the commit `start` named just before
    /// the add, after any failure but a time-out (which takes back what it
    /// made) and a branch that was there before. A copy made keeps the
    /// commit its branch points at, read just after the add, for the
    /// take-back's compare. A place whose folder is gone while git still has
    /// it registered has that one registration removed first.
    ///
    /// The repository's git lock is held for this copy alone and given back
    /// before the next copy's is taken: a set's making never holds two
    /// repositories' locks at once, so two makings never wait on each other.
    async fn make_copy(
        &self,
        member: &Planned,
        at: usize,
        held: &Held,
        made: &mut Vec<Made>,
    ) -> Result<(), ServiceError> {
        let place = held.worktree.join(&member.name);
        let repo = member.repo.path.as_path();
        let _git = self.inner.repo_coord.git_lock_of(&member.repo).await;
        forget_stale_registration(repo, &place, held.id).await;
        let start_was = git::rev_parse(repo, &member.start).await.ok().flatten();
        let added =
            git::create_worktree_at(repo, &place, &held.branch, &member.start, member.checkout)
                .await;
        if let Err(e) = added {
            if let Some(commit) = start_was.as_deref() {
                if !matches!(e, GitError::TimedOut | GitError::BranchExists(_)) {
                    delete_branch_still_at(repo, &held.branch, commit, held.id).await;
                }
            }
            return Err(copy_refused(member, held, e));
        }
        let made_at = tip_of_new_branch(repo, &held.branch, held.id).await;
        let entry = git::worktree_entry_of(repo, &place).await;
        let (git_entry, unread) = match entry {
            Ok(entry) => (entry, None),
            Err(e) => (None, Some(e)),
        };
        made.push(Made {
            at,
            place,
            git_entry,
            made_at,
        });
        match unread {
            Some(e) => Err(copy_refused(member, held, e)),
            None => Ok(()),
        }
    }

    /// Under the creation lock: the repositories checked again, then the
    /// agent saved with its system append, its session and a row for each
    /// copy made, in one transaction, and published. A failure returns out
    /// of the lock, and nothing is taken back under it.
    async fn save_set_agent(
        &self,
        plan: &SetPlan,
        opts: &CreateAgentOptions,
        held: &Held,
        made: &[Made],
        saved: &mut bool,
    ) -> Result<Agent, ServiceError> {
        let Some(primary) = plan.members.first() else {
            return Err(ServiceError::RepoNotFound);
        };
        let rows: Vec<NewCopy> = made
            .iter()
            .filter_map(|copy| new_row(plan, held, copy))
            .collect();
        let session = match held.unit {
            UnitKey::Session(id) => Some(id),
            UnitKey::Intent(_) => None,
        };
        let append = match session {
            Some(_) => Some(session_append(&plan.brief(&held.branch))),
            None => opts.system_prompt_append.clone(),
        };
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                self.check_set_repos(&plan.members).await?;
                let agent = Agent {
                    id: held.id,
                    name: held.name.clone(),
                    color: held.color,
                    repo_id: primary.repo.id,
                    isolation: Isolation::Worktree,
                    worktree_path: held.worktree.clone(),
                    branch: Some(held.branch.clone()),
                    harness_session_id: None,
                    state: AgentState::Idle,
                    created_at: Utc::now(),
                    closed_at: None,
                    intent_id: opts.intent_id,
                    program: opts.program,
                    delivery: None,
                    sandbox: None,
                    model: None,
                    effort: None,
                    work_session_id: session,
                    working_copies: Vec::new(),
                    has_set: true,
                };
                self.inner
                    .store
                    .insert_agent_with_copies(&agent, append.as_deref(), &rows, &[])
                    .await?;
                *saved = true;
                let held_copies = rows.iter().map(copy_of_row).collect();
                Ok(self.publish_created(agent, held_copies).await)
            })
            .await
    }

    /// Takes back, newest first, each copy this creation made, under its
    /// repository's git lock alone: its folder whole and its registration,
    /// then its branch while it still points at the commit it was made at. A
    /// copy that cannot be removed keeps its branch. Then the unit's
    /// `worktree/` folder and the unit's folder, each only when empty. Logs
    /// codes only.
    async fn take_back_set(&self, plan: &SetPlan, held: &Held, made: &[Made]) {
        for copy in made.iter().rev() {
            let Some(member) = plan.members.get(copy.at) else {
                continue;
            };
            let repo = member.repo.path.as_path();
            let _git = self.inner.repo_coord.git_lock_of(&member.repo).await;
            if let Err(e) = git::remove_worktree_at(repo, &copy.place).await {
                // Its branch is still checked out there, so it stays too.
                let logged = ServiceError::Git(e).logged().into_owned();
                tracing::warn!(agent_id = %held.id, "a working copy of a set that was not saved could not be removed: {logged}");
                continue;
            }
            if let Some(commit) = copy.made_at.as_deref() {
                delete_branch_still_at(repo, &held.branch, commit, held.id).await;
            }
        }
        // Never recursive: a folder that holds anything stays.
        let _ = tokio::fs::remove_dir(&held.worktree).await;
        let _ = tokio::fs::remove_dir(self.inner.paths.unit_dir(&held.unit)).await;
    }
}

/// `member` of a session's set, named `name`, as a new copy: cut from its
/// repository's default branch, which its changes are counted against; but
/// the primary's, with `commit`, from that commit in an untrusted checkout,
/// its git errors passing through.
fn session_copy(member: Member, name: String, commit: Option<&str>) -> Planned {
    let base = crate::hosts::base_branch_of(None, &member.repo);
    let from_commit = commit.filter(|_| member.primary);
    Planned {
        start: from_commit.map_or_else(|| base.clone(), str::to_owned),
        checkout: if from_commit.is_some() {
            git::Checkout::Untrusted
        } else {
            git::Checkout::Configured
        },
        git_error_passes: from_commit.is_some(),
        place: CopyPlace::New,
        repo: member.repo,
        name,
        base,
    }
}

/// Why a repository of the runtime is left out of a chat agent's set.
#[derive(Clone, Copy)]
enum LeftOut {
    /// The sandboxed folder agents' test refused it.
    FolderAgent,
    /// git says its default branch names no commit.
    NoCommit,
}

impl LeftOut {
    fn class(self) -> &'static str {
        match self {
            Self::FolderAgent => "folder_agent",
            Self::NoCommit => "no_commit",
        }
    }

    /// Logs that the repository `id` is left out, by its id and this class:
    /// never its folder or git's words.
    fn log(self, id: RepoId) {
        tracing::info!(
            repo_id = %id,
            class = self.class(),
            "a repository is left out of a new chat agent's set"
        );
    }
}

/// Whether git says the default branch of `repo`, which has source
/// control, names no commit (`Ok(None)` of [`git::rev_parse`]); any error
/// is not that. The same read [`AgentService::make_copy`] makes of a
/// member's start, through git's isolated settings: it takes no lock, runs
/// no hook, filter or file-system monitor, and changes nothing.
async fn names_no_commit(repo: &Repo) -> bool {
    let start = crate::hosts::base_branch_of(None, repo);
    matches!(git::rev_parse(&repo.path, &start).await, Ok(None))
}

/// Whether a folder is at `path` (a link to one counts).
async fn is_folder(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .is_ok_and(|meta| meta.is_dir())
}

/// The row of `copy`, made by this creation, in `held`'s unit.
fn new_row(plan: &SetPlan, held: &Held, copy: &Made) -> Option<NewCopy> {
    let member = plan.members.get(copy.at)?;
    Some(NewCopy {
        id: WorkingCopyId::new(),
        repo_id: member.repo.id,
        name: member.name.clone(),
        path: copy.place.clone(),
        branch: held.branch.clone(),
        base: member.base.clone(),
        git_entry: copy.git_entry.clone(),
        ord: i64::try_from(copy.at).unwrap_or(i64::MAX),
    })
}

/// The wire's entry of a copy stored from `row`.
fn copy_of_row(row: &NewCopy) -> AgentCopy {
    AgentCopy {
        repo_id: row.repo_id,
        name: row.name.clone(),
        branch: Some(row.branch.clone()),
        base: Some(row.base.clone()),
    }
}

/// `e`, met while `member`'s copy was made, as the set's refusal: a taken
/// place is `in_the_way`, a taken branch `branch_taken`, any other failure
/// `copy_failed`, logged by the agent's id, the refusal's code and the git
/// error's code, never git's words or a path. A copy whose git errors pass
/// through answers `e` as it is, unlogged here.
fn copy_refused(member: &Planned, held: &Held, e: GitError) -> ServiceError {
    if member.git_error_passes {
        return ServiceError::Git(e);
    }
    let refusal = match &e {
        GitError::WorktreeExists(_) => in_the_way(&member.name, &held.unit, &member.name),
        GitError::BranchExists(_) => branch_taken(&member.name, &held.branch),
        _ => copy_failed(&member.name),
    };
    let git = ServiceError::Git(e);
    let refused = ServiceError::Set(refusal);
    tracing::warn!(
        agent_id = %held.id,
        "a working copy could not be made: {}, {}",
        refused.logged(),
        git.logged()
    );
    refused
}

/// Deletes `branch` in `repo`, made by the creation of the agent `agent_id`
/// at `commit`, only while it still points there: a branch that moved (on,
/// or back) or is gone is kept, and nothing is logged of it. The delete is
/// git's own compare (`update-ref -d <ref> <commit>`), never a forced one.
/// Logs codes only. The caller holds the repository's git lock.
pub(super) async fn delete_branch_still_at(
    repo: &Path,
    branch: &str,
    commit: &str,
    agent_id: AgentId,
) {
    let deleted = match git::rev_parse(repo, &format!("refs/heads/{branch}")).await {
        Ok(Some(tip)) if tip == commit => git::delete_branch_at(repo, branch, commit).await,
        Ok(_) => return,
        Err(e) => Err(e),
    };
    if let Err(e) = deleted {
        let logged = ServiceError::Git(e).logged().into_owned();
        tracing::warn!(%agent_id, "the branch of a working copy that was not saved could not be deleted: {logged}");
    }
}

/// The commit `branch` points at in `repo`, just made there by the creation
/// of the agent `agent_id`: what a take-back compares before it deletes the
/// branch. `None` when the branch is not there, and when git fails, which
/// is logged by its code. The caller holds the repository's git lock.
async fn tip_of_new_branch(repo: &Path, branch: &str, agent_id: AgentId) -> Option<String> {
    match git::rev_parse(repo, &format!("refs/heads/{branch}")).await {
        Ok(tip) => tip,
        Err(e) => {
            let logged = ServiceError::Git(e).logged().into_owned();
            tracing::warn!(%agent_id, "the commit a working copy's branch was made at could not be read, so a take-back keeps the branch: {logged}");
            None
        }
    }
}

/// Removes the one registration git keeps for `place` when nothing is on
/// disk there (its folder was deleted, and git was not told): git would
/// otherwise refuse to make a copy at a place that is free. Never `prune`,
/// which would drop every worktree whose folder is missing. Best effort:
/// a failure to list or remove is logged by its code, each in its own
/// sentence, for the creation of the agent `agent_id`, and the add then
/// refuses as git does. The caller holds the repository's git lock.
async fn forget_stale_registration(repo: &Path, place: &Path, agent_id: AgentId) {
    if !matches!(tokio::fs::symlink_metadata(place).await, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return;
    }
    let listed = match git::list_worktrees(repo).await {
        Ok(listed) => listed,
        Err(e) => {
            let logged = ServiceError::Git(e).logged().into_owned();
            tracing::warn!(%agent_id, "the worktrees of a repository could not be listed to free a working copy's place: {logged}");
            return;
        }
    };
    let Some(here) = canonical_place(place).await else {
        return;
    };
    for entry in listed {
        if canonical_place(&entry.path).await.as_ref() == Some(&here) {
            if let Err(e) = git::remove_worktree_at(repo, &entry.path).await {
                stale_registration_stays(agent_id, e);
            }
        }
    }
}

/// Logs by its code `e`, git's failure to remove the stale registration at
/// a working copy's place, for the creation of the agent `agent_id`.
fn stale_registration_stays(agent_id: AgentId, e: GitError) {
    let logged = ServiceError::Git(e).logged().into_owned();
    tracing::warn!(%agent_id, "a stale registration at a working copy's place could not be removed: {logged}");
}

/// `path` with its parent folder made canonical and its last name kept:
/// the same place however its folders were spelled (a link among them),
/// though nothing is there.
async fn canonical_place(path: &Path) -> Option<PathBuf> {
    let parent = tokio::fs::canonicalize(path.parent()?).await.ok()?;
    Some(parent.join(path.file_name()?))
}
