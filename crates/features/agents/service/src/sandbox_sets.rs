//! A Docker Sandboxes worktree agent with a set: each repository of the set
//! is cloned inside its sandbox, so nothing of the set is made on this
//! computer but each repository's branch and the agent's empty folder. Its
//! rows have no path and no git entry.

use chrono::Utc;
use helmsmith_protocol::agent::{Agent, AgentState, Isolation, MAX_BRANCH_BYTES};
use helmsmith_protocol::ids::WorkingCopyId;
use helmsmith_protocol::intent::Intent;
use helmsmith_protocol::sandbox::SandboxKind;

use super::agents::{opts_allow_a_session_set, works_in_a_session_set};
use super::containers::DAEMON_STOPPING;
use super::sandboxes::{
    left_to_the_sweep, not_available, prepare_sandbox, sandboxed_join_failed, NewSandbox,
};
use super::set_brief::sandbox_session_append;
use super::sets::{
    copies_once_saved, copy_refused, is_folder, members_of, plan_failed, stored_names, CopyPlace,
    Cut, Held, IntentCopy, PlanGit, Planned, SetPlan,
};
use super::{AgentService, CreateAgentOptions, FromCommit, ServiceError};
use crate::rows::working_copies::{NewCopy, WorkingCopyRows};
use crate::working_copies::{
    boxed_unit_refused, copy_names, sandbox_copy_name_refused, sandbox_over_host_copies, UnitKind,
};
use helmsmith_isolation_service::sandbox::service::does_not_guard;
use helmsmith_isolation_service::sandbox::{OtherRepo, SandboxCode, SandboxRefusal};
use helmsmith_kernel::git::{self, GitError, HostGit, Unguarded};
use helmsmith_kernel::paths::{ensure_private_dir, UnitKey};
use helmsmith_repositories_service::rows::repos::RepoRows;

/// A branch a Docker Sandboxes set's making made on this computer: the
/// member it was made in (its place in the set) and the commit it was made at.
struct MadeBranch {
    at: usize,
    commit: String,
}

