use std::path::PathBuf;

use helmsmith_protocol::agent::{is_model_name, AgentCopy, AgentPatch};
use helmsmith_protocol::ids::WorkSessionId;
use helmsmith_protocol::sandbox::SandboxChoice;

use super::sandboxes::{new_agent_sandbox, NewSandbox};
use super::sets::PlanGit;
use super::*;
use crate::rows::agents::AgentRows;
use crate::rows::working_copies::WorkingCopyRows;
use helmsmith_kernel::paths::repo_folder_name;
use helmsmith_repositories_service::rows::repos::RepoRows;

impl AgentService {
    /// Creates an idle agent with the first free planet name and palette color,
    /// in a folder of working copies of its session: one of each repository
    /// with source control on this runtime, its own first, each a worktree on
    /// the agent's own branch off that repository's default branch
    /// ([`Self::make_set_agent`]). On a repository with no source control the
    /// agent works in the folder itself, with no branch, and no git runs.
    pub async fn create_agent(&self, repo_id: RepoId) -> Result<Agent, ServiceError> {
        self.create_agent_with(repo_id, CreateAgentOptions::default())
            .await
    }

    /// Like `create_agent`, with an explicit branch (which must not exist yet),
    /// a branch to start from, an owning intent and a system prompt append
    /// saved with the agent row. A branch or a base on a repository with no
    /// source control is `NeedsSourceControl`; a plain folder that is gone is
    /// `PathNotFound`.
    pub async fn create_agent_with(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        if opts.isolation == Isolation::Container {
            return self.create_container_agent(repo_id, opts).await;
        }
        self.create_agent_at(repo_id, opts, None).await
    }

    /// An agent of `program`, or of the runtime's default program, with the
    /// isolation decided first ([`new_agent_isolation`]). A worktree or
    /// folder agent is refused with `ProgramUnavailable` (the New agent
    /// sentence) before anything is made when the program status says it
    /// cannot run, and the status is not asked at all when none is
    /// connected. A container agent's program is checked by its binding in
    /// `create_container_agent`, not by `runnable`: it needs no program on
    /// this computer. Then the agent is made as [`Self::create_agent`] (no
    /// `base`) or [`Self::create_agent_from_branch`] (`base`) makes one,
    /// with that program.
    ///
    /// # Errors
    ///
    /// As [`Self::create_agent_with`]; `invalid_isolation`; the container
    /// refusals.
    pub async fn create_agent_with_program(
        &self,
        repo_id: RepoId,
        base: Option<&str>,
        program: Option<AgentProgram>,
        isolation: Option<Isolation>,
    ) -> Result<Agent, ServiceError> {
        self.create_agent_with_sandbox(repo_id, base, program, isolation, None)
            .await
    }

    /// As [`Self::create_agent_with_program`], with the sandbox asked for
    /// (`None`: the default). The sandbox is decided right after the
    /// isolation, before the program is looked at: a named sandbox for a
    /// container agent is refused before anything else is.
    ///
    /// # Errors
    ///
    /// As [`Self::create_agent_with_program`]; the sandbox refusals
    /// (`sandbox_*`).
    pub async fn create_agent_with_sandbox(
        &self,
        repo_id: RepoId,
        base: Option<&str>,
        program: Option<AgentProgram>,
        isolation: Option<Isolation>,
        sandbox: Option<SandboxChoice>,
    ) -> Result<Agent, ServiceError> {
        self.create_agent_with_env(repo_id, base, program, (isolation, sandbox), None)
            .await
    }

    /// As [`Self::create_agent_with_sandbox`] (`place`: the isolation and the
    /// sandbox asked for), with the environment the caller already resolved
    /// for a container or a sandboxed agent, whose checks then use it
    /// instead of resolving it a second time (`None`: they resolve it).
    ///
    /// # Errors
    ///
    /// As [`Self::create_agent_with_sandbox`].
    pub async fn create_agent_with_env(
        &self,
        repo_id: RepoId,
        base: Option<&str>,
        program: Option<AgentProgram>,
        place: (Option<Isolation>, Option<SandboxChoice>),
        env: Option<helmsmith_secrets_service::AgentEnv>,
    ) -> Result<Agent, ServiceError> {
        let (isolation, sandbox) = place;
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        let defaults = self.inner.store.agent_defaults().await?;
        let program = program.unwrap_or(defaults.program);
        let (isolation, sandbox) =
            agent_place(&repo, base.is_some(), (isolation, sandbox), &defaults)?;
        let in_container = isolation == Isolation::Container;
        if !in_container {
            if let Some(programs) = self.programs() {
                // A sandbox that brings its own program needs none on this
                // computer: only the program's binding must allow it.
                let checked = if sandbox.is_some_and(SandboxKind::runs_its_own_program) {
                    programs.binding(program).map(|_| ())
                } else {
                    programs.runnable(program).await.map(|_| ())
                };
                if let Err(unusable) = checked {
                    let refused = ServiceError::ProgramUnavailable(unusable.for_new_agent());
                    tracing::debug!("{}", refused.logged());
                    return Err(refused);
                }
            }
        }
        // A folder or worktree agent is decided by `create_agent_at`, by the
        // repository.
        let opts = CreateAgentOptions {
            program,
            isolation: if in_container {
                Isolation::Container
            } else {
                Isolation::Worktree
            },
            sandbox,
            env: (in_container || sandbox.is_some()).then_some(env).flatten(),
            ..Default::default()
        };
        match base {
            Some(base) => {
                self.create_agent_from_branch_with(repo_id, base, opts)
                    .await
            }
            None => self.create_agent_with(repo_id, opts).await,
        }
    }

