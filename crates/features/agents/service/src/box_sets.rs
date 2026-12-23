//! A Strands Box worktree agent with a set: its copies are made on this computer, as a
//! worktree agent's are, in its unit's `worktree/` folder, which is the box's project; its
//! profile grants each copy's git folders. Its rows hold each copy's path and git entry, from
//! which every turn's grants are read again.

use std::path::PathBuf;

use chrono::Utc;
use helmsmith_protocol::agent::{Agent, AgentCopy, AgentState, Isolation, Repo};
use helmsmith_protocol::ids::{RepoId, WorkingCopyId};
use helmsmith_protocol::sandbox::SandboxKind;

use super::containers::DAEMON_STOPPING;
use super::sandbox_sets::unguarded_in;
use super::sandboxes::{
    left_to_the_sweep, not_available, prepare_sandbox, sandboxed_join_failed, NewSandbox,
};
use super::set_brief::box_session_append;
use super::sets::{copies_once_saved, members_of, new_row, CopyPlace, Held, Made, SetPlan};
use super::{AgentService, CreateAgentOptions, ServiceError};
use crate::rows::working_copies::{NewCopy, WorkingCopyRows};
use crate::working_copies::{
    boxed_branch_refused, copy_failed, ref_storage_refused, worktree_config_refused, SetCode,
    UnitKind,
};
use helmsmith_isolation_service::sandbox::service::does_not_guard;
use helmsmith_isolation_service::sandbox::{
    could_not_set_up, grant_folder, CopyGrant, SandboxCode, SandboxRefusal,
};
use helmsmith_kernel::git::{self, BoxLimits, HostGit};
use helmsmith_kernel::paths::UnitKey;
use helmsmith_repositories_service::rows::repos::RepoRows;

impl AgentService {
    /// A Strands Box agent of an intent in `plan`'s set: the sandbox checked once, then
    /// [`Self::create_boxed_set_agent`].
    ///
    /// # Errors
    ///
    /// As [`Self::create_boxed_set_agent`]; the sandbox's checks' refusals.
    pub(super) async fn make_boxed_set_agent(
        &self,
        plan: SetPlan,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        let Some(primary) = plan.members.first() else {
            return Err(ServiceError::RepoNotFound);
        };
        match self.check_sandbox_of(primary.repo.id, &opts).await? {
            Some(new) => self.create_boxed_set_agent(plan, opts, new).await,
            None => Err(not_available(SandboxKind::StrandsBox)),
        }
    }

    /// The making of a Strands Box agent in `plan`'s set, once the sandbox is checked, in a
    /// task of its own (which runs the caller's git program, [`git::carried`]), so a request
    /// that is dropped cannot leave copies or a profile with no row. The provider must guard a
    /// worktree before anything is made. A chat agent's set is first put to
    /// [`Self::box_left_out`] (an intent's was, when it was planned), and the members it
    /// leaves out are taken out of the plan.
    ///
    /// # Errors
    ///
    /// A set's refusals, as [`Self::make_set_agent`]'s; the sandbox's refusals; the store's.
    pub(super) async fn create_boxed_set_agent(
        &self,
        mut plan: SetPlan,
        opts: CreateAgentOptions,
        new: NewSandbox,
    ) -> Result<Agent, ServiceError> {
        if !new.ready.provider.guards.contains(&Isolation::Worktree) {
            let sentence = does_not_guard(new.sandbox.provider, Isolation::Worktree);
            return Err(sandbox_refused(SandboxCode::Unavailable, sentence));
        }
        let service = self.clone();
        let making = async move {
            if plan.kind() == UnitKind::Session {
                let out = service.box_left_out(&members_of(&plan)).await?;
                leave_out(&mut plan, &out);
            }
            let held = service.reserve_set_agent(&plan, true).await?;
            let mut made = Vec::new();
            let mut saved = false;
            let created = service
                .box_and_save(&plan, &opts, &new, &held, &mut made, &mut saved)
                .await;
            if created.is_err() && !saved {
                service.take_back_set(&plan, &held, &made).await;
            }
            created.map_err(stop_as_the_sandbox_s)
        };
        tokio::spawn(git::carried(making))
            .await
            .unwrap_or_else(sandboxed_join_failed)
    }