impl AgentService {
    /// The set of a Docker Sandboxes start of `intent`: as `plan_intent_set`, but nothing of
    /// this computer is a copy's place: a live row whose folder is here refuses
    /// (`sandbox_over_host_copies`, or `boxed_unit_refused` when a Strands Box agent with a set
    /// worked on the unit); any other live row is made again (`Remake`); each member is
    /// `Cut::OnBranch` when this computer has the unit's branch, else `Cut::FromStart`. A copy
    /// name with `:` refuses (`sandbox_copy_name_refused`) before git runs. Every read of git
    /// is the guarded git's ([`PlanGit::Guarded`]), as the making's.
    ///
    /// `None`: the set would hold the primary alone, and the start is a sandbox's own copy
    /// as before sets. An intent that names no other repository, on a runtime whose META is
    /// none, its own repository, or one that cannot join ([`Self::set_may_hold_others`]), is
    /// that before anything is planned: nothing of the planning runs, and none of its
    /// refusals can stop the start. One whose META drops out of the set between that check
    /// and the planning is that once its members are read.
    ///
    /// # Errors
    ///
    /// As `plan_intent_set`, and those two refusals.
    pub async fn plan_sandbox_intent_set(
        &self,
        intent: &Intent,
        primary: &helmsmith_protocol::agent::Repo,
        base: Option<&str>,
    ) -> Result<Option<SetPlan>, ServiceError> {
        if !self.set_may_hold_others(intent).await {
            return Ok(None);
        }
        let guarded = PlanGit::Guarded;
        let unit = UnitKey::Intent(intent.id);
        let (members, meta_id) = self.intent_set_members(intent, primary, guarded).await?;
        if members.len() < 2 {
            return Ok(None);
        }
        let rows = self.inner.store.copies_of_unit(unit).await?;
        let names = copy_names(&members, &stored_names(&rows));
        refuse_colon_names(names.iter().map(String::as_str))?;
        let pairs: Vec<(&str, &helmsmith_protocol::agent::Repo)> = members
            .iter()
            .zip(&names)
            .map(|(member, name)| (name.as_str(), &member.repo))
            .collect();
        self.inner
            .repo_coord
            .with_create_lock(|| self.check_set_repos(UnitKind::Intent, &pairs))
            .await?;
        let from_base = base.is_some();
        let branch = self
            .unit_branch_of(intent, &members, &names, (from_base, false), guarded)
            .await?;
        let live: Vec<_> = rows.iter().filter(|row| row.removed_at.is_none()).collect();
        for row in &live {
            if let Some(path) = &row.path {
                let gone = matches!(
                    tokio::fs::symlink_metadata(path).await,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound
                );
                if !gone {
                    // Copies a Strands Box agent worked on can be taken up by Strands Box alone.
                    let refusal = if self.inner.store.unit_set_worked_in_box(unit).await? {
                        boxed_unit_refused()
                    } else {
                        sandbox_over_host_copies()
                    };
                    let refused = ServiceError::Set(refusal);
                    tracing::debug!(intent_id = %intent.id, "{}", refused.logged());
                    return Err(refused);
                }
            }
        }
        let mut next_ord = rows
            .iter()
            .map(|row| row.ord)
            .max()
            .map_or(0, |ord| ord.saturating_add(1));
        let base_checkout = self.base_checkout(primary, base).await?;
        let mut planned = Vec::with_capacity(members.len());
        for (at, (member, name)) in members.iter().zip(&names).enumerate() {
            let primary_base = base.filter(|_| at == 0);
            let passes = primary_base.is_some();
            let failed = |e| plan_failed(intent, name, passes, e);
            let cut = if guarded
                .has_branch(&member.repo.path, &branch, failed)
                .await?
            {
                Cut::OnBranch
            } else {
                Cut::FromStart
            };
            let row = live.iter().find(|row| row.repo_id == member.repo.id);
            let place = match row {
                Some(row) => CopyPlace::Remake((*row).clone(), cut),
                None => CopyPlace::New(cut),
            };
            let copy = IntentCopy {
                repo: member.repo.clone(),
                name: name.clone(),
                place,
                base: primary_base,
                base_checkout,
            };
            planned.push(copy.planned(&mut next_ord));
        }
        let meta = members
            .iter()
            .zip(&names)
            .find(|(member, _)| member.meta && !member.primary)
            .map(|(_, name)| name.clone());
        let left_out_meta = meta_id.filter(|id| !members.iter().any(|m| m.repo.id == *id));
        Ok(Some(SetPlan {
            unit: Some(unit),
            branch: Some(branch),
            members: planned,
            outside: Vec::new(),
            meta,
            left_out_meta,
            left_out: 0,
            unshared: Vec::new(),
            // This start's copies are made in its sandbox, never checked out here.
            branch_from_sandbox: true,
        }))
    }

    /// Whether the set of a Docker Sandboxes start of `intent` may hold more than its own
    /// repository, before any of the planning runs: it names another one, or the runtime's
    /// META is another repository that can join, as the planning decides it
    /// ([`Self::runtime_meta`]: its row reads, it has source control and its folder is there;
    /// then [`Self::intent_meta`] with the guarded git: no open agent in a sandbox holds it and
    /// its default branch names a commit). A META that cannot join, or whose choice or row
    /// cannot be read, or whose test cannot be made, leaves the start one repository's, as
    /// before sets: the start then never depends on it. A read that fails is logged by the
    /// intent's id and a fixed code (`meta_unreadable`, `meta_unchecked`), never the store's
    /// text.
    async fn set_may_hold_others(&self, intent: &Intent) -> bool {
        if !intent.more_repo_ids.is_empty() {
            return true;
        }
        let meta = match self.runtime_meta(intent).await {
            Ok((_, meta)) => meta,
            Err(_) => {
                log_meta_unread(intent, "meta_unreadable");
                None
            }
        };
        let Some(meta) = meta.filter(|meta| meta.id != intent.repo_id) else {
            return false;
        };
        match self.intent_meta(intent, meta, PlanGit::Guarded).await {
            Ok(joins) => joins.is_some(),
            Err(_) => {
                log_meta_unread(intent, "meta_unchecked");
                false
            }
        }
    }