    /// The isolation and sandbox a new agent of `repo` gets with none asked
    /// for, as [`Self::create_agent_with_sandbox`] decides them.
    ///
    /// # Errors
    ///
    /// As `create_agent_with_sandbox`'s isolation and sandbox refusals; a
    /// store failure.
    pub async fn new_agent_place(
        &self,
        repo: &Repo,
    ) -> Result<(Isolation, Option<SandboxKind>), ServiceError> {
        let defaults = self.inner.store.agent_defaults().await?;
        default_place(repo, &defaults)
    }

    /// [`Self::create_agent_with`]; with `commit` (what a branch someone
    /// else may have written pointed at), the agent's branch is cut from
    /// that commit, whatever `opts.base` says, in a checkout that runs no
    /// hook on its files, starts no file-system monitor, runs no git
    /// transport and downloads nothing through Git LFS, on every git from
    /// 2.36 up, or refuses ([`git::Checkout::Untrusted`]); and, for a branch a
    /// sandboxed or container agent may have written, reads no attribute
    /// either, so no filter of the repository's runs on its files
    /// ([`git::Checkout::FromSandbox`]): as `commit` says ([`FromCommit`]).
    /// On a repository with no source control it is `NeedsSourceControl`.
    ///
    /// An agent of a repository with source control, with no intent and no
    /// branch fixed by `opts.branch`, and either no `opts.base` or a
    /// `commit`, works in a session's set: with no sandbox, the set made on
    /// this computer ([`Self::create_session_set_agent`]); a Docker Sandboxes
    /// worktree agent, the set cloned in its sandbox when this runtime has
    /// another repository that can join it
    /// ([`Self::plan_sandbox_session_set`], then
    /// [`Self::create_sandbox_set_agent`]). With `commit`, its own
    /// repository's copy is the one cut from it. Any other (a Docker
    /// Sandboxes agent whose set would hold its own repository alone among
    /// them) gets one folder or worktree as before. A Strands Box worktree
    /// agent's session set is made on this computer, the box's project its
    /// folder ([`Self::create_boxed_set_agent`]).
    pub(super) async fn create_agent_at(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        commit: Option<FromCommit>,
    ) -> Result<Agent, ServiceError> {
        // The sandbox's checks come before the lock and before anything is
        // made, and nothing unsandboxed is made under a sandbox that was
        // asked for: a refusal here leaves nothing behind.
        let sandbox = self.check_sandbox_of(repo_id, &opts).await?;
        // A sandboxed agent is made in a task of its own, and the tool's
        // set-up runs outside the creation lock.
        if let Some(new) = sandbox {
            return self.create_in_sandbox(repo_id, opts, commit, new).await;
        }
        // The repository's own lock comes first (lock order: a repository's
        // lock, then the repositories' lock, then the creation lock), so a
        // sandbox's start in this repository holds this repository's
        // worktrees and no other repository's. It is read again under the
        // creation lock, as it must be.
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        // A chat agent works in a set, whose making takes each repository's
        // lock in turn and the creation lock by itself: none is held here.
        if works_in_a_session_set(&repo, &opts, commit.as_ref()) {
            return self.create_session_set_agent(repo, opts, commit).await;
        }
        let _git = self.inner.repo_coord.git_lock_of(&repo).await;
        // Held from name/color selection through the insert.
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                let store = &self.inner.store;
                let repo = store
                    .get_repo(repo_id)
                    .await?
                    .ok_or(ServiceError::RepoNotFound)?;
                if !repo.is_plain() {
                    helmsmith_repositories_service::repo_coord::refuse_repo_under_folder_agents(
                        self.inner.repo_coord.users(),
                        Some(repo.id),
                        &repo.path,
                        helmsmith_repositories_service::repo_coord::GIT_FOLDER_OPEN,
                        helmsmith_repositories_service::repo_coord::COULD_NOT_CHECK,
                    )
                    .await?;
                }
                let open = store.list_agents(false).await?;
                // The container agents being made count as taken too.
                let (names, colors) = self.inner.taken(&open);
                let name = next_agent_name(&PLANETS, &names);
                let color = next_color(&colors);
                let id = AgentId::new();
                let placed = self
                    .place_new_agent(&repo, &opts, commit, id, &name, false)
                    .await?;
                let agent = Agent {
                    id,
                    name,
                    color,
                    repo_id,
                    isolation: placed.isolation(),
                    worktree_path: placed.worktree_path,
                    branch: placed.branch,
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
                    // An agent with no intent works in a session of its own.
                    work_session_id: opts.intent_id.is_none().then(WorkSessionId::new),
                    working_copies: Vec::new(),
                    has_set: false,
                    in_cli: None,
                    role: opts.role.clone(),
                };
                let inserted = store
                    .insert_agent_with_append(&agent, opts.system_prompt_append.as_deref())
                    .await;
                if let Err(e) = inserted {
                    if let Some(base) = &placed.base {
                        discard_unsaved(&repo.path, &agent, base).await;
                    }
                    return Err(e.into());
                }
                let copy = own_copy(&repo, &agent, &opts);
                Ok(self.publish_created(agent, vec![copy]).await)
            })
            .await
    }

    /// [`Self::create_agent_at`] for an agent in `new`, its sandbox checked: a chat agent of a
    /// repository with source control in a worktree works in a session's set, cloned in a
    /// Docker Sandboxes sandbox when the set holds more than its own repository, made on
    /// this computer for Strands Box (the box's project the set's folder); any other gets one
    /// folder or worktree ([`Self::create_sandboxed_agent`]).
    async fn create_in_sandbox(
        &self,
        repo_id: RepoId,
        opts: CreateAgentOptions,
        commit: Option<FromCommit>,
        new: NewSandbox,
    ) -> Result<Agent, ServiceError> {
        let in_worktree = opts.isolation == Isolation::Worktree;
        if new.sandbox.provider == SandboxKind::DockerSandboxes && in_worktree {
            let planned = self
                .plan_sandbox_session_set(repo_id, &opts, commit.as_ref())
                .await?;
            if let Some(plan) = planned {
                return self.create_sandbox_set_agent(plan, opts, new).await;
            }
        }
        if new.sandbox.provider == SandboxKind::StrandsBox && in_worktree {
            let repo = self
                .inner
                .store
                .get_repo(repo_id)
                .await?
                .ok_or(ServiceError::RepoNotFound)?;
            if works_in_a_session_set(&repo, &opts, commit.as_ref()) {
                let plan = self
                    .plan_session_set(repo, commit, PlanGit::Isolated)
                    .await?;
                return self.create_boxed_set_agent(plan, opts, new).await;
            }
        }
        self.create_sandboxed_agent(repo_id, opts, commit, new)
            .await
    }

    /// Publishes `agent_created` for `agent`, whose rows were just saved,
    /// and answers it read back with its working copies, so the answer, the
    /// event and a read agree. The agent is saved whole, so a read that
    /// fails takes nothing back and reports no failure: the agent is
    /// answered with `copies`, the working copies a read would give it as its
    /// creator knows them (built from its row, or every live copy of its
    /// set's unit), and the read's failure is logged by its class.
    pub(super) async fn publish_created(&self, agent: Agent, copies: Vec<AgentCopy>) -> Agent {
        let id = agent.id;
        let agent = match self.inner.store.agent_with_copies(agent.clone()).await {
            Ok(read) => read,
            Err(e) => {
                tracing::warn!(
                    agent_id = %id,
                    class = e.class(),
                    "a new agent could not be read back: it is answered as it was saved"
                );
                Agent {
                    working_copies: copies,
                    ..agent
                }
            }
        };
        self.inner
            .bus
            .publish(EventKind::AgentCreated(agent.clone()));
        agent
    }

    /// Makes the folder or the worktree of the agent `id` named `name` in
    /// `repo`; the caller holds the creation lock. A repository with source
    /// control gets a worktree on a new branch: `opts.branch`, else
    /// [`agent_branch`], and with `branch_folder` the branch in a folder of
    /// the agent's own ([`boxed_branch`]), whose name is checked again before
    /// git runs. A plain repository's agent works in the folder itself and no
    /// git runs.
    pub(super) async fn place_new_agent(
        &self,
        repo: &Repo,
        opts: &CreateAgentOptions,
        commit: Option<FromCommit>,
        id: AgentId,
        name: &str,
        branch_folder: bool,
    ) -> Result<Placed, ServiceError> {
        let Some(default_branch) = repo.default_branch() else {
            // A plain repository: the agent works in the folder itself, and
            // no git runs.
            if opts.branch.is_some() || opts.base.is_some() || commit.is_some() {
                return Err(ServiceError::NeedsSourceControl);
            }
            helmsmith_repositories_service::repo_coord::require_folder(&repo.path).await?;
            return Ok(Placed {
                worktree_path: repo.path.clone(),
                branch: None,
                base: None,
                own_copy: false,
            });
        };
        let branch = if branch_folder {
            let branch = boxed_branch(opts.branch.as_deref(), name, id);
            if branch.len() > helmsmith_protocol::agent::MAX_BRANCH_BYTES
                || !git::is_valid_branch_name(&repo.path, &branch).await?
            {
                return Err(ServiceError::InvalidBranch);
            }
            branch
        } else {
            opts.branch
                .clone()
                .unwrap_or_else(|| agent_branch(name, id))
        };
        let worktrees = self.inner.paths.repo_worktrees_dir(repo);
        // Fully qualified, so a tag or remote-tracking ref of the same name is
        // never taken instead.
        let base = match (&commit, &opts.base) {
            (Some(commit), _) => commit.id.clone(),
            (None, Some(base)) => format!("refs/heads/{base}"),
            (None, None) => default_branch.to_owned(),
        };
        let checkout = commit.map_or(git::Checkout::Configured, |commit| commit.checkout);
        let worktree_path =
            git::create_worktree_with(&repo.path, &worktrees, &branch, &base, checkout).await?;
        Ok(Placed {
            worktree_path,
            branch: Some(branch),
            base: Some(base),
            own_copy: false,
        })
    }

    /// An idle agent on a new branch cut from the local `refs/heads/<base>`, made by
    /// `create_agent_with` as every agent is (so on the program a new agent gets); nothing is
    /// fetched. RepoNotFound, NeedsSourceControl (a plain folder), InvalidBranch, BranchNotFound.
    ///
    /// `base` can be a stranger's choice (a pull request's head branch), so
    /// no git runs for a plain folder, and otherwise the name is checked by
    /// [`git::is_valid_branch_name`] (and is at most
    /// [`MAX_BRANCH_BYTES`](helmsmith_protocol::agent::MAX_BRANCH_BYTES)) before
    /// git reads it. git reads it once, as `refs/heads/<base>` spelled
    /// exactly so ([`git::local_branch_commit`]): a tag, a remote-tracking
    /// branch, a commit id or another spelling of a branch is never taken.
    /// The agent's branch is cut from the commit read then, so git never
    /// reads the name again. The content is someone else's, so its checkout
    /// ([`git::Checkout::Untrusted`]), on every git from 2.36 up, runs no
    /// hook on its files (from the hooks folder or from configuration),
    /// starts no file-system monitor, runs no git transport and downloads
    /// nothing through Git LFS. It is made with no files first, and git is
    /// asked whether a hook would run when it is filled: when git cannot
    /// say none would (2.54 and later run hooks from configuration), it is
    /// `CheckoutNotSafe`. A partial clone that lacks some of the branch's
    /// files is `BranchNotFetched`, told before anything is made. After
    /// any failure, what was made is taken back; only a daemon stopped in
    /// the middle, or a lock git holds, can leave the agent's folder and
    /// branch, and nothing of them has run. What
    /// still runs on the content is the repository's own filters (each
    /// given a file's content) and git's own conversions; making the
    /// worktree can run a `reference-transaction` hook of the owner's in
    /// the owner's repository, given the daemon's branch name and commit
    /// ids only. But for a branch a sandboxed or container agent may have
    /// written ([`Store::branch_worked_in_sandbox_or_container`]), no
    /// attribute is read either, so no filter of the repository's runs on
    /// the content ([`git::Checkout::FromSandbox`]: a git older than 2.40,
    /// or a repository whose `info/attributes` is not empty, is then
    /// `CheckoutNotSafe`). The local branch does not move and is checked out
    /// nowhere; the agent's branch and folder are named as every agent's,
    /// with nothing of `base`. What git prints when the worktree cannot be
    /// made can quote the content's paths: the answer is a fixed sentence,
    /// and the log names the repository and the error's code
    /// ([`ServiceError::logged`]), never git's words.
    pub async fn create_agent_from_branch(
        &self,
        repo_id: RepoId,
        base: &str,
    ) -> Result<Agent, ServiceError> {
        self.create_agent_from_branch_with(repo_id, base, CreateAgentOptions::default())
            .await
    }

    /// [`Self::create_agent_from_branch`] with the options the agent is made
    /// with (its program); `opts.base` is left as given; the branch's commit
    /// is passed.
    pub(super) async fn create_agent_from_branch_with(
        &self,
        repo_id: RepoId,
        base: &str,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        let repo = self
            .inner
            .store
            .get_repo(repo_id)
            .await?
            .ok_or(ServiceError::RepoNotFound)?;
        if repo.is_plain() {
            return Err(ServiceError::NeedsSourceControl);
        }
        if opts.isolation == Isolation::Container {
            return Err(super::containers::refuse(
                helmsmith_protocol::agent::ContainerCode::FromBranch,
                super::FROM_BRANCH,
            ));
        }
        if base.len() > helmsmith_protocol::agent::MAX_BRANCH_BYTES
            || !git::is_valid_branch_name(&repo.path, base).await?
        {
            return Err(ServiceError::InvalidBranch);
        }
        let Some(id) = git::local_branch_commit(&repo.path, base).await? else {
            return Err(ServiceError::BranchNotFound);
        };
        let from_sandbox = self
            .inner
            .store
            .branch_worked_in_sandbox_or_container(repo_id, base)
            .await?;
        let checkout = if from_sandbox {
            git::Checkout::FromSandbox
        } else {
            git::Checkout::Untrusted
        };
        self.create_agent_at(repo_id, opts, Some(FromCommit { id, checkout }))
            .await
            .map_err(|e| match e {
                ServiceError::Git(GitError::NotFetched) => ServiceError::BranchNotFetched,
                ServiceError::Git(GitError::NotSafe) => ServiceError::CheckoutNotSafe,
                e @ ServiceError::Git(GitError::Command { .. }) => {
                    // git's words quote the branch's file names, which its
                    // author chose: the log gives the repository and the
                    // error's code, as every git error is logged.
                    let logged = e.logged();
                    tracing::debug!(%repo_id, "the agent's worktree could not be made from a branch: {logged}");
                    ServiceError::Git(GitError::Command {
                        stderr: "the agent's worktree could not be made from that branch"
                            .to_owned(),
                    })
                }
                e => e,
            })
    }

    /// Marks the agent closed, freeing its name and color. A worktree agent's
    /// worktree is kept; a container agent's volumes are removed (see
    /// [`Self::close_agent_with`]). Closing while a turn runs is not
    /// supported and returns `TurnInProgress`.
    ///
    /// This is `close_agent_with(id, false)`: the internal closers' and the
    /// old route's call.
    ///
    /// # Errors
    ///
    /// As [`Self::close_agent_with`].
    pub async fn close_agent(&self, id: AgentId) -> Result<(), ServiceError> {
        self.close_agent_with(id, false).await
    }

    /// Closes the agent. A container agent's volumes are asked first: work
    /// not delivered refuses `undelivered_work` unless `discard_undelivered`;
    /// an engine that cannot answer refuses with the code `undelivered_work`
    /// and the engine's sentence unless `discard_undelivered`; a work volume
    /// the engine positively did not list holds nothing and is no refusal.
    /// After the row is closed both volumes are removed (best effort, logged
    /// by agent id) and the agent's folder with them.
    ///
    /// # Errors
    ///
    /// `agent_not_found`, `agent_closed`, `turn_in_progress` as today;
    /// `undelivered_work`; the store's.
    pub async fn close_agent_with(
        &self,
        id: AgentId,
        discard_undelivered: bool,
    ) -> Result<(), ServiceError> {
        // A close waits for CLI's end, whose work is brought into the chat first.
        let _reservation = self.reserve(id, Slot::Closing).map_err(|e| match e {
            ServiceError::InCli { .. } => ServiceError::CloseInCli,
            e => e,
        })?;
        let agent = self.open_agent(id).await?;
        let in_container = super::containers::is_container(&agent);
        let engine_file = if in_container {
            self.ask_before_close(&agent, discard_undelivered).await?
        } else {
            None
        };
        self.sandbox_undelivered(&agent, discard_undelivered)
            .await?;
        self.inner.store.close_agent(id, Utc::now()).await?;
        self.inner.key_sources().forget(id);
        self.inner.maskers.forget(id);
        self.inner
            .bus
            .publish(EventKind::AgentClosed { agent_id: id });
        self.tell_closed(id).await;
        if in_container {
            self.remove_container_work(&agent, engine_file.as_deref())
                .await;
        }
        self.remove_sandbox(&agent, discard_undelivered).await;
        Ok(())
    }

    /// The gate of `program`'s starts, taken on its shared side: an intent's
    /// start or a polish pass holds the guard from before it resolves the
    /// program's environment until it has ended (a local, so every early
    /// return and a panic release it). It waits while
    /// [`Self::quiet_program`]'s window is open, and so does not resolve
    /// under one record and run under the next.
    pub async fn start_gate(&self, program: AgentProgram) -> StartGate {
        self.gate_of(program).read_owned().await
    }

    fn gate_of(&self, program: AgentProgram) -> Arc<tokio::sync::RwLock<()>> {
        self.inner.start_gates.of(program)
    }

    /// The tests' hold of `program`'s start gate: every start of it waits
    /// until the guard is dropped, as during a change of its sign-in.
    #[cfg(feature = "test-util")]
    pub async fn hold_starts(
        &self,
        program: AgentProgram,
    ) -> tokio::sync::OwnedRwLockWriteGuard<()> {
        self.gate_of(program).write_owned().await
    }

    /// Closes `program`'s start gate and reserves every open host agent of it
    /// with [`Slot::SignInChange`], for a change of its sign-in folder (a
    /// container agent, which does not use this machine's sign-in folder and
    /// keeps its session in its own volume, is left out by
    /// `Store::open_agents_of`):
    /// a message to one of them is refused as for a turn in flight, and a
    /// start of the program waits at the gate. The window holds until the
    /// returned guard is dropped (on success, on an error, on a panic and
    /// when the caller's future is dropped), after the caller has kept its
    /// change and forgotten the sessions of [`QuietProgram::agents`] in the
    /// same transaction.
    ///
    /// Refused with `TurnInProgress`, and nothing taken, while a start or a
    /// polish pass of the program is in flight or a turn (or a close) of
    /// one of its agents is.
    ///
    /// Known gap: an agent made after the open agents were listed is not
    /// reserved, so a message to it in the window runs one turn under the
    /// old record.
    ///
    /// # Errors
    ///
    /// `TurnInProgress` when something of the program is in flight, and the
    /// store's error when the open agents cannot be read.
    pub async fn quiet_program(&self, program: AgentProgram) -> Result<QuietProgram, ServiceError> {
        let gate = self
            .gate_of(program)
            .try_write_owned()
            .map_err(|_| ServiceError::TurnInProgress)?;
        let open = self.inner.store.open_agents_of(program).await?;
        let mut reservations = Vec::with_capacity(open.len());
        for agent in &open {
            // A refusal drops what was taken, with the gate.
            let held = self
                .reserve(agent.id, Slot::SignInChange)
                .map_err(|_| ServiceError::TurnInProgress)?;
            reservations.push(held);
        }
        Ok(QuietProgram {
            agents: open.iter().map(|agent| agent.id).collect(),
            _reservations: reservations,
            _gate: gate,
        })
    }

    /// Sets the agent's own model and thinking level, which its turns use
    /// over the runtime's: a member `patch` leaves out keeps what is stored,
    /// and `null` returns it to the runtime's. Only the members it names are
    /// written, in one step, so two patches at once never undo each other's.
    /// Publishes the agent as it is then (`agent_updated`) and answers it. A
    /// turn in flight is not refused: the next turn uses the choice. Logs
    /// nothing.
    ///
    /// # Errors
    ///
    /// In this order, each before anything is written: `agent_not_found`;
    /// `agent_closed`; `invalid_model`, a model that is not a model name;
    /// `effort_unsupported`, a thinking level for a program that lists none
    /// (with no program status connected, every level passes). An agent
    /// closed or removed between those checks and the write is refused as
    /// `agent_closed` or `agent_not_found`, with nothing written. Then the
    /// store's.
    pub async fn update_agent(
        &self,
        id: AgentId,
        patch: AgentPatch,
    ) -> Result<Agent, ServiceError> {
        let agent = self.open_agent(id).await?;
        if let Some(Some(model)) = &patch.model {
            if !is_model_name(model) {
                return Err(ServiceError::InvalidModel);
            }
        }
        if matches!(patch.effort, Some(Some(_)))
            && self
                .programs()
                .is_some_and(|programs| programs.efforts_of(agent.program).is_empty())
        {
            return Err(ServiceError::EffortUnsupported);
        }
        if !self
            .inner
            .store
            .patch_agent_turn_settings(id, &patch)
            .await?
        {
            // Closed or removed since it was read: refused as such.
            return Err(match self.open_agent(id).await {
                Err(refused) => refused,
                Ok(_) => ServiceError::AgentNotFound,
            });
        }
        let agent = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        self.inner
            .bus
            .publish(EventKind::AgentUpdated(agent.clone()));
        Ok(agent)
    }

    /// Loads an agent that exists and is not closed.
    pub(crate) async fn open_agent(&self, id: AgentId) -> Result<Agent, ServiceError> {
        let agent = self
            .inner
            .store
            .get_agent(id)
            .await?
            .ok_or(ServiceError::AgentNotFound)?;
        if agent.closed_at.is_some() {
            return Err(ServiceError::AgentClosed);
        }
        Ok(agent)
    }
}