    /// Each repository of `members` (its copy's name, its repository; the primary first) read
    /// for a Strands Box start, outside every lock ([`HostGit::box_limits`]). A member other
    /// than the first whose git setup cannot be shared into a box (`extensions.worktreeConfig`
    /// on, or refs kept other than as files) is left out: its place is answered, and logged
    /// by the repository's id and a fixed class. The first refuses with
    /// [`worktree_config_refused`] or [`ref_storage_refused`]. git that cannot read either
    /// refuses as [`copy_failed`] for any member, and a guarded git that cannot be opened with
    /// Strands Box's set-up failure; each refusal logged by its code and the repository's id.
    ///
    /// # Errors
    ///
    /// Those refusals.
    pub(super) async fn box_left_out(
        &self,
        members: &[(&str, &Repo)],
    ) -> Result<Vec<usize>, ServiceError> {
        let mut out = Vec::new();
        for (at, &(name, repo)) in members.iter().enumerate() {
            let refused = match HostGit::open(&repo.path, None).await {
                Err(e) => unguarded_in(SandboxKind::StrandsBox, e),
                Ok(host) => match host.box_limits().await {
                    Ok(BoxLimits {
                        worktree_config: false,
                        other_refs: false,
                    }) => continue,
                    Ok(_) if at > 0 => {
                        tracing::debug!(repo_id = %repo.id, class = "unshared_git_setup", "a repository was left out of a Strands Box set");
                        out.push(at);
                        continue;
                    }
                    Ok(BoxLimits {
                        worktree_config: true,
                        ..
                    }) => ServiceError::Set(worktree_config_refused(name)),
                    Ok(_) => ServiceError::Set(ref_storage_refused(name)),
                    Err(_) => ServiceError::Set(copy_failed(name)),
                },
            };
            tracing::debug!(repo_id = %repo.id, "{}", refused.logged());
            return Err(refused);
        }
        Ok(out)
    }

    /// The copies made as a worktree agent's (no local settings copied), the sweep's wait and
    /// the stop check, then the box prepared with one grant per
    /// copy, then the agent saved. `saved` is set once the rows are stored. A failure once
    /// the box is prepared asks the tool to remove it (else leaves it to the sweep).
    async fn box_and_save(
        &self,
        plan: &SetPlan,
        opts: &CreateAgentOptions,
        new: &NewSandbox,
        held: &Held,
        made: &mut Vec<Made>,
        saved: &mut bool,
    ) -> Result<Agent, ServiceError> {
        let Some(primary) = plan.members.first() else {
            return Err(ServiceError::RepoNotFound);
        };
        if grant_folder(&held.branch).is_none() {
            let refused = ServiceError::Set(boxed_branch_refused(&held.branch));
            tracing::debug!(agent_id = %held.agent_id(), "{}", refused.logged());
            return Err(refused);
        }
        self.make_copies(plan, held, made, true).await?;
        // A box gets the References as words only: a copy an earlier start
        // with no sandbox left in the unit is removed before the box is made.
        self.remove_unit_references(plan, held).await?;
        let agent = boxed_agent(opts, new, held, primary.repo.id);
        // A profile being made must not meet the start sweep.
        self.after_sandbox_sweep().await;
        // The tool's own making can take minutes: not begun once the daemon stops.
        if self.inner.tasks.token().is_cancelled() {
            let sentence = DAEMON_STOPPING.to_owned();
            return Err(sandbox_refused(SandboxCode::Unavailable, sentence));
        }
        let grants = self.grants_of_making(plan, held, made).await?;
        let prepared = prepare_sandbox(new, &agent, &primary.repo.path, Vec::new(), grants).await?;
        match self
            .save_boxed_set_agent(plan, opts, held, made, &agent)
            .await
        {
            Ok(copies) => {
                *saved = true;
                Ok(self.publish_created(agent, copies).await)
            }
            Err(e) => {
                if new.ready.adapter.remove(&prepared, true).await.is_err() {
                    left_to_the_sweep(agent.id, new.sandbox.provider);
                }
                Err(e)
            }
        }
    }