    /// The set of a Docker Sandboxes chat agent of `repo_id` with `opts` and `commit`
    /// ([`super::agents::works_in_a_session_set`]), as [`Self::plan_session_set`] decides it
    /// with the guarded git ([`PlanGit::Guarded`]), its copy names refused when one has `:`
    /// ([`refuse_colon_names`]).
    ///
    /// `None`: the agent is made as before sets. That is so, before anything is read, when
    /// `opts` make it an intent's agent or one on a branch of its own (no store read and no
    /// git runs for it); before anything is planned, when the runtime's repositories (read
    /// from the store, which runs no git) hold no other one with source control and a folder
    /// there, or the agent does not work in a set; and, once planned, when the set would hold
    /// its own repository alone.
    ///
    /// # Errors
    ///
    /// The store's; the colon's refusal.
    pub(super) async fn plan_sandbox_session_set(
        &self,
        repo_id: helmsmith_protocol::ids::RepoId,
        opts: &CreateAgentOptions,
        commit: Option<&FromCommit>,
    ) -> Result<Option<SetPlan>, ServiceError> {
        // `works_in_a_session_set`'s tests of `opts`, before the store is read.
        if !opts_allow_a_session_set(opts, commit) {
            return Ok(None);
        }
        let read = self.inner.store.readable_repos().await?;
        let mut others = false;
        for repo in read.repos.iter().filter(|repo| repo.id != repo_id) {
            if !repo.is_plain() && is_folder(&repo.path).await {
                others = true;
                break;
            }
        }
        let primary = read.repos.into_iter().find(|repo| repo.id == repo_id);
        let Some(primary) =
            primary.filter(|primary| others && works_in_a_session_set(primary, opts, commit))
        else {
            return Ok(None);
        };
        let commit = commit.cloned();
        let plan = self
            .plan_session_set(primary, commit, PlanGit::Guarded)
            .await?;
        if plan.members.len() < 2 {
            return Ok(None);
        }
        refuse_colon_names(plan.members.iter().map(|member| member.name.as_str()))?;
        Ok(Some(plan))
    }

    /// Makes a Docker Sandboxes agent with `plan`'s set: the name held; each member's branch
    /// made on this computer at its start (`HostGit`, one repository's lock at a time) or read
    /// where it is; the agent's empty folder; the sandbox prepared with the others; then the
    /// agent, its session and one row per member with no path and no entry, each made-again
    /// row marked removed, in one transaction. A failure takes back the sandbox, the branches
    /// it made while they still point where they were made, and the folder. `opts` must ask
    /// for a sandbox: with none, nothing is made and Docker Sandboxes is refused as not
    /// available (the plan and its brief are a sandbox's, never a set's on this computer).
    ///
    /// # Errors
    ///
    /// The sandbox's refusals, a set's refusals, the store's.
    pub async fn make_sandbox_set_agent(
        &self,
        plan: SetPlan,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        let Some(primary) = plan.members.first() else {
            return Err(ServiceError::RepoNotFound);
        };
        match self.check_sandbox_of(primary.repo.id, &opts).await? {
            Some(new) => self.create_sandbox_set_agent(plan, opts, new).await,
            None => Err(not_available(SandboxKind::DockerSandboxes)),
        }
    }