/// What [`AgentService::place_new_agent`] made: where the agent works, its
/// branch, and the branch or commit that one was made from.
pub(super) struct Placed {
    pub(super) worktree_path: PathBuf,
    pub(super) branch: Option<String>,
    pub(super) base: Option<String>,
    /// The agent's working copy is its tool's own: only the branch (at
    /// `base`) and an empty folder were made here, and no worktree.
    pub(super) own_copy: bool,
}

impl Placed {
    /// A worktree on a branch, else the repository's folder itself.
    pub(super) fn isolation(&self) -> Isolation {
        if self.branch.is_some() {
            Isolation::Worktree
        } else {
            Isolation::Folder
        }
    }
}

/// The isolation of a new agent (decision 14). `asked` is the request's;
/// absent, a plain repository's agent works in its folder, one from a `base`
/// (`from_branch`) in a worktree, and any other as `default`, which a `folder`
/// stored by hand (plan 1 passes stored values through unchecked) reads as
/// `worktree` on a repository with source control. Asked, `folder` on a
/// repository with source control is `InvalidIsolation`, and `worktree` or
/// `container` on a plain one is `NeedsSourceControl`. A container agent
/// from a `base` is made here as asked and refused `container_from_branch`
/// by [`AgentService::create_agent_from_branch_with`].
///
/// # Errors
///
/// `InvalidIsolation` and `NeedsSourceControl`, as above.
pub(super) fn new_agent_isolation(
    asked: Option<Isolation>,
    plain: bool,
    from_branch: bool,
    default: Isolation,
) -> Result<Isolation, ServiceError> {
    if plain {
        return match asked {
            None | Some(Isolation::Folder) => Ok(Isolation::Folder),
            Some(_) => Err(ServiceError::NeedsSourceControl),
        };
    }
    match asked {
        Some(Isolation::Folder) => Err(ServiceError::InvalidIsolation),
        Some(chosen) => Ok(chosen),
        None if from_branch => Ok(Isolation::Worktree),
        None => Ok(match default {
            Isolation::Folder => Isolation::Worktree,
            other => other,
        }),
    }
}