    /// One grant per live copy the unit will have once the agent is saved, as a turn reads
    /// them from the rows ([`super::sandboxes`]' `box_copy_grants`): each member's (made or
    /// adopted now, else kept), then each copy outside the set with a folder here, each from
    /// its repository's folder, its git entry and its branch. A copy with no entry refuses.
    async fn grants_of_making(
        &self,
        plan: &SetPlan,
        held: &Held,
        made: &[Made],
    ) -> Result<Vec<CopyGrant>, ServiceError> {
        let unread = || {
            tracing::warn!(agent_id = %held.agent_id(), "a Strands Box set's working copy has no git entry");
            ServiceError::Sandbox(could_not_set_up("its repository could not be read"))
        };
        let mut grants = Vec::with_capacity(plan.members.len() + plan.outside.len());
        for (at, member) in plan.members.iter().enumerate() {
            let entry = match &member.place {
                CopyPlace::Reuse(row) => row.git_entry.clone(),
                _ => made
                    .iter()
                    .find(|copy| copy.at == at)
                    .and_then(|copy| copy.git_entry.clone()),
            };
            grants.push(CopyGrant {
                repository: member.repo.path.clone(),
                entry: PathBuf::from(entry.ok_or_else(unread)?),
                branch: held.branch.clone(),
            });
        }
        // A copy outside the set (kept from an earlier agent of the unit) is granted too, as
        // each turn grants every live copy with a folder here: its repository is put to the
        // same reads as the members'.
        for row in plan.outside.iter().filter(|row| row.path.is_some()) {
            let repo = self
                .inner
                .store
                .get_repo(row.repo_id)
                .await?
                .ok_or(ServiceError::RepoNotFound)?;
            // One alone: it is already in the box's project, so it refuses, never left out.
            self.box_left_out(&[(row.name.as_str(), &repo)]).await?;
            let entry = row.git_entry.clone().ok_or_else(unread)?;
            grants.push(CopyGrant {
                repository: repo.path,
                entry: PathBuf::from(entry),
                branch: row.branch.clone(),
            });
        }
        Ok(grants)
    }

    /// Under the creation lock: the repositories checked again, then the agent saved with
    /// its append (an intent's own; a chat agent's [`box_session_append`]), a row for each
    /// copy made or adopted and each copy made again marked removed, in one transaction, with
    /// no start copy: the box's program runs in `worktree/`. Answers the copies the agent is
    /// published with.
    async fn save_boxed_set_agent(
        &self,
        plan: &SetPlan,
        opts: &CreateAgentOptions,
        held: &Held,
        made: &[Made],
        agent: &Agent,
    ) -> Result<Vec<AgentCopy>, ServiceError> {
        let rows: Vec<NewCopy> = made
            .iter()
            .filter_map(|copy| new_row(plan, held, copy))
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
            UnitKey::Session(_) => Some(box_session_append(&plan.brief(&held.branch))),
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
}

/// The agent a Strands Box set's making saves: in its unit's `worktree/`, on the unit's
/// branch, in its sandbox, with a set.
fn boxed_agent(opts: &CreateAgentOptions, new: &NewSandbox, held: &Held, repo_id: RepoId) -> Agent {
    Agent {
        id: held.agent_id(),
        name: held.name.clone(),
        color: held.color,
        repo_id,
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
    }
}

/// `e`, a Strands Box set's making's error, with the set's refusal while the daemon stops
/// answered as every sandboxed making answers it (`sandbox_unavailable`, the same sentence),
/// whichever step met the stop.
fn stop_as_the_sandbox_s(e: ServiceError) -> ServiceError {
    match e {
        ServiceError::Set(refusal) if refusal.code == SetCode::Unavailable => {
            sandbox_refused(SandboxCode::Unavailable, refusal.sentence)
        }
        e => e,
    }
}

/// `plan` less its members at the places `out` names ([`AgentService::box_left_out`]): each
/// one's copy name is kept in `unshared`, and META's name is dropped when it is one of them.
fn leave_out(plan: &mut SetPlan, out: &[usize]) {
    let members = std::mem::take(&mut plan.members);
    for (at, member) in members.into_iter().enumerate() {
        if !out.contains(&at) {
            plan.members.push(member);
            continue;
        }
        if plan.meta.as_deref() == Some(member.name.as_str()) {
            plan.meta = None;
        }
        plan.unshared.push(member.name);
    }
}

/// A sandbox's refusal with `code` and `sentence`.
fn sandbox_refused(code: SandboxCode, sentence: String) -> ServiceError {
    ServiceError::Sandbox(SandboxRefusal { code, sentence })
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_kernel::git::Unguarded;

    #[test]
    fn a_strands_box_set_whose_guarded_git_cannot_be_opened_is_refused_in_its_own_name() {
        let refused = unguarded_in(SandboxKind::StrandsBox, Unguarded::GitTooOld);
        let ServiceError::Sandbox(refusal) = refused else {
            panic!("not a sandbox's refusal: {refused:?}")
        };
        assert_eq!(refusal.code, SandboxCode::SetupFailed);
        assert_eq!(refusal.sentence, "Strands Box could not set up this agent: this computer's git is older than 2.45, or did not say its version.");
    }
}