    /// [`Self::make_sandbox_set_agent`] once the sandbox is checked, in a task of its own
    /// (which runs the caller's git program, [`git::carried`]), so a request that is dropped
    /// cannot leave a sandbox or a branch with no row.
    pub(super) async fn create_sandbox_set_agent(
        &self,
        plan: SetPlan,
        opts: CreateAgentOptions,
        new: NewSandbox,
    ) -> Result<Agent, ServiceError> {
        let service = self.clone();
        let making = async move { service.make_in_sandbox(plan, opts, new).await };
        tokio::spawn(git::carried(making))
            .await
            .unwrap_or_else(sandboxed_join_failed)
    }

    /// The making itself; on a failure, what it made on this computer is taken back once the
    /// sandbox is (by [`Self::branch_and_prepare`]).
    async fn make_in_sandbox(
        &self,
        plan: SetPlan,
        opts: CreateAgentOptions,
        new: NewSandbox,
    ) -> Result<Agent, ServiceError> {
        let held = self.reserve_set_agent(&plan, false).await?;
        let mut made = Vec::new();
        let created = self
            .branch_and_prepare(&plan, &opts, &new, &held, &mut made)
            .await;
        if created.is_err() {
            self.take_back_sandbox_set(&plan, &held, &made).await;
        }
        created
    }

    /// Each member's branch, the agent's folder, the provider's guard, the sweep's wait, the
    /// stop check and the sandbox prepared with the others; then the agent saved. A failure
    /// once the sandbox is prepared asks the tool to remove it (else leaves it to the sweep).
    async fn branch_and_prepare(
        &self,
        plan: &SetPlan,
        opts: &CreateAgentOptions,
        new: &NewSandbox,
        held: &Held,
        made: &mut Vec<MadeBranch>,
    ) -> Result<Agent, ServiceError> {
        let Some(primary) = plan.members.first() else {
            return Err(ServiceError::RepoNotFound);
        };
        let mut starts = Vec::with_capacity(plan.members.len());
        for (at, member) in plan.members.iter().enumerate() {
            starts.push(self.branch_of_member(member, at, held, made).await?);
        }
        let paths = &self.inner.paths;
        let folder = paths.sandbox_agent_dir(held.agent_id());
        ensure_private_dir(&paths.sandboxes_dir())
            .and_then(|()| ensure_private_dir(&folder))
            .map_err(|e| ServiceError::Git(GitError::Io(e)))?;
        let agent = Agent {
            id: held.agent_id(),
            name: held.name.clone(),
            color: held.color,
            repo_id: primary.repo.id,
            isolation: Isolation::Worktree,
            worktree_path: folder,
            branch: Some(held.branch.clone()),
            harness_session_id: None,
            state: AgentState::Idle,
            created_at: Utc::now(),
            closed_at: None,
            intent_id: opts.intent_id,
            program: opts.program,
            delivery: None,
            sandbox: Some(new.sandbox),
            model: None,
            effort: None,
            work_session_id: match held.unit {
                UnitKey::Session(id) => Some(id),
                UnitKey::Intent(_) => None,
            },
            working_copies: Vec::new(),
            has_set: true,
            in_cli: None,
            role: opts.role.clone(),
        };
        if !new.ready.provider.guards.contains(&agent.isolation) {
            let sentence = does_not_guard(new.sandbox.provider, agent.isolation);
            return Err(sandbox_refused(SandboxCode::Unavailable, sentence));
        }
        // A sandbox being made must not meet the start sweep.
        self.after_sandbox_sweep().await;
        // The tool's own making can take minutes: not begun once the daemon stops.
        if self.inner.tasks.token().is_cancelled() {
            let sentence = DAEMON_STOPPING.to_owned();
            return Err(sandbox_refused(SandboxCode::Unavailable, sentence));
        }
        let others = plan
            .members
            .iter()
            .zip(&starts)
            .skip(1)
            .map(|(member, start)| OtherRepo {
                name: member.name.clone(),
                repository: member.repo.path.clone(),
                branch: held.branch.clone(),
                start: start.clone(),
            })
            .collect();
        let prepared = prepare_sandbox(new, &agent, &primary.repo.path, others, Vec::new()).await?;
        match self.save_sandbox_set_agent(plan, opts, held, &agent).await {
            Ok(copies) => Ok(self.publish_created(agent, copies).await),
            Err(e) => {
                if new.ready.adapter.remove(&prepared, true).await.is_err() {
                    left_to_the_sweep(agent.id, new.sandbox.provider);
                }
                Err(e)
            }
        }
    }