/// The isolation and the sandbox a new agent of `repo` gets with none asked
/// for under `defaults`, read already: what
/// [`AgentService::new_agent_place`] answers with this daemon's.
///
/// # Errors
///
/// As `create_agent_with_sandbox`'s isolation and sandbox refusals.
pub fn default_place(
    repo: &Repo,
    defaults: &helmsmith_protocol::intent::AgentDefaults,
) -> Result<(Isolation, Option<SandboxKind>), ServiceError> {
    agent_place(repo, false, (None, None), defaults)
}

/// The isolation and the sandbox of a new agent of `repo`: those `asked`
/// for, else `defaults`' (the isolation first, then the sandbox, which a
/// container agent never has).
fn agent_place(
    repo: &Repo,
    from_branch: bool,
    asked: (Option<Isolation>, Option<SandboxChoice>),
    defaults: &helmsmith_protocol::intent::AgentDefaults,
) -> Result<(Isolation, Option<SandboxKind>), ServiceError> {
    let isolation = new_agent_isolation(
        asked.0,
        repo.is_plain(),
        from_branch,
        defaults.isolation.default,
    )?;
    let sandbox = new_agent_sandbox(asked.1, isolation, defaults.isolation.sandbox.default)?;
    Ok((isolation, sandbox))
}