    /// The commit `member`'s branch starts at on this computer, under its repository's git
    /// lock alone (given back before the next member's is taken). `Cut::FromStart`: the
    /// branch made at the commit `member.start` names, and recorded in `made`; one already
    /// there is `branch_exists`. `Cut::OnBranch`: the branch read as it is, never made.
    async fn branch_of_member(
        &self,
        member: &Planned,
        at: usize,
        held: &Held,
        made: &mut Vec<MadeBranch>,
    ) -> Result<String, ServiceError> {
        self.unless_stopping(&held.maker)?;
        let _git = self.git_lock_or_stop(&member.repo, &held.maker).await?;
        let host = HostGit::open(&member.repo.path, None)
            .await
            .map_err(unguarded)?;
        let branch = held.branch.as_str();
        if branch.len() > MAX_BRANCH_BYTES || !host.valid_branch_name(branch).await? {
            return Err(ServiceError::InvalidBranch);
        }
        let on_branch = matches!(
            member.place,
            CopyPlace::New(Cut::OnBranch)
                | CopyPlace::Remake(_, Cut::OnBranch)
                | CopyPlace::Reuse(_)
                | CopyPlace::Adopt
        );
        let refused = |e: GitError| copy_refused(member, held, e);
        let there = host.branch_commit(branch).await.map_err(refused)?;
        if on_branch {
            return there.ok_or_else(|| refused(GitError::Failed { status: None }));
        }
        if there.is_some() {
            return Err(refused(GitError::BranchExists(branch.to_owned())));
        }
        let commit = host.commit_of(&member.start).await.map_err(|e| match e {
            GitError::Failed { .. } if member.git_error_passes => ServiceError::BranchNotFound,
            e => refused(e),
        })?;
        host.create_branch(branch, &commit).await.map_err(refused)?;
        made.push(MadeBranch {
            at,
            commit: commit.clone(),
        });
        Ok(commit)
    }

    /// Under the creation lock: the repositories checked again, then the agent saved with its
    /// append, its unit's rows (one per member, no path, no entry) and each made-again row
    /// marked removed, in one transaction. Answers the copies the agent is published with.
    async fn save_sandbox_set_agent(
        &self,
        plan: &SetPlan,
        opts: &CreateAgentOptions,
        held: &Held,
        agent: &Agent,
    ) -> Result<Vec<helmsmith_protocol::agent::AgentCopy>, ServiceError> {
        let rows: Vec<NewCopy> = plan
            .members
            .iter()
            .map(|member| NewCopy {
                id: WorkingCopyId::new(),
                repo_id: member.repo.id,
                name: member.name.clone(),
                path: None,
                branch: held.branch.clone(),
                base: member.base.clone(),
                git_entry: None,
                ord: member.ord,
                // Inside the sandbox: nothing is checked out on this computer, and the
                // agent's own row marks the unit.
                from_sandbox: false,
                start_commit: None,
                settings_hash: None,
                review_baseline: None,
            })
            .collect();
        let removed: Vec<WorkingCopyId> = plan
            .members
            .iter()
            .filter_map(|member| match &member.place {
                CopyPlace::Remake(old, _) => Some(old.id),
                _ => None,
            })
            .collect();
        let append = match held.unit {
            UnitKey::Session(_) => plan.members.first().map(|primary| {
                let repository = primary.repo.path.display().to_string();
                sandbox_session_append(&repository, &plan.brief(&held.branch))
            }),
            UnitKey::Intent(_) => opts.system_prompt_append.clone(),
        };
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                self.check_set_repos(plan.kind(), &members_of(plan)).await?;
                self.inner
                    .store
                    .insert_agent_with_copies(agent, append.as_deref(), &rows, &removed)
                    .await?;
                Ok::<(), ServiceError>(())
            })
            .await?;
        Ok(copies_once_saved(plan, &rows))
    }

    /// Takes back, newest first and each under its repository's git lock alone, each branch
    /// this making made while it still points at the commit it was made at; then the agent's
    /// folder while it is empty. Logs codes only.
    async fn take_back_sandbox_set(&self, plan: &SetPlan, held: &Held, made: &[MadeBranch]) {
        for branch in made.iter().rev() {
            let Some(member) = plan.members.get(branch.at) else {
                continue;
            };
            let _git = self.inner.repo_coord.git_lock_of(&member.repo).await;
            delete_made_branch(&member.repo.path, held, &branch.commit).await;
        }
        let folder = self.inner.paths.sandbox_agent_dir(held.agent_id());
        if let Err(e) = tokio::fs::remove_dir(&folder).await {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(agent_id = %held.agent_id(), kind = ?e.kind(), "could not remove the folder of an unsaved agent");
            }
        }
    }
}