/// The one working copy a read gives `agent` of `repo`, an agent with no
/// set: its repository's folder name, its branch, and the base its changes
/// are counted against (its intent's base, from `opts`, else the
/// repository's default branch; none for a plain repository). What a
/// creator answers when the read-back of the agent it saved fails.
pub fn own_copy(repo: &Repo, agent: &Agent, opts: &CreateAgentOptions) -> AgentCopy {
    copy_with_base(repo, agent, opts.intent_id.and(opts.base.as_deref()))
}

/// [`own_copy`] with the intent's base given.
pub fn copy_with_base(repo: &Repo, agent: &Agent, intent_base: Option<&str>) -> AgentCopy {
    AgentCopy {
        repo_id: repo.id,
        name: repo_folder_name(&repo.path),
        branch: agent.branch.clone(),
        base: (!repo.is_plain())
            .then(|| helmsmith_repositories_service::base_branch_of(intent_base, repo)),
    }
}

/// Whether [`AgentService::create_agent_at`] makes the agent of `repo` in a
/// session's set: a repository with source control, no intent, no branch
/// fixed by the caller, and either no `base` or a `commit` (an agent made
/// from a branch). The caller has decided it gets no container, and either no
/// sandbox or Strands Box (the set made on this computer; for Strands Box,
/// the box's project its folder) or Docker Sandboxes (the set cloned in its
/// sandbox, [`AgentService::plan_sandbox_session_set`]).
pub(super) fn works_in_a_session_set(
    repo: &Repo,
    opts: &CreateAgentOptions,
    commit: Option<&FromCommit>,
) -> bool {
    !repo.is_plain() && opts_allow_a_session_set(opts, commit)
}

/// [`works_in_a_session_set`]'s tests of `opts` and `commit` alone, which read nothing: no
/// intent, no branch fixed by the caller, and either no `base` or a `commit`.
pub(super) fn opts_allow_a_session_set(
    opts: &CreateAgentOptions,
    commit: Option<&FromCommit>,
) -> bool {
    opts.intent_id.is_none() && opts.branch.is_none() && (opts.base.is_none() || commit.is_some())
}

/// `agent/<lowercase name, spaces as dashes>-<first 8 hex digits of the id>`.
pub(super) fn agent_branch(name: &str, id: AgentId) -> String {
    let hex = id.0.simple().to_string();
    format!("agent/{}-{}", name_slug(name), &hex[..8])
}

/// The lowercase name with its spaces as dashes.
fn name_slug(name: &str) -> String {
    name.to_lowercase().replace(' ', "-")
}

/// The branch of a worktree agent whose tool is given the branch's folder:
/// `agent/<h>/<slug of name>` when none is `chosen`, else the chosen name with
/// `<h>` as the folder after its first segment (`a/b` is `a/<h>/b`; one segment
/// `b` is `agent/<h>/b`). `h` is the first 8 hex digits of the agent id, so no
/// other agent's branch is in the folder.
pub(super) fn boxed_branch(chosen: Option<&str>, name: &str, id: AgentId) -> String {
    let hex = id.0.simple().to_string();
    let h = &hex[..8];
    match chosen {
        None => format!("agent/{h}/{}", name_slug(name)),
        Some(chosen) => match chosen.split_once('/') {
            Some((first, rest)) => format!("{first}/{h}/{rest}"),
            None => format!("agent/{h}/{chosen}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Isolation::{Container, Folder, Worktree};

    /// The row's answer: the isolation, or the refusal's code.
    fn decided(
        asked: Option<Isolation>,
        plain: bool,
        from_branch: bool,
        default: Isolation,
    ) -> Result<Isolation, &'static str> {
        new_agent_isolation(asked, plain, from_branch, default)
            .map_err(|refused| refused.status_and_code().1)
    }

    #[test]
    fn a_new_agent_s_isolation_is_decided_by_decision_14() {
        let invalid = Err("invalid_isolation");
        let needs = Err("needs_source_control");
        let rows = [
            (None, true, false, Container, Ok(Folder)),
            (None, false, false, Container, Ok(Container)),
            (None, false, true, Container, Ok(Worktree)),
            (None, false, false, Worktree, Ok(Worktree)),
            // A `folder` default stored by hand reads as a worktree.
            (None, false, false, Folder, Ok(Worktree)),
            (Some(Folder), true, false, Container, Ok(Folder)),
            (Some(Folder), false, false, Worktree, invalid),
            (Some(Worktree), false, false, Container, Ok(Worktree)),
            (Some(Worktree), true, false, Worktree, needs),
            (Some(Container), true, false, Worktree, needs),
            (Some(Container), false, false, Worktree, Ok(Container)),
            // `create_agent_from_branch_with` refuses this one `container_from_branch`, later.
            (Some(Container), false, true, Worktree, Ok(Container)),
        ];
        for (asked, plain, from_branch, default, answer) in rows {
            assert_eq!(
                decided(asked, plain, from_branch, default),
                answer,
                "{asked:?} plain {plain} from a branch {from_branch} default {default:?}"
            );
        }
    }

    #[test]
    fn a_boxed_branch_gets_a_folder_of_the_agent_s_own() {
        let id = AgentId::new();
        let h = &id.0.simple().to_string()[..8];
        assert_eq!(
            boxed_branch(None, "Mercury", id),
            format!("agent/{h}/mercury")
        );
        assert_eq!(
            boxed_branch(Some("intent/fix-login"), "Mercury", id),
            format!("intent/{h}/fix-login")
        );
        assert_eq!(
            boxed_branch(Some("intent/fix-login-1a2b"), "Mercury", id),
            format!("intent/{h}/fix-login-1a2b")
        );
        assert_eq!(
            boxed_branch(Some("fix"), "Mercury", id),
            format!("agent/{h}/fix")
        );
        // A name with a space is slugged as every agent's branch is.
        assert_eq!(
            boxed_branch(None, "Alpha Centauri", id),
            format!("agent/{h}/alpha-centauri")
        );
    }

    #[test]
    fn a_new_agent_s_place_follows_the_defaults_it_is_given() {
        use helmsmith_protocol::intent::AgentDefaults;
        let repo = Repo {
            id: helmsmith_protocol::ids::RepoId::new(),
            path: "/path/to/alpha".into(),
            source_control: Some(helmsmith_protocol::agent::SourceControl::Git {
                default_branch: "main".into(),
            }),
            created_at: chrono::Utc::now(),
        };
        let mut defaults = AgentDefaults::default();
        defaults.isolation.default = Container;
        assert_eq!(
            default_place(&repo, &defaults).ok(),
            Some((Container, None))
        );
        defaults.isolation.default = Worktree;
        defaults.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
        assert_eq!(
            default_place(&repo, &defaults).ok(),
            Some((Worktree, Some(SandboxKind::StrandsBox)))
        );
    }

    /// With nothing asked, no default refuses a place: a follow-up's note
    /// and an automatic run read a refusal as a place they may not use, and
    /// that branch is reached only if this changes.
    #[test]
    fn a_new_agent_s_place_with_nothing_asked_is_never_refused() {
        use helmsmith_protocol::intent::AgentDefaults;
        let repo = |source_control| Repo {
            id: helmsmith_protocol::ids::RepoId::new(),
            path: "/path/to/alpha".into(),
            source_control,
            created_at: chrono::Utc::now(),
        };
        let git = Some(helmsmith_protocol::agent::SourceControl::Git {
            default_branch: "main".into(),
        });
        let sandboxes = [
            None,
            Some(SandboxKind::StrandsBox),
            Some(SandboxKind::DockerSandboxes),
        ];
        for repo in [repo(git), repo(None)] {
            for isolation in [Folder, Worktree, Container] {
                for sandbox in sandboxes {
                    let mut defaults = AgentDefaults::default();
                    defaults.isolation.default = isolation;
                    defaults.isolation.sandbox.default = sandbox;
                    assert!(
                        default_place(&repo, &defaults).is_ok(),
                        "plain {} default {isolation:?} sandbox {sandbox:?}",
                        repo.is_plain()
                    );
                }
            }
        }
    }

    #[test]
    fn the_refusal_of_a_folder_carries_the_designs_sentence() {
        let refused = new_agent_isolation(Some(Folder), false, false, Worktree)
            .expect_err("a folder on a repository with source control is refused");
        assert_eq!(refused.to_string(), INVALID_ISOLATION);
        assert_eq!(refused.logged(), INVALID_ISOLATION);
    }
}