/// Deletes `held`'s branch in the repository at `repository` while it still points at
/// `commit`, where this making made it; the caller holds the repository's git lock. Logs
/// codes only.
async fn delete_made_branch(repository: &std::path::Path, held: &Held, commit: &str) {
    let host = match HostGit::open(repository, None).await {
        Ok(host) => host,
        Err(e) => {
            tracing::warn!(agent_id = %held.agent_id(), "a branch of an unsaved agent was left: {}", e.line());
            return;
        }
    };
    if let Err(e) = host.delete_branch_at(&held.branch, commit).await {
        let logged = ServiceError::Git(e).logged().into_owned();
        tracing::warn!(agent_id = %held.agent_id(), "could not delete a branch of an unsaved agent: {logged}");
    }
}

/// Logs that META does not join a Docker Sandboxes start of `intent` because the store could
/// not answer (`code`): by the intent's id and the code alone, never the store's text. At
/// debug when the intent has a start error recorded (a queued intent is tried again on each
/// pass), as a META left out is logged.
fn log_meta_unread(intent: &Intent, code: &'static str) {
    if intent.last_start_error.is_some() {
        tracing::debug!(intent_id = %intent.id, code, "META does not join a sandbox's start: the store could not answer");
    } else {
        tracing::warn!(intent_id = %intent.id, code, "META does not join a sandbox's start: the store could not answer");
    }
}

/// The refusal of a Docker Sandboxes set holding a copy named with `:`, the first one named,
/// logged by its code.
///
/// # Errors
///
/// That refusal.
pub(super) fn refuse_colon_names<'a>(
    mut names: impl Iterator<Item = &'a str>,
) -> Result<(), ServiceError> {
    match names.find(|name| name.contains(':')) {
        Some(name) => {
            let refused = ServiceError::Set(sandbox_copy_name_refused(name));
            tracing::debug!("{}", refused.logged());
            Err(refused)
        }
        None => Ok(()),
    }
}

/// The refusal of a Docker Sandboxes set whose guarded git cannot be opened over one of its
/// repositories, in its planning or its making: set-up failed, with the fixed line `e` gives
/// (no path).
pub(super) fn unguarded(e: Unguarded) -> ServiceError {
    unguarded_in(SandboxKind::DockerSandboxes, e)
}

/// [`unguarded`] for a set of `kind`: the sentence names that tool.
pub(super) fn unguarded_in(kind: SandboxKind, e: Unguarded) -> ServiceError {
    let label = kind.label();
    let sentence = format!("{label} could not set up this agent: {}.", e.line());
    sandbox_refused(SandboxCode::SetupFailed, sentence)
}

fn sandbox_refused(code: SandboxCode, sentence: String) -> ServiceError {
    ServiceError::Sandbox(SandboxRefusal { code, sentence })
}
