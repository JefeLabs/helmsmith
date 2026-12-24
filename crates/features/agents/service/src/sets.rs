//! An agent's set of working copies: deciding a chat agent's set, making
//! each copy one repository at a time, saving the agent with its session and
//! its copies in one transaction, and taking back what a creation made when
//! it cannot be made whole.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use helmsmith_protocol::agent::AgentCopy;
use helmsmith_protocol::feedback::{FeedbackSettings, FEEDBACK_KEY};
use helmsmith_protocol::ids::{WorkSessionId, WorkingCopyId};
use helmsmith_protocol::intent::{CopyLine, Intent};

use super::agents::{agent_branch, boxed_branch};
use super::containers::Making;
use super::set_brief::{session_append, SetBrief};
use super::*;
use crate::copy_settings::{copy_local_settings, settings_hash, LocalCopy};
use crate::references::ReferenceCopies;
use crate::rows::agents::AgentRows;
use crate::rows::working_copies::{CopyRow, NewCopy, WorkingCopyRows};
use crate::working_copies::{
    boxed_branch_refused, boxed_unit_branch, boxed_unit_refused, branch_checked_out, branch_taken,
    copy_failed, copy_names, in_the_way, intent_members, session_members, stopping, unit_branch,
    unusable, Member, SetCode, SetRefusal, UnitKind, Unusable,
};
use helmsmith_isolation_service::sandbox::grant_folder;
use helmsmith_kernel::git::{CopyRecord, HostGit};
use helmsmith_kernel::paths::UnitKey;
use helmsmith_protocol::skill_packs::{RoleName, WorkRole};
use helmsmith_repositories_service::meta::{readable_meta_repo, ReadMeta};
use helmsmith_repositories_service::rows::repos::RepoRows;
use helmsmith_repositories_service::RepositoryError;

/// What a set's member whose repository's row cannot be read is answered
/// with: as any row the store cannot read, a fixed sentence, never the row's
/// text or the parser's.
const UNREADABLE_SET_REPOSITORY: &str = "a repository of this set cannot be read";

/// Where a copy of the set is, or will be.
pub enum CopyPlace {
    /// A copy made by this creation, at the place no row of the unit holds.
    New(Cut),
    /// The unit's live copy, its folder there: kept as it is, nothing made.
    Reuse(CopyRow),
    /// The unit's live copy whose folder is gone: made again by this
    /// creation, its old row marked removed when the new one is saved.
    Remake(CopyRow, Cut),
    /// A worktree of the repository left at the place on the unit's branch,
    /// with no row: given one, nothing made.
    Adopt,
}

impl CopyPlace {
    /// Whether this creation checks the unit's branch out as it is, already
    /// in the repository, at the copy's place.
    fn on_branch(&self) -> bool {
        matches!(
            self,
            Self::New(Cut::OnBranch) | Self::Remake(_, Cut::OnBranch)
        )
    }
}

/// How a copy this creation makes gets its branch.
#[derive(Clone, Copy)]
pub enum Cut {
    /// The unit's branch is made here, from the member's `start`.
    FromStart,
    /// The unit's branch is already in the repository, and checked out as it
    /// is: never deleted by this creation.
    OnBranch,
}

/// How [`AgentService::make_copies`] makes each copy of a set.
#[derive(Clone, Copy)]
struct CopyHow {
    /// The start has a sandbox: no local settings file is copied.
    sandboxed: bool,
    /// How a copy on the unit's branch as it is ([`Cut::OnBranch`]) is checked out.
    on_branch: git::Checkout,
}

/// One repository of a set, decided and checked.
pub struct Planned {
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
    /// Its row's place in the unit's order.
    pub ord: i64,
}

/// A set decided and checked before anything is made: its members in the
/// set's order, the primary first.
pub struct SetPlan {
    /// The unit the set is made in; `None`: a new session.
    pub unit: Option<UnitKey>,
    /// The unit's branch; `None`: the agent's own ([`agent_branch`]).
    pub branch: Option<String>,
    pub members: Vec<Planned>,
    /// Live copies of the unit outside the set: kept, and named but for
    /// `left_out_meta`'s and those with no folder here (a copy left in a
    /// sandbox).
    pub outside: Vec<CopyRow>,
    /// META's copy name when it is in the set and is not the primary.
    pub meta: Option<String>,
    /// The runtime's META when its copy is not in the set (an intent's set
    /// that left it out): a live copy of it is kept, and never named.
    pub left_out_meta: Option<RepoId>,
    /// How many of the runtime's repositories have no copy, past the most a
    /// set holds.
    pub left_out: usize,
    /// The copy names of the members left out of a Strands Box set because their git setup
    /// cannot be shared into a box ([`AgentService::box_left_out`]); empty for every other
    /// set.
    pub unshared: Vec<String>,
    /// Whether the unit's branch may hold commits a sandboxed agent wrote: an agent of the
    /// unit, open or closed, ran in a sandbox or a container. A copy checked out on that
    /// branch as it is ([`Cut::OnBranch`]) then runs nothing of the repository's
    /// ([`git::Checkout::FromSandbox`]).
    pub branch_from_sandbox: bool,
}

impl SetPlan {
    /// What the set is made for: an intent's unit, else a chat agent's
    /// session (a new one when the plan names no unit).
    pub(super) fn kind(&self) -> UnitKind {
        match self.unit {
            Some(UnitKey::Intent(_)) => UnitKind::Intent,
            Some(UnitKey::Session(_)) | None => UnitKind::Session,
        }
    }

    /// The brief's view of the set once its branch is known: every live copy, the set's
    /// first, but a copy of META when it was left out and a copy with no folder here (one
    /// left in a sandbox), which is never at `../<name>`.
    pub fn brief(&self, branch: &str) -> SetBrief {
        let members = self.members.iter().map(|m| CopyLine {
            name: m.name.clone(),
            branch: branch.to_owned(),
            base: m.base.clone(),
        });
        let outside = self
            .outside
            .iter()
            .filter(|c| Some(c.repo_id) != self.left_out_meta && c.path.is_some())
            .map(|c| CopyLine {
                name: c.name.clone(),
                branch: c.branch.clone(),
                base: c.base.clone(),
            });
        SetBrief {
            copies: members.chain(outside).collect(),
            meta: self.meta.clone(),
            left_out: self.left_out,
            unshared: self.unshared.clone(),
        }
    }
}

/// Who a making is for: an agent, or an intent's unit, which makes copies
/// and no agent (a flow run's integration copies). Its log lines name
/// `agent_id` or `intent_id` to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Maker {
    Agent(AgentId),
    Unit(IntentId),
}

impl Maker {
    /// Logs `line` at `warn`, with the maker's field.
    fn warn(&self, line: &str) {
        match self {
            Maker::Agent(agent_id) => tracing::warn!(agent_id = %agent_id, "{line}"),
            Maker::Unit(intent_id) => tracing::warn!(intent_id = %intent_id, "{line}"),
        }
    }

    /// Logs `line` at `debug`, with the maker's field.
    fn debug(&self, line: &str) {
        match self {
            Maker::Agent(agent_id) => tracing::debug!(agent_id = %agent_id, "{line}"),
            Maker::Unit(intent_id) => tracing::debug!(intent_id = %intent_id, "{line}"),
        }
    }
}

/// What a creation holds from its reservation on: the agent's name, colour
/// and id (kept from every other choice until it is dropped; none of them
/// for a unit's making), its unit, its branch and the unit's `worktree/`
/// folder.
pub(super) struct Held {
    _making: Option<Making>,
    pub(super) maker: Maker,
    pub(super) name: String,
    pub(super) color: AgentColor,
    pub(super) unit: UnitKey,
    pub(super) branch: String,
    pub(super) worktree: PathBuf,
}

impl Held {
    /// The id of the agent this making makes. A unit's making makes no
    /// agent and never asks: its intent's id stands in, and no agent row is
    /// ever written with it.
    pub(super) fn agent_id(&self) -> AgentId {
        match self.maker {
            Maker::Agent(id) => id,
            Maker::Unit(intent) => AgentId(intent.0),
        }
    }
}

/// A copy this creation made, or adopted: each gets a row.
pub(super) struct Made {
    /// Its member's place in the set.
    pub(super) at: usize,
    place: PathBuf,
    /// Its entry in the repository's git folder, read once it was made.
    pub(super) git_entry: Option<String>,
    /// The commit its branch pointed at once this creation made the branch;
    /// `None` when it made no branch, or the commit could not be read, and a
    /// take-back then keeps the branch.
    made_at: Option<String>,
    /// Whether this creation made its folder: only those are taken back.
    made_here: bool,
    /// It was checked out with [`git::Checkout::FromSandbox`], or adopted where this start
    /// would have checked it out so ([`AgentService::adopt_copy`]): its row is marked so.
    from_sandbox: bool,
    /// The hash of the local settings this creation copied into it
    /// ([`crate::copy_settings::settings_hash`]); `None` when none was copied.
    settings_hash: Option<String>,
    /// A reviewer's or checker's copy this creation checked out, as recorded right after
    /// ([`git::record_baseline`]); `None` for any other.
    review_baseline: Option<Vec<u8>>,
}

impl AgentService {
    /// A chat agent of `repo` (with source control, no sandbox) in a set of every repository
    /// of this runtime that can join it.
    ///
    /// The usable ones have source control and a folder at their path, in
    /// the order they were added: `repo` first, then the others that can
    /// join ([`Self::joinable`]), at most
    /// [`MAX_SET_COPIES`](helmsmith_protocol::agent::MAX_SET_COPIES) (the
    /// runtime's META among them, which a row that cannot be read, or a
    /// META left out, leaves unnamed). A repository whose row cannot be read
    /// is left out, and fails nothing. Each copy is cut from its
    /// repository's default branch, but with `commit` the primary's, from
    /// that commit in a checkout that runs no hook on the content, and for a
    /// branch a sandboxed agent may have written no filter either, as
    /// `commit` says ([`FromCommit`]), whose git errors pass through as a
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
        commit: Option<FromCommit>,
    ) -> Result<Agent, ServiceError> {
        let plan = self
            .plan_session_set(repo, commit, PlanGit::Isolated)
            .await?;
        self.make_set_agent(plan, opts).await
    }

    /// The set of a chat agent of `repo`, as [`Self::create_session_set_agent`] decides it,
    /// before anything is made: for a new session, on the agent's own branch. Its reads of
    /// git run `plan_git`'s.
    ///
    /// # Errors
    ///
    /// The store's.
    pub(super) async fn plan_session_set(
        &self,
        repo: Repo,
        commit: Option<FromCommit>,
        plan_git: PlanGit,
    ) -> Result<SetPlan, ServiceError> {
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
        let usable = self.joinable(repo.id, usable, plan_git).await?;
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
            .zip(0_i64..)
            .map(|((member, name), ord)| session_copy(member, name, ord, commit.as_ref()))
            .collect();
        Ok(SetPlan {
            unit: None,
            branch: None,
            members,
            outside: Vec::new(),
            meta,
            left_out_meta: None,
            left_out,
            unshared: Vec::new(),
            // A new session: no agent has worked on its branch.
            branch_from_sandbox: false,
        })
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
    /// sandboxed folder agent opened since holds. git is `plan_git`'s.
    ///
    /// # Errors
    ///
    /// The store's.
    async fn joinable(
        &self,
        primary: RepoId,
        usable: Vec<Repo>,
        plan_git: PlanGit,
    ) -> Result<Vec<Repo>, ServiceError> {
        let unheld = self.not_under_folder_agents(primary, usable).await?;
        let mut joinable = Vec::with_capacity(unheld.len());
        for repo in unheld {
            if repo.id != primary && plan_git.names_no_commit(&repo).await {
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
        let users = self.inner.repo_coord.users();
        self.inner
            .repo_coord
            .with_create_lock(|| async move {
                let mut kept = Vec::with_capacity(repos.len());
                for repo in repos {
                    if repo.id != primary && under_folder_agents(users, &repo).await? {
                        LeftOut::FolderAgent.log(repo.id);
                        continue;
                    }
                    kept.push(repo);
                }
                Ok(kept)
            })
            .await
    }

    /// Reserves the agent's name and colour, makes the plan's copies one repository at a
    /// time (each new copy, and each made again; an adopted one given its row; one kept as
    /// it is untouched), and saves the agent, its session and its copies in one transaction;
    /// on a failure from the making on, takes back what it made.
    ///
    /// The repositories are checked (each read again, with source control,
    /// its folder there, and no sandboxed folder agent holding its git
    /// folders) under the creation lock when the name is reserved and again
    /// just before the rows are saved. No copy is made under the creation
    /// lock, and each under its own repository's git lock alone, whose wait
    /// the daemon's stop cuts short. What is taken back, after the creation
    /// lock is dropped and newest first, is only what this call made: each
    /// copy (its folder whole, then the branch this call made while it still
    /// points at the commit it was made at), then the unit's `worktree/`
    /// folder and the unit's folder while they are empty.
    ///
    /// A start in Strands Box (`opts.sandbox`) is made by
    /// [`Self::make_boxed_set_agent`]: the same copies, then the box prepared with a grant
    /// for each. Any other sandbox is not available here.
    ///
    /// # Errors
    ///
    /// A set's refusals ([`ServiceError::Set`]): `repository_unusable`,
    /// `worktree_exists`, `branch_exists` and `git_error`, each logged by its
    /// code and the git error's, and `working_copies_unavailable` while the
    /// daemon stops, logged by its code; a git error of a copy whose errors
    /// pass through, as git gave it; the sandboxed folder agents' refusal;
    /// the store's; a Strands Box start's, as [`Self::make_boxed_set_agent`]'s.
    pub async fn make_set_agent(
        &self,
        plan: SetPlan,
        opts: CreateAgentOptions,
    ) -> Result<Agent, ServiceError> {
        match opts.sandbox {
            None => {}
            Some(SandboxKind::StrandsBox) => return self.make_boxed_set_agent(plan, opts).await,
            Some(kind) => return Err(super::sandboxes::not_available(kind)),
        }
        let held = self.reserve_set_agent(&plan, false).await?;
        let mut made = Vec::new();
        let mut saved = false;
        let created = self
            .make_and_save(&plan, &opts, &held, &mut made, &mut saved)
            .await;
        // Once the rows are saved, the copies are the agent's whatever
        // happens after.
        if created.is_err() && !saved {
            if opts.references.is_some() {
                // What this call wrote of `.references` goes too, so the
                // unit's `worktree/` can be taken back when it is empty.
                let _ = self.remove_unit_references(&plan, &held).await;
            }
            self.take_back_set(&plan, &held, &made).await;
        }
        created
    }

    /// Each copy in `made` this creation checked out from its start (made here, with the
    /// commit it was cut at) recorded as it is now ([`git::record_baseline`]); an adopted
    /// copy, or one made on the unit's branch as it was, gets none and reads unread. One
    /// that cannot be recorded gets none too.
    async fn record_baselines(&self, plan: &SetPlan, held: &Held, made: &mut [Made]) {
        let time = git::local_timeout().min(crate::agent_files::COPY_READ_TIME);
        for copy in made
            .iter_mut()
            .filter(|copy| copy.made_here && copy.made_at.is_some())
        {
            let Some(member) = plan.members.get(copy.at) else {
                continue;
            };
            copy.review_baseline =
                match crate::agent_files::open_copy_folder(&held.worktree, &member.name).await {
                    Some(folder) => git::record_baseline(folder, time).await,
                    None => None,
                };
            if copy.review_baseline.is_none() {
                held.maker
                    .warn("a reviewer's copy could not be recorded; its check will read unread");
            }
        }
    }

    /// The names of the unit's live copies once `plan`'s set is made: its
    /// members' and those outside it.
    fn unit_copy_names(plan: &SetPlan) -> Vec<String> {
        plan.members
            .iter()
            .map(|m| m.name.clone())
            .chain(plan.outside.iter().map(|c| c.name.clone()))
            .collect()
    }

    /// `refs` written to the unit's `worktree/.references`, replacing what
    /// is there ([`crate::references::write_references`]), on the blocking
    /// pool. A failure is [`ServiceError::ReferencesNotCopied`], logged by its
    /// code and the I/O error's kind.
    async fn write_unit_references(
        &self,
        plan: &SetPlan,
        held: &Held,
        refs: &ReferenceCopies,
    ) -> Result<(), ServiceError> {
        let worktree = held.worktree.clone();
        let names = Self::unit_copy_names(plan);
        let refs = refs.clone();
        let written = tokio::task::spawn_blocking(move || {
            crate::references::write_references(&worktree, &refs, &names)
        })
        .await
        .unwrap_or_else(|_| Err(std::io::Error::other("the copy's task ended")));
        written.map_err(|e| {
            let refused = ServiceError::ReferencesNotCopied(e.kind());
            held.maker.warn(&format!(
                "an intent's references were not copied: {}",
                refused.logged()
            ));
            refused
        })
    }

    /// The unit's `worktree/.references` removed, as
    /// [`Self::write_unit_references`] reports a failure.
    pub(super) async fn remove_unit_references(
        &self,
        plan: &SetPlan,
        held: &Held,
    ) -> Result<(), ServiceError> {
        let worktree = held.worktree.clone();
        let names = Self::unit_copy_names(plan);
        let removed = tokio::task::spawn_blocking(move || {
            crate::references::remove_references(&worktree, &names)
        })
        .await
        .unwrap_or_else(|_| Err(std::io::Error::other("the removal's task ended")));
        removed.map_err(|e| {
            let refused = ServiceError::ReferencesNotCopied(e.kind());
            held.maker.warn(&format!(
                "an intent's old references were not removed: {}",
                refused.logged()
            ));
            refused
        })
    }

    /// What [`Self::make_set_agent`] does once the name is held: the unit's
    /// folders, each copy in the set's order (made, made again, adopted, or
    /// kept as it is), then the agent saved. `saved` is set once the rows are
    /// stored. The daemon's stop is looked at before each copy and before the
    /// save, and raced with each wait for a repository's git lock: a stop
    /// ends the making with [`stopped`], and the caller takes back what it
    /// made.
    async fn make_and_save(
        &self,
        plan: &SetPlan,
        opts: &CreateAgentOptions,
        held: &Held,
        made: &mut Vec<Made>,
        saved: &mut bool,
    ) -> Result<Agent, ServiceError> {
        self.make_copies(plan, held, made, opts.sandbox.is_some())
            .await?;
        // A reviewer's or checker's copies this creation checked out, as they are before
        // any turn: kept with their rows, before the agent exists.
        let reviews = opts
            .role
            .as_ref()
            .and_then(RoleName::work_role)
            .is_some_and(|role| matches!(role, WorkRole::Reviewer | WorkRole::Checker));
        if reviews {
            self.record_baselines(plan, held, made).await;
        }
        // Before the rows: a write that fails makes no agent.
        if let Some(refs) = &opts.references {
            self.write_unit_references(plan, held, refs).await?;
        }
        self.save_set_agent(plan, opts, held, made, saved).await
    }

    /// The unit's folders, then each copy in the set's order (made, made again, adopted, or
    /// kept as it is), the daemon's stop looked at before each copy and once more after the
    /// last, as [`Self::make_and_save`] says. `sandboxed`: the start has a sandbox, so no
    /// local settings file is copied. A copy on the unit's branch as it is runs nothing of
    /// its repository's ([`git::Checkout::FromSandbox`]) when the start has a sandbox or a
    /// sandboxed agent may have written the branch ([`SetPlan::branch_from_sandbox`]).
    pub(super) async fn make_copies(
        &self,
        plan: &SetPlan,
        held: &Held,
        made: &mut Vec<Made>,
        sandboxed: bool,
    ) -> Result<(), ServiceError> {
        self.make_unit_folders(plan, held).await?;
        let how = CopyHow {
            sandboxed,
            on_branch: if sandboxed || plan.branch_from_sandbox {
                git::Checkout::FromSandbox
            } else {
                git::Checkout::Configured
            },
        };
        for (at, member) in plan.members.iter().enumerate() {
            self.unless_stopping(&held.maker)?;
            match &member.place {
                CopyPlace::New(cut) | CopyPlace::Remake(_, cut) => {
                    self.make_copy(member, at, *cut, held, made, how).await?;
                }
                CopyPlace::Adopt => self.adopt_copy(member, at, held, made, how).await?,
                CopyPlace::Reuse(_) => {}
            }
        }
        self.unless_stopping(&held.maker)
    }

    /// [`stopped`] once the daemon is stopping, logged by its code for the
    /// making of `maker`.
    pub(super) fn unless_stopping(&self, maker: &Maker) -> Result<(), ServiceError> {
        if self.inner.tasks.is_cancelled() {
            return Err(stopped(maker));
        }
        Ok(())
    }

    /// `repo`'s git lock, its wait raced with the daemon's stop, which ends
    /// it with [`stopped`].
    pub(super) async fn git_lock_or_stop(
        &self,
        repo: &Repo,
        maker: &Maker,
    ) -> Result<Option<helmsmith_kernel::repo_lock::RepoGuard>, ServiceError> {
        tokio::select! {
            biased;
            () = self.inner.tasks.token().cancelled() => Err(stopped(maker)),
            held = self.inner.repo_coord.git_lock_of(repo) => Ok(held),
        }
    }

    /// Under the creation lock: the repositories checked, then the name,
    /// colour and id chosen and held, the unit (the plan's, or a new
    /// session) and its branch (the plan's, or the agent's own: in a folder
    /// of its own, [`boxed_branch`], when `boxed`, a Strands Box start).
    pub(super) async fn reserve_set_agent(
        &self,
        plan: &SetPlan,
        boxed: bool,
    ) -> Result<Held, ServiceError> {
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                self.check_set_repos(plan.kind(), &members_of(plan)).await?;
                let open = self.inner.store.list_agents(false).await?;
                let (names, colors) = self.inner.taken(&open);
                let name = next_agent_name(&PLANETS, &names);
                let color = next_color(&colors);
                let id = AgentId::new();
                let making = Making::reserve(&self.inner, id, name.clone(), color);
                let unit = plan
                    .unit
                    .unwrap_or_else(|| UnitKey::Session(WorkSessionId::new()));
                let branch = match &plan.branch {
                    Some(branch) => branch.clone(),
                    None if boxed => boxed_branch(None, &name, id),
                    None => agent_branch(&name, id),
                };
                Ok(Held {
                    _making: Some(making),
                    maker: Maker::Agent(id),
                    name,
                    color,
                    unit,
                    worktree: self.inner.paths.unit_worktree_dir(&unit),
                    branch,
                })
            })
            .await
    }

    /// Each member's repository (its copy's name, its repository), the
    /// primary first, read again: a row that cannot be read is the store's
    /// error with [`UNREADABLE_SET_REPOSITORY`], logged by the repository's
    /// id and the error's class; gone, without source control or with no
    /// folder at its path is `repository_unusable`, its sentence the one for
    /// a set made for `kind`; then refused while an open sandboxed folder
    /// agent holds one of its git folders, or it cannot be checked against
    /// one: for a member other than the primary, that refusal's sentence
    /// starts with the member's name (the log says its code and the
    /// repository's id). The caller holds the creation lock.
    pub(super) async fn check_set_repos(
        &self,
        kind: UnitKind,
        members: &[(&str, &Repo)],
    ) -> Result<(), ServiceError> {
        let store = &self.inner.store;
        for (at, &(name, member)) in members.iter().enumerate() {
            let read = match store.get_repo(member.id).await {
                Err(e @ StoreError::Corrupt(_)) => {
                    tracing::warn!(repo_id = %member.id, class = e.class(), "a repository of a set cannot be read");
                    let fixed = StoreError::Corrupt(UNREADABLE_SET_REPOSITORY.to_owned());
                    return Err(fixed.into());
                }
                read => read?,
            };
            let why = match read {
                None => Some(Unusable::NotOnThisRuntime),
                Some(repo) if repo.is_plain() => Some(Unusable::NoSourceControl),
                Some(repo) if !is_folder(&repo.path).await => Some(Unusable::FolderGone),
                Some(_) => None,
            };
            if let Some(why) = why {
                let refused = ServiceError::Set(unusable(kind, Some(name), why));
                tracing::debug!("{}", refused.logged());
                return Err(refused);
            }
            helmsmith_repositories_service::repo_coord::refuse_repo_under_folder_agents(
                self.inner.repo_coord.users(),
                Some(member.id),
                &member.path,
                helmsmith_repositories_service::repo_coord::GIT_FOLDER_OPEN,
                helmsmith_repositories_service::repo_coord::COULD_NOT_CHECK,
            )
            .await
            .map_err(|e| match e {
                RepositoryError::Sandbox(refusal) if at > 0 => {
                    RepositoryError::Sandbox(SandboxRefusal {
                        sentence: format!("{name}: {}", refusal.sentence),
                        ..refusal
                    })
                }
                other => other,
            })?;
        }
        Ok(())
    }

    /// The unit's folder and its `worktree/`, made where they are missing.
    /// Either one there that is not a folder (a file, a link) is in the way
    /// of the set's first copy: both are looked at, links not followed,
    /// before anything is made, so nothing is made inside a link's target.
    async fn make_unit_folders(&self, plan: &SetPlan, held: &Held) -> Result<(), ServiceError> {
        let unit_dir = self.inner.paths.unit_dir(&held.unit);
        for dir in [unit_dir.as_path(), held.worktree.as_path()] {
            match tokio::fs::symlink_metadata(dir).await {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    let first = plan.members.first().map_or("", |m| m.name.as_str());
                    let refused = ServiceError::Set(in_the_way(first, &held.unit, first));
                    held.maker.debug(&refused.logged());
                    return Err(refused);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(GitError::Io(e).into()),
            }
        }
        tokio::fs::create_dir_all(&held.worktree)
            .await
            .map_err(|e| GitError::Io(e).into())
    }

    /// Makes `member`'s copy in the unit's `worktree/` folder, under its
    /// repository's git lock alone, and reads its git entry; a copy made is
    /// added to `made` before its entry is read.
    ///
    /// `cut` says how it gets the unit's branch. Made from `start`: git makes
    /// a `-b` add's branch before it registers the copy, and keeps it when
    /// the add then fails, so that branch is deleted under the same lock
    /// while it still points at the commit `start` named just before the add,
    /// after any failure but a time-out (which takes back what it made) and a
    /// branch that was there before; a copy made keeps the commit its branch
    /// points at, read just after the add, for the take-back's compare. On a
    /// branch already there: the branch is checked out as it is
    /// ([`git::add_worktree_on_branch_with`], with `how.on_branch`) and never
    /// deleted, whatever happens. Either way, a place whose folder is gone
    /// while git still has it registered has that one registration removed
    /// first.
    ///
    /// The rule for a unit a sandboxed agent worked on: no checkout on this
    /// computer of a tree such an agent wrote runs a hook of the repository's
    /// or a filter its configuration defines ([`git::Checkout::FromSandbox`]).
    /// Such a copy is filled with no attribute-driven conversion: a Git LFS
    /// file stays a pointer, and a plain `git status` there may show files an
    /// attribute converts as changed until the person checks them out again.
    ///
    /// The repository's git lock is held for this copy alone and given back
    /// before the next copy's is taken: a set's making never holds two
    /// repositories' locks at once, so two makings never wait on each other.
    ///
    /// The set's first copy, the agent's own, of a start with no sandbox
    /// (`how.sandboxed` false), gets its repository's local settings once its
    /// entry is read ([`copy_local_settings`]); one left out is logged by its
    /// class alone, and the copy stands.
    async fn make_copy(
        &self,
        member: &Planned,
        at: usize,
        cut: Cut,
        held: &Held,
        made: &mut Vec<Made>,
        how: CopyHow,
    ) -> Result<(), ServiceError> {
        let place = held.worktree.join(&member.name);
        let repo = member.repo.path.as_path();
        let _git = self.git_lock_or_stop(&member.repo, &held.maker).await?;
        forget_stale_registration(repo, &place, &held.maker).await;
        let checkout = match cut {
            Cut::FromStart => member.checkout,
            Cut::OnBranch => how.on_branch,
        };
        let made_at = match cut {
            Cut::FromStart => Some(self.cut_from_start(member, &place, held).await?),
            Cut::OnBranch => {
                git::add_worktree_on_branch_with(repo, &place, &held.branch, how.on_branch)
                    .await
                    .map_err(|e| copy_refused(member, held, e))?;
                None
            }
        };
        let entry = git::worktree_entry_of(repo, &place).await;
        let (git_entry, unread) = match entry {
            Ok(entry) => (entry, None),
            Err(e) => (None, Some(e)),
        };
        // A unit's making has no agent, so no copy of it is an agent's own.
        let own = (at == 0 && !how.sandboxed && matches!(held.maker, Maker::Agent(_)))
            .then(|| place.clone());
        made.push(Made {
            at,
            place,
            git_entry,
            made_at: made_at.flatten(),
            made_here: true,
            from_sandbox: checkout == git::Checkout::FromSandbox,
            settings_hash: None,
            review_baseline: None,
        });
        if let Some(e) = unread {
            return Err(copy_refused(member, held, e));
        }
        if let Some(own) = own {
            match copy_local_settings(repo, &own).await {
                LocalCopy::Copied(hash) => {
                    if let Some(copy) = made.last_mut() {
                        copy.settings_hash = Some(settings_hash(&hash));
                    }
                }
                LocalCopy::NotThere => {}
                LocalCopy::Left(class) => {
                    tracing::warn!(agent_id = %held.agent_id(), class, "the local settings were not copied into the agent's own working copy");
                }
            }
        }
        Ok(())
    }

    /// `member`'s copy added at `place` on the unit's new branch, made from
    /// its `start`, as [`Self::make_copy`] says; answers the commit the
    /// branch points at once made. The caller holds the repository's git
    /// lock.
    async fn cut_from_start(
        &self,
        member: &Planned,
        place: &Path,
        held: &Held,
    ) -> Result<Option<String>, ServiceError> {
        let repo = member.repo.path.as_path();
        let start_was = git::rev_parse(repo, &member.start).await.ok().flatten();
        let added =
            git::create_worktree_at(repo, place, &held.branch, &member.start, member.checkout)
                .await;
        if let Err(e) = added {
            if let Some(commit) = start_was.as_deref() {
                if !matches!(e, GitError::TimedOut | GitError::BranchExists(_)) {
                    delete_branch_still_at(repo, &held.branch, commit, &held.maker).await;
                }
            }
            return Err(copy_refused(member, held, e));
        }
        Ok(tip_of_new_branch(repo, &held.branch, &held.maker).await)
    }

    /// Gives `member`'s worktree left at its place a row: its git entry read
    /// under its repository's git lock alone. Nothing is made, so nothing of
    /// it is ever taken back.
    ///
    /// The worktree is what an earlier start, stopped partway, left: it may
    /// hold a tree a sandboxed agent wrote. So the row is marked as cut from a
    /// sandbox ([`NewCopy::from_sandbox`]) when either checkout this start
    /// would have made it with, from the member's start (`member.checkout`)
    /// or on the unit's branch (`how.on_branch`), is
    /// [`git::Checkout::FromSandbox`].
    async fn adopt_copy(
        &self,
        member: &Planned,
        at: usize,
        held: &Held,
        made: &mut Vec<Made>,
        how: CopyHow,
    ) -> Result<(), ServiceError> {
        let place = held.worktree.join(&member.name);
        let _git = self.git_lock_or_stop(&member.repo, &held.maker).await?;
        let git_entry = git::worktree_entry_of(&member.repo.path, &place)
            .await
            .map_err(|e| copy_refused(member, held, e))?;
        made.push(Made {
            at,
            place,
            git_entry,
            made_at: None,
            made_here: false,
            from_sandbox: [member.checkout, how.on_branch].contains(&git::Checkout::FromSandbox),
            settings_hash: None,
            review_baseline: None,
        });
        Ok(())
    }

    /// Under the creation lock: the repositories checked again, then the
    /// agent saved with its system append, its session, its start copy (the
    /// primary's, where its program starts), a row for each copy
    /// made or adopted, and each copy made again marked removed in its old
    /// row, in one transaction, and published (answered, when it cannot be
    /// read back, with every live copy of the unit: those rows, the copies
    /// kept as they are and the copies outside the set). A failure returns
    /// out of the lock, and nothing is taken back under it.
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
        let held_copies = copies_once_saved(plan, &rows);
        let removed: Vec<WorkingCopyId> = plan
            .members
            .iter()
            .filter_map(|member| match &member.place {
                CopyPlace::Remake(old, _) => Some(old.id),
                _ => None,
            })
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
                self.check_set_repos(plan.kind(), &members_of(plan)).await?;
                let agent = Agent {
                    id: held.agent_id(),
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
                    in_cli: None,
                    role: opts.role.clone(),
                };
                self.inner
                    .store
                    .insert_agent_starting_in(
                        &agent,
                        append.as_deref(),
                        &rows,
                        &removed,
                        &primary.name,
                    )
                    .await?;
                *saved = true;
                Ok(self.publish_created(agent, held_copies).await)
            })
            .await
    }

    /// Takes back, newest first, each copy this creation made (never one it
    /// kept or adopted), under its repository's git lock alone: its folder
    /// whole and its registration, then the branch this creation made while
    /// it still points at the commit it was made at. A copy that cannot be
    /// removed keeps its branch. Then the unit's `worktree/` folder and the
    /// unit's folder, each only when empty. Logs codes only.
    pub(super) async fn take_back_set(&self, plan: &SetPlan, held: &Held, made: &[Made]) {
        for copy in made.iter().rev().filter(|copy| copy.made_here) {
            let Some(member) = plan.members.get(copy.at) else {
                continue;
            };
            let repo = member.repo.path.as_path();
            let _git = self.inner.repo_coord.git_lock_of(&member.repo).await;
            if let Err(e) = git::remove_worktree_at(repo, &copy.place).await {
                // Its branch is still checked out there, so it stays too.
                let logged = ServiceError::Git(e).logged().into_owned();
                held.maker.warn(&format!(
                    "a working copy of a set that was not saved could not be removed: {logged}"
                ));
                continue;
            }
            if let Some(commit) = copy.made_at.as_deref() {
                delete_branch_still_at(repo, &held.branch, commit, &held.maker).await;
            }
        }
        // Never recursive: a folder that holds anything stays.
        let _ = tokio::fs::remove_dir(&held.worktree).await;
        let _ = tokio::fs::remove_dir(self.inner.paths.unit_dir(&held.unit)).await;
    }
}

/// What became of one copy of a unit when its clean copies were removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyRemoval {
    /// It was clean, and is removed; its branch is kept.
    Removed { name: String },
    /// It stays: `not_clean` when it has changes that are not committed,
    /// `not_checked` when it could not be checked without running its
    /// repository's own programs.
    Kept { name: String, code: &'static str },
    /// Its folder was gone.
    Gone { name: String },
}

/// The code and sentence of a copy kept for its changes.
pub const NOT_CLEAN: &str = "not_clean";
/// The code and sentence of a copy kept because it could not be checked.
pub const NOT_CHECKED: &str = "not_checked";

/// The sentence of a copy a removal kept, by its code.
pub fn kept_sentence(name: &str, code: &str) -> String {
    if code == NOT_CLEAN {
        format!("{name} was kept: it has changes that are not committed.")
    } else {
        format!(
            "{name} was kept: it could not be checked without running its repository's own programs."
        )
    }
}

impl AgentService {
    /// `plan`'s copies made and stored in its unit, as [`Self::make_set_agent`] makes and
    /// takes back a set, with no agent row and no agent name reserved: the integration
    /// copies of a flow run. Answers the unit's live copies, in the set's order.
    ///
    /// # Errors
    ///
    /// As [`Self::make_set_agent`]'s, for a plan whose unit is an intent's; `RepoNotFound`
    /// for a plan of no intent.
    pub async fn make_unit_copies(&self, plan: SetPlan) -> Result<Vec<CopyRow>, ServiceError> {
        let Some(UnitKey::Intent(intent)) = plan.unit else {
            return Err(ServiceError::RepoNotFound);
        };
        let held = self.reserve_unit(&plan, intent).await?;
        let mut made = Vec::new();
        let mut saved = false;
        let created = self
            .make_and_save_unit(&plan, &held, &mut made, &mut saved)
            .await;
        if created.is_err() && !saved {
            self.take_back_set(&plan, &held, &made).await;
        }
        created
    }

    /// Under the creation lock: the repositories checked, then the unit's making held for
    /// `intent`, on the plan's branch (an intent's plan always names it).
    async fn reserve_unit(&self, plan: &SetPlan, intent: IntentId) -> Result<Held, ServiceError> {
        let Some(branch) = plan.branch.clone() else {
            return Err(ServiceError::RepoNotFound);
        };
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                self.check_set_repos(plan.kind(), &members_of(plan)).await?;
                let unit = UnitKey::Intent(intent);
                Ok(Held {
                    _making: None,
                    maker: Maker::Unit(intent),
                    name: String::new(),
                    color: helmsmith_protocol::palette::palette()[0],
                    unit,
                    worktree: self.inner.paths.unit_worktree_dir(&unit),
                    branch,
                })
            })
            .await
    }

    /// The unit's copies made, then their rows stored (each made again marking its old row
    /// removed) in one transaction, under the creation lock with the repositories checked
    /// again. `saved` is set once the rows are stored.
    async fn make_and_save_unit(
        &self,
        plan: &SetPlan,
        held: &Held,
        made: &mut Vec<Made>,
        saved: &mut bool,
    ) -> Result<Vec<CopyRow>, ServiceError> {
        self.make_copies(plan, held, made, false).await?;
        let made_rows: Vec<(NewCopy, Option<String>)> = made
            .iter()
            .filter_map(|copy| new_row(plan, held, copy).map(|row| (row, copy.made_at.clone())))
            .collect();
        // What each copy cut here was cut from: a copy taken up as an
        // earlier start left it has none.
        let starts: Vec<(WorkingCopyId, String)> = made_rows
            .iter()
            .filter_map(|(row, start)| start.clone().map(|commit| (row.id, commit)))
            .collect();
        let rows: Vec<NewCopy> = made_rows.into_iter().map(|(row, _)| row).collect();
        let removed: Vec<WorkingCopyId> = plan
            .members
            .iter()
            .filter_map(|member| match &member.place {
                CopyPlace::Remake(old, _) => Some(old.id),
                _ => None,
            })
            .collect();
        self.inner
            .repo_coord
            .with_create_lock(|| async {
                self.check_set_repos(plan.kind(), &members_of(plan)).await?;
                let now = Utc::now();
                let mut tx = self.inner.store.begin_write().await?;
                crate::rows::working_copies::mark_removed_in(&mut tx, &removed, now).await?;
                crate::rows::working_copies::insert_copies_in(&mut tx, held.unit, &rows, now)
                    .await?;
                crate::rows::working_copies::set_start_commits_in(&mut tx, &starts).await?;
                tx.commit().await.map_err(StoreError::from)?;
                *saved = true;
                Ok::<(), ServiceError>(())
            })
            .await?;
        Ok(self.inner.store.live_copies(held.unit).await?)
    }

    /// Each live copy of `unit` removed when it is clean, under its repository's git lock;
    /// one with changes kept and marked `not_clean`, one the guard will not read kept and
    /// marked `not_checked`, each with its sentence; one whose folder is gone marked removed.
    /// Then `worktree/` and the unit's folder, each only when empty. Never recursive;
    /// branches kept. A copy with no folder here (one left in a sandbox) is not touched.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn remove_clean_unit_copies(
        &self,
        unit: UnitKey,
    ) -> Result<Vec<CopyRemoval>, ServiceError> {
        let store = &self.inner.store;
        let mut done = Vec::new();
        let live = store.live_copies(unit).await?;
        let names: Vec<String> = live.iter().map(|row| row.name.clone()).collect();
        for row in live {
            let Some(work_tree) = row.path.clone() else {
                continue;
            };
            let repo = match store.get_repo(row.repo_id).await {
                Ok(repo) => repo,
                Err(StoreError::Corrupt(_)) => None,
                Err(e) => return Err(e.into()),
            };
            let record = CopyRecord {
                repository: repo.as_ref().map(|r| r.path.clone()),
                entry: row.git_entry.clone(),
                work_tree,
            };
            let outcome = {
                let _git = match &repo {
                    Some(repo) => self.inner.repo_coord.git_lock_of(repo).await,
                    None => None,
                };
                git::remove_worktree_if_clean(&record).await
            };
            let outcome = outcome.unwrap_or_else(|e| {
                let logged = ServiceError::Git(e).logged().into_owned();
                tracing::warn!(working_copy = %row.id, "a working copy could not be checked: {logged}");
                git::CleanRemoval::NotChecked
            });
            done.push(self.after_removal(&row, outcome).await?);
        }
        // The references' copies are the daemon's own: removed through
        // handles, unless a live copy takes the folder's name.
        let worktree = self.inner.paths.unit_worktree_dir(&unit);
        let removed = tokio::task::spawn_blocking(move || {
            crate::references::remove_references(&worktree, &names)
        })
        .await;
        if !matches!(removed, Ok(Ok(()))) {
            tracing::warn!("a unit's references could not be removed");
        }
        // Never recursive: a folder that holds anything stays.
        let _ = tokio::fs::remove_dir(self.inner.paths.unit_worktree_dir(&unit)).await;
        let _ = tokio::fs::remove_dir(self.inner.paths.unit_dir(&unit)).await;
        Ok(done)
    }

    /// Records what a removal did with `row`'s copy.
    async fn after_removal(
        &self,
        row: &CopyRow,
        outcome: git::CleanRemoval,
    ) -> Result<CopyRemoval, ServiceError> {
        let store = &self.inner.store;
        let name = row.name.clone();
        let kept = |code: &'static str| async move {
            store
                .mark_copy_kept(row.id, code, &kept_sentence(&row.name, code))
                .await
        };
        Ok(match outcome {
            git::CleanRemoval::Removed => {
                store.mark_copies_removed(&[row.id], Utc::now()).await?;
                CopyRemoval::Removed { name }
            }
            git::CleanRemoval::Gone => {
                store.mark_copies_removed(&[row.id], Utc::now()).await?;
                CopyRemoval::Gone { name }
            }
            git::CleanRemoval::NotClean => {
                kept(NOT_CLEAN).await?;
                CopyRemoval::Kept {
                    name,
                    code: NOT_CLEAN,
                }
            }
            git::CleanRemoval::NotChecked => {
                kept(NOT_CHECKED).await?;
                CopyRemoval::Kept {
                    name,
                    code: NOT_CHECKED,
                }
            }
        })
    }
}

/// What an intent's start knows of its unit while its set is planned.
struct UnitView<'a> {
    intent: &'a Intent,
    unit: UnitKey,
    /// The unit's branch.
    branch: &'a str,
    /// The unit's `worktree/` folder.
    worktree: PathBuf,
    /// Every row the unit has had, the removed ones included.
    rows: &'a [CopyRow],
}

impl AgentService {
    /// The set of `intent`'s start, decided and checked before anything is made: its
    /// repositories, their places, the unit's branch (stored at the first start).
    ///
    /// In order: the repositories, `primary` (read by the caller) first, then each one the
    /// intent names, then META, each once ([`intent_members`]). One this runtime does not
    /// have, one with no source control, or one whose folder is gone refuses the start, named
    /// by its folder; a row that cannot be read refuses it with a fixed sentence. META, when
    /// the intent does not name it, is left out when it cannot join ([`Self::intent_meta`]).
    /// Then each copy's name, the one a row of the unit gives its repository kept
    /// ([`copy_names`]); the sandboxed folder agents' test, under the creation lock and before
    /// git runs in any of them; the unit's branch ([`Self::unit_branch_of`]); each member's
    /// place ([`Self::place_of`]). The unit's live copies of repositories outside the set are
    /// kept as they are, and never checked; one of a META left out is not named in the brief,
    /// nor is one with no folder here (a copy that was made in a sandbox).
    /// Each copy is cut from its repository's default branch, which its changes are counted
    /// against; the primary's from `base` when the intent has one, and then its git errors
    /// pass through as a single worktree's did. A flow step's intent cuts every copy from
    /// `base` (the run's branch, in every repository of the set), checked out with nothing
    /// of the repository run on it ([`git::Checkout::FromSandbox`]), and its rows are
    /// marked so.
    ///
    /// # Errors
    ///
    /// A set's refusals ([`ServiceError::Set`]): `repository_unusable`, `worktree_exists`,
    /// `branch_exists` and `git_error`; the sandboxed folder agents' refusal; a git error of
    /// the primary of an intent with a base, as git gave it; the store's.
    ///
    /// `boxed`: a Strands Box start, whose members' repositories are also put to
    /// [`Self::box_left_out`] (a member other than the primary whose git setup cannot be
    /// shared into a box is left out, named in the plan's `unshared`; the primary's refuses)
    /// and whose unit's branch has a folder of its own
    /// ([`Self::unit_branch_of`]). A start with no sandbox (`!boxed`) on a unit whose copies
    /// a Strands Box agent with a set worked in ([`Store::unit_set_worked_in_box`]) refuses
    /// with [`boxed_unit_refused`] before anything else is read.
    pub async fn plan_intent_set(
        &self,
        intent: &Intent,
        primary: &Repo,
        base: Option<&str>,
        boxed: bool,
    ) -> Result<SetPlan, ServiceError> {
        let unit = UnitKey::Intent(intent.id);
        if !boxed && self.inner.store.unit_set_worked_in_box(unit).await? {
            let refused = ServiceError::Set(boxed_unit_refused());
            tracing::debug!(intent_id = %intent.id, "{}", refused.logged());
            return Err(refused);
        }
        let isolated = PlanGit::Isolated;
        let (members, meta_id) = self.intent_set_members(intent, primary, isolated).await?;
        let rows = self.inner.store.copies_of_unit(unit).await?;
        let names = copy_names(&members, &stored_names(&rows));
        let pairs: Vec<(&str, &Repo)> = members
            .iter()
            .zip(&names)
            .map(|(member, name)| (name.as_str(), &member.repo))
            .collect();
        self.inner
            .repo_coord
            .with_create_lock(|| self.check_set_repos(UnitKind::Intent, &pairs))
            .await?;
        let out = if boxed {
            self.box_left_out(&pairs).await?
        } else {
            Vec::new()
        };
        let (members, names, unshared) = without(members, names, &out);
        let from_base = base.is_some();
        let branch = self
            .unit_branch_of(intent, &members, &names, (from_base, boxed), isolated)
            .await?;
        let view = UnitView {
            intent,
            unit,
            branch: &branch,
            worktree: self.inner.paths.unit_worktree_dir(&unit),
            rows: &rows,
        };
        // A copy with no row yet comes after every row the unit has had.
        let mut next_ord = rows
            .iter()
            .map(|row| row.ord)
            .max()
            .map_or(0, |ord| ord.saturating_add(1));
        // A flow step's intent cuts every copy from its base (the run's branch, which is in
        // every repository of the set), with nothing of the repository run on it: other
        // step agents wrote that branch.
        let every = intent.flow_step_origin().is_some();
        let base_checkout = if every {
            git::Checkout::FromSandbox
        } else {
            self.base_checkout(primary, base).await?
        };
        let mut planned = Vec::with_capacity(members.len());
        for (at, (member, name)) in members.iter().zip(&names).enumerate() {
            let member_base = base.filter(|_| at == 0 || every);
            let passes = member_base.is_some();
            let place = self.place_of(&view, &member.repo, name, passes).await?;
            let copy = IntentCopy {
                repo: member.repo.clone(),
                name: name.clone(),
                place,
                base: member_base,
                base_checkout,
            };
            planned.push(copy.planned(&mut next_ord));
        }
        let meta = members
            .iter()
            .zip(&names)
            .find(|(member, _)| member.meta && !member.primary)
            .map(|(_, name)| name.clone());
        // A copy left in a closed sandbox has no folder here: it is kept, never named.
        let outside = rows
            .iter()
            .filter(|row| row.removed_at.is_none())
            .filter(|row| !members.iter().any(|member| member.repo.id == row.repo_id))
            .cloned()
            .collect();
        let left_out_meta = meta_id.filter(|id| !members.iter().any(|m| m.repo.id == *id));
        let branch_from_sandbox = boxed
            || every
            || self
                .inner
                .store
                .unit_worked_in_sandbox_or_container(unit)
                .await?;
        Ok(SetPlan {
            unit: Some(unit),
            branch: Some(branch.clone()),
            members: planned,
            outside,
            meta,
            left_out_meta,
            left_out: 0,
            unshared,
            branch_from_sandbox,
        })
    }

    /// How a copy cut from `base`, a local branch of `repo`, is checked out on this computer:
    /// with nothing of the repository's run on it ([`git::Checkout::FromSandbox`]) when a
    /// sandboxed or container agent may have written that branch
    /// ([`Store::branch_worked_in_sandbox_or_container`]), else, and with no `base`, as the
    /// repository's configuration says.
    ///
    /// # Errors
    ///
    /// The store's.
    pub(super) async fn base_checkout(
        &self,
        repo: &Repo,
        base: Option<&str>,
    ) -> Result<git::Checkout, ServiceError> {
        let Some(base) = base else {
            return Ok(git::Checkout::Configured);
        };
        let from_sandbox = self
            .inner
            .store
            .branch_worked_in_sandbox_or_container(repo.id, base)
            .await?;
        Ok(if from_sandbox {
            git::Checkout::FromSandbox
        } else {
            git::Checkout::Configured
        })
    }

    /// The members of `intent`'s set, as [`Self::plan_intent_set`] reads them, and the
    /// runtime's META's id when it is known. git is `plan_git`'s.
    pub(super) async fn intent_set_members(
        &self,
        intent: &Intent,
        primary: &Repo,
        plan_git: PlanGit,
    ) -> Result<(Vec<Member>, Option<RepoId>), ServiceError> {
        let primary = usable_member(Some(primary.clone())).await?;
        let mut more = Vec::with_capacity(intent.more_repo_ids.len());
        for id in &intent.more_repo_ids {
            let read = named_repo_of_start(&self.inner.store, *id, intent).await?;
            more.push(usable_member(read).await?);
        }
        let (meta_id, meta) = self.runtime_meta(intent).await?;
        let named = |id: RepoId| id == primary.id || intent.more_repo_ids.contains(&id);
        let meta = match meta {
            Some(meta) if !named(meta.id) => self.intent_meta(intent, meta, plan_git).await?,
            meta => meta,
        };
        Ok((intent_members(primary, more, meta), meta_id))
    }

    /// The runtime's META as a start of `intent` reads it: its id, when one
    /// is chosen and no row that cannot be read could be it, or when the
    /// stored choice names a row that cannot be read (that row is then META,
    /// left out, and logged once by its id and a fixed class, besides the
    /// line where the rows are read); and its repository, when its row is
    /// read, it has source control and its folder is there. With no stored
    /// choice, a row that cannot be read is not known to be META: neither is
    /// given.
    pub(super) async fn runtime_meta(
        &self,
        intent: &Intent,
    ) -> Result<(Option<RepoId>, Option<Repo>), ServiceError> {
        let store = &self.inner.store;
        let read = store.readable_repos().await?;
        let id = match readable_meta_repo(store, &read).await? {
            ReadMeta::Known(Some(id)) => id,
            ReadMeta::Known(None) => return Ok((None, None)),
            ReadMeta::Unreadable => {
                let stored: Option<FeedbackSettings> = store.get_setting(FEEDBACK_KEY).await?;
                let unread = stored
                    .and_then(|s| s.meta_repo_id)
                    .filter(|id| read.cannot_read(*id));
                if let Some(id) = unread {
                    LeftOut::Unreadable.log_meta(intent, id);
                }
                return Ok((unread, None));
            }
        };
        let Some(meta) = read.repos.into_iter().find(|repo| repo.id == id) else {
            return Ok((Some(id), None));
        };
        let usable = !meta.is_plain() && is_folder(&meta.path).await;
        Ok((Some(id), usable.then_some(meta)))
    }

    /// `meta`, the runtime's META that the planner adds to `intent`'s set
    /// (the intent does not name it), unless it cannot join: a start never
    /// depends on it. It is first put to the sandboxed folder agents' test,
    /// under the creation lock taken for that test alone and before any
    /// other git touches it, and left out when that test refuses it; then,
    /// with the lock given back, left out when git says its default branch
    /// names no commit. Any other answer of git keeps it: its copy is then
    /// made, or refused, as any other. One left out is logged once, by its id
    /// and a fixed class. The set's own checks still refuse it when a
    /// sandboxed folder agent opened since holds it. git is `plan_git`'s.
    pub(super) async fn intent_meta(
        &self,
        intent: &Intent,
        meta: Repo,
        plan_git: PlanGit,
    ) -> Result<Option<Repo>, ServiceError> {
        let users = self.inner.repo_coord.users();
        let held = self
            .inner
            .repo_coord
            .with_create_lock(|| under_folder_agents(users, &meta))
            .await?;
        let left_out = if held {
            Some(LeftOut::FolderAgent)
        } else if plan_git.names_no_commit(&meta).await {
            Some(LeftOut::NoCommit)
        } else {
            None
        };
        match left_out {
            Some(why) => {
                why.log_meta(intent, meta.id);
                Ok(None)
            }
            None => Ok(Some(meta)),
        }
    }

    /// The unit's branch: the one stored at the intent's first start, else
    /// decided now and stored, and the stored one used (the first writer's
    /// stays). Decided: `intent/<slug>` unless a member's repository holds it
    /// ([`Self::holder_of`]), else `intent/<slug>-<6 hex of the intent's
    /// id>`; both held is `branch_exists`, naming the first repository that
    /// holds the second. git is `plan_git`'s.
    ///
    /// `boxed`, a Strands Box start, whose tool is given the branch's own
    /// folder: decided, the branch is [`boxed_unit_branch`] (held is
    /// `branch_exists`); a branch stored, or stored first by another start,
    /// that has no folder of its own refuses with [`boxed_branch_refused`].
    pub(super) async fn unit_branch_of(
        &self,
        intent: &Intent,
        members: &[Member],
        names: &[String],
        (primary_passes, boxed): (bool, bool),
        plan_git: PlanGit,
    ) -> Result<String, ServiceError> {
        let store = &self.inner.store;
        if let Some(stored) = store.intent_work_branch(intent.id).await? {
            return with_a_folder_if_boxed(stored, boxed);
        }
        let asked = (intent, plan_git, primary_passes);
        let first = if boxed {
            boxed_unit_branch(&intent.slug, intent.id)
        } else {
            unit_branch(&intent.slug, intent.id, false)
        };
        let held = self.holder_of(asked, members, names, &first).await?;
        let chosen = match held {
            None => first,
            Some(name) if boxed => return Err(ServiceError::Set(branch_taken(name, &first))),
            Some(_) => {
                let suffixed = unit_branch(&intent.slug, intent.id, true);
                let held = self.holder_of(asked, members, names, &suffixed).await?;
                if let Some(name) = held {
                    return Err(ServiceError::Set(branch_taken(name, &suffixed)));
                }
                suffixed
            }
        };
        let stored = store.fix_intent_work_branch(intent.id, &chosen).await?;
        with_a_folder_if_boxed(stored.unwrap_or(chosen), boxed)
    }

    /// The name of the first member whose repository holds `branch`: as a
    /// local branch, or as the branch of an agent row of it (open or closed)
    /// or of a live copy of it in any unit. git's failure to say is that
    /// member's `git_error` ([`plan_failed`]); the primary's passes through
    /// when `primary_passes`. `asked`: the intent, the git that is asked
    /// ([`PlanGit::has_branch`]) and `primary_passes`.
    async fn holder_of<'a>(
        &self,
        (intent, plan_git, primary_passes): (&Intent, PlanGit, bool),
        members: &[Member],
        names: &'a [String],
        branch: &str,
    ) -> Result<Option<&'a str>, ServiceError> {
        for (at, (member, name)) in members.iter().zip(names).enumerate() {
            let held = self.inner.store.held_branches(member.repo.id).await?;
            let failed = |e| plan_failed(intent, name, at == 0 && primary_passes, e);
            let holds = held.iter().any(|held| held == branch)
                || plan_git
                    .has_branch(&member.repo.path, branch, failed)
                    .await?;
            if holds {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }

    /// `repo`'s place in the unit, its copy named `name`. Its live row with
    /// a folder of its own there (not a link to one) is kept as it is
    /// (`Reuse`); a live row with nothing at its place is made again
    /// (`Remake`), on the unit's branch when the repository has it, else
    /// from its start; anything else at a live row's place (a link, a file)
    /// is `worktree_exists`, and a place that cannot be read is the member's
    /// `git_error`, never made again. With no live row: nothing at the place
    /// is `New`, from its start, or on the unit's branch when the repository
    /// has it already and a removed row of this unit of the repository was
    /// on it, else `branch_exists`; something at the place is `Adopt` when
    /// git has a worktree of the repository there on the unit's branch, else
    /// `worktree_exists`. git's failure to say is the member's `git_error`,
    /// or passes through when `passes`.
    async fn place_of(
        &self,
        view: &UnitView<'_>,
        repo: &Repo,
        name: &str,
        passes: bool,
    ) -> Result<CopyPlace, ServiceError> {
        let failed = |e: GitError| plan_failed(view.intent, name, passes, e);
        let mut rows = view.rows.iter().filter(|row| row.repo_id == repo.id);
        let live = rows.clone().find(|row| row.removed_at.is_none());
        if let Some(live) = live {
            if let Some(path) = &live.path {
                match tokio::fs::symlink_metadata(path).await {
                    Ok(meta) if meta.is_dir() => return Ok(CopyPlace::Reuse(live.clone())),
                    Ok(_) => return Err(ServiceError::Set(in_the_way(name, &view.unit, name))),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(failed(GitError::Io(e))),
                }
            }
            let cut = match git::branch_exists(&repo.path, view.branch).await {
                Ok(true) => Cut::OnBranch,
                Ok(false) => Cut::FromStart,
                Err(e) => return Err(failed(e)),
            };
            return Ok(CopyPlace::Remake(live.clone(), cut));
        }
        let place = view.worktree.join(name);
        match tokio::fs::symlink_metadata(&place).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => {
                let left = left_on_branch(&repo.path, &place, view.branch).await;
                return match left {
                    Ok(true) => Ok(CopyPlace::Adopt),
                    Ok(false) => Err(ServiceError::Set(in_the_way(name, &view.unit, name))),
                    Err(e) => Err(failed(e)),
                };
            }
            Err(e) => return Err(failed(GitError::Io(e))),
        }
        // Only removed rows are left: one on the unit's branch made that branch.
        let ours = rows.any(|row| row.branch == view.branch);
        match git::branch_exists(&repo.path, view.branch).await {
            Ok(false) => Ok(CopyPlace::New(Cut::FromStart)),
            Ok(true) if ours => Ok(CopyPlace::New(Cut::OnBranch)),
            Ok(true) => Err(ServiceError::Set(branch_taken(name, view.branch))),
            Err(e) => Err(failed(e)),
        }
    }
}

/// One repository of an intent's set, decided.
pub(super) struct IntentCopy<'a> {
    pub(super) repo: Repo,
    pub(super) name: String,
    pub(super) place: CopyPlace,
    /// The intent's base branch, for the primary of an intent with one.
    pub(super) base: Option<&'a str>,
    /// How a copy cut from the intent's base branch is checked out on this computer
    /// ([`AgentService::base_checkout`]); a copy with no `base` is checked out as the
    /// repository's configuration says.
    pub(super) base_checkout: git::Checkout,
}

impl IntentCopy<'_> {
    /// Planned: cut from `refs/heads/<base>` with a base (checked out as `base_checkout`
    /// says), else from its repository's default branch, which its changes are then counted
    /// against; a copy kept, or made again on its branch, is counted against what its row
    /// says. A copy with no row yet takes the place `next_ord`, which moves on.
    pub(super) fn planned(self, next_ord: &mut i64) -> Planned {
        let IntentCopy {
            repo,
            name,
            place,
            base,
            base_checkout,
        } = self;
        let counted = helmsmith_repositories_service::base_branch_of(base, &repo);
        let start = base.map_or_else(
            || helmsmith_repositories_service::base_branch_of(None, &repo),
            |base| format!("refs/heads/{base}"),
        );
        let (ord, counted) = match &place {
            CopyPlace::Reuse(row) | CopyPlace::Remake(row, Cut::OnBranch) => {
                (row.ord, row.base.clone())
            }
            CopyPlace::Remake(row, Cut::FromStart) => (row.ord, counted),
            CopyPlace::New(_) | CopyPlace::Adopt => {
                let ord = *next_ord;
                *next_ord = next_ord.saturating_add(1);
                (ord, counted)
            }
        };
        Planned {
            git_error_passes: base.is_some(),
            repo,
            name,
            base: counted,
            start,
            checkout: if base.is_some() {
                base_checkout
            } else {
                git::Checkout::Configured
            },
            place,
            ord,
        }
    }
}

/// `repo`, read as a member of an intent's set: refused when this runtime
/// does not have it (`None`), when it has no source control, or when its
/// folder is gone, named by its folder.
async fn usable_member(repo: Option<Repo>) -> Result<Repo, ServiceError> {
    let Some(repo) = repo else {
        return Err(ServiceError::Set(unusable(
            UnitKind::Intent,
            None,
            Unusable::NotOnThisRuntime,
        )));
    };
    let why = if repo.is_plain() {
        Some(Unusable::NoSourceControl)
    } else if !is_folder(&repo.path).await {
        Some(Unusable::FolderGone)
    } else {
        None
    };
    match why {
        Some(why) => {
            let folder = helmsmith_kernel::paths::repo_folder_name(&repo.path);
            Err(ServiceError::Set(unusable(
                UnitKind::Intent,
                Some(&folder),
                why,
            )))
        }
        None => Ok(repo),
    }
}

/// The name each repository's newest row of the unit gives its copy.
pub(super) fn stored_names(rows: &[CopyRow]) -> HashMap<RepoId, String> {
    let mut newest: HashMap<RepoId, &CopyRow> = HashMap::new();
    for row in rows {
        let kept = newest.entry(row.repo_id).or_insert(row);
        if row.created_at >= kept.created_at {
            *kept = row;
        }
    }
    newest
        .into_iter()
        .map(|(id, row)| (id, row.name.clone()))
        .collect()
}

/// Whether git has a worktree of the repository at `repo` registered at
/// exactly `place` (compared on canonical paths), on `branch`.
async fn left_on_branch(repo: &Path, place: &Path, branch: &str) -> Result<bool, GitError> {
    let Some(here) = canonical_place(place).await else {
        return Ok(false);
    };
    for entry in git::list_worktrees(repo).await? {
        if entry.branch.as_deref() == Some(branch)
            && canonical_place(&entry.path).await.as_ref() == Some(&here)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `e`, git's failure while the set of `intent` was planned, at the member
/// named `name`: as it is when `passes`, else that member's `git_error`,
/// logged by the intent's id, the refusal's code and the git error's code,
/// never git's words or a path; at debug when the intent has recorded that
/// refusal already (a queued intent is tried again on each pass).
pub(super) fn plan_failed(intent: &Intent, name: &str, passes: bool, e: GitError) -> ServiceError {
    if passes {
        return ServiceError::Git(e);
    }
    let refusal = copy_failed(name);
    let repeated = repeats_set_refusal(intent, &refusal);
    let git = ServiceError::Git(e);
    let refused = ServiceError::Set(refusal);
    let (refused_line, git_line) = (refused.logged(), git.logged());
    if repeated {
        tracing::debug!(intent_id = %intent.id, "a working copy could not be planned: {refused_line}, {git_line}");
    } else {
        tracing::warn!(intent_id = %intent.id, "a working copy could not be planned: {refused_line}, {git_line}");
    }
    refused
}

/// The start error an intent records when its agent could not be started
/// for `e`: `could not start the agent: ` and `e`'s text.
pub fn could_not_start(e: &impl std::fmt::Display) -> String {
    format!("could not start the agent: {e}")
}

/// The start error an intent records when a set refused its start: the
/// refusal's sentence alone, which names the repository; but a stopping
/// daemon's, as a container's cut by it, follows `could not start the
/// agent: `.
pub fn set_start_error(refusal: &SetRefusal) -> String {
    if refusal.code == SetCode::Unavailable {
        could_not_start(&ServiceError::Set(refusal.clone()))
    } else {
        refusal.sentence.clone()
    }
}

/// Whether `refusal`, a set's refusal of a start of `intent`, is the start
/// error the intent has recorded already: a line about it is then logged at
/// debug, as the start's own line is.
pub(crate) fn repeats_set_refusal(intent: &Intent, refusal: &SetRefusal) -> bool {
    intent.last_start_error.as_deref() == Some(set_start_error(refusal).as_str())
}

/// What a repository an intent names whose stored row cannot be read is answered with: as any
/// row the store cannot read, a fixed sentence, never the row's text or the parser's.
pub const UNREADABLE_NAMED_REPOSITORY: &str = "a repository this intent names cannot be read";

/// The repository `id` an intent names, for a start of `intent`, or `None` when this runtime
/// has none: a row that cannot be read is logged at debug when the intent has recorded that
/// start error already (a queued intent is tried again on each of the scheduler's passes),
/// else warned of, as the start's own line is.
///
/// # Errors
///
/// [`StoreError::Corrupt`] with [`UNREADABLE_NAMED_REPOSITORY`], or the store's own error.
pub async fn named_repo_of_start(
    store: &Store,
    id: RepoId,
    intent: &Intent,
) -> Result<Option<Repo>, StoreError> {
    let unreadable = StoreError::Corrupt(UNREADABLE_NAMED_REPOSITORY.to_owned());
    let repeated =
        intent.last_start_error.as_deref() == Some(could_not_start(&unreadable).as_str());
    read_named_repo(store, id, repeated).await
}

/// The repository `id`, a row that cannot be read logged by its id and class
/// (at debug when `repeated`) and answered with [`UNREADABLE_NAMED_REPOSITORY`].
///
/// # Errors
///
/// [`StoreError::Corrupt`] with that sentence, or the store's own error.
pub async fn read_named_repo(
    store: &Store,
    id: RepoId,
    repeated: bool,
) -> Result<Option<Repo>, StoreError> {
    match store.get_repo(id).await {
        Err(e @ StoreError::Corrupt(_)) => {
            if repeated {
                tracing::debug!(repo_id = %id, class = e.class(), "a repository an intent names cannot be read");
            } else {
                tracing::warn!(repo_id = %id, class = e.class(), "a repository an intent names cannot be read");
            }
            Err(StoreError::Corrupt(UNREADABLE_NAMED_REPOSITORY.to_owned()))
        }
        read => read,
    }
}

/// `member` of a session's set, named `name` and `ord`-th in it, as a new
/// copy: cut from its repository's default branch, which its changes are
/// counted against; but the primary's, with `commit`, from that commit in the
/// checkout `commit` says, its git errors passing through.
fn session_copy(member: Member, name: String, ord: i64, commit: Option<&FromCommit>) -> Planned {
    let base = helmsmith_repositories_service::base_branch_of(None, &member.repo);
    let from_commit = commit.filter(|_| member.primary);
    Planned {
        start: from_commit.map_or_else(|| base.clone(), |commit| commit.id.clone()),
        checkout: from_commit.map_or(git::Checkout::Configured, |commit| commit.checkout),
        git_error_passes: from_commit.is_some(),
        place: CopyPlace::New(Cut::FromStart),
        repo: member.repo,
        name,
        base,
        ord,
    }
}

/// Why a repository of the runtime is left out of a chat agent's set, or
/// META out of an intent's.
#[derive(Clone, Copy)]
enum LeftOut {
    /// The sandboxed folder agents' test refused it.
    FolderAgent,
    /// git says its default branch names no commit.
    NoCommit,
    /// META only: the stored choice names it, and its row cannot be read.
    Unreadable,
}

impl LeftOut {
    fn class(self) -> &'static str {
        match self {
            Self::FolderAgent => "folder_agent",
            Self::NoCommit => "no_commit",
            Self::Unreadable => "unreadable",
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

    /// Logs that META, the repository `id`, is left out of the set of a
    /// start of `intent`, by the intent's id, META's id and this class:
    /// never its folder or git's words. At debug when the intent has a start
    /// error recorded (a queued intent is tried again on each pass).
    fn log_meta(self, intent: &Intent, id: RepoId) {
        if intent.last_start_error.is_some() {
            tracing::debug!(intent_id = %intent.id, repo_id = %id, class = self.class(), "the runtime's META repository is left out of an intent's set");
        } else {
            tracing::info!(intent_id = %intent.id, repo_id = %id, class = self.class(), "the runtime's META repository is left out of an intent's set");
        }
    }
}

/// Whether the sandboxed folder agents' test refuses `repo`: an open one
/// holds one of its git folders, or it could not be checked against one.
/// The caller holds the creation lock, as the test asks.
async fn under_folder_agents(
    users: &dyn helmsmith_repositories_service::repo_coord::RepositoryUsers,
    repo: &Repo,
) -> Result<bool, ServiceError> {
    let tested = helmsmith_repositories_service::repo_coord::refuse_repo_under_folder_agents(
        users,
        Some(repo.id),
        &repo.path,
        helmsmith_repositories_service::repo_coord::GIT_FOLDER_OPEN,
        helmsmith_repositories_service::repo_coord::COULD_NOT_CHECK,
    )
    .await;
    match tested {
        Ok(()) => Ok(false),
        Err(RepositoryError::Sandbox(_)) => Ok(true),
        Err(e) => Err(e.into()),
    }
}

/// The git a set's planning reads refs with: git's isolated settings for a
/// set made on this computer, whose making runs them; the guarded git
/// ([`HostGit`], opened over each repository it reads) for a Docker
/// Sandboxes set, whose making on this computer runs that one alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PlanGit {
    Isolated,
    Guarded,
}

impl PlanGit {
    /// Whether `repo` has the local branch `branch`. git's failure is `on_git`'s; a
    /// guarded git that cannot be opened refuses as a Docker Sandboxes making does
    /// ([`super::sandbox_sets::unguarded`]). The guarded git lists the branch only once it
    /// takes `branch` as a branch's name; a name it refuses is no branch here, as the
    /// isolated git's `show-ref` answers it.
    pub(super) async fn has_branch(
        self,
        repo: &Path,
        branch: &str,
        on_git: impl FnOnce(GitError) -> ServiceError,
    ) -> Result<bool, ServiceError> {
        match self {
            PlanGit::Isolated => git::branch_exists(repo, branch).await.map_err(on_git),
            PlanGit::Guarded => {
                let host = HostGit::open(repo, None)
                    .await
                    .map_err(super::sandbox_sets::unguarded)?;
                let listed = async {
                    if !host.valid_branch_name(branch).await? {
                        return Ok(None);
                    }
                    host.branch_commit(branch).await
                };
                let commit = listed.await.map_err(on_git)?;
                Ok(commit.is_some())
            }
        }
    }

    /// Whether git says the default branch of `repo`, which has source control, names no
    /// commit; any error, and a guarded git that cannot be opened, is not that. The
    /// isolated git asks `refs/heads/<branch>^{commit}` ([`git::rev_parse`]'s `Ok(None)`);
    /// the guarded git lists the local branch spelled exactly so
    /// ([`HostGit::branch_commit`]'s `None`), once git takes its name as a branch's. Both
    /// take no lock, run no hook, filter or file-system monitor, and change nothing.
    async fn names_no_commit(self, repo: &Repo) -> bool {
        let start = helmsmith_repositories_service::base_branch_of(None, repo);
        match self {
            PlanGit::Isolated => {
                matches!(git::rev_parse(&repo.path, &start).await, Ok(None))
            }
            PlanGit::Guarded => {
                let Ok(host) = HostGit::open(&repo.path, None).await else {
                    return false;
                };
                if !matches!(host.valid_branch_name(&start).await, Ok(true)) {
                    return false;
                }
                matches!(host.branch_commit(&start).await, Ok(None))
            }
        }
    }
}

/// Whether a folder is at `path` (a link to one counts).
pub(super) async fn is_folder(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .is_ok_and(|meta| meta.is_dir())
}

/// `members` and their copy `names` less those at the places `out` names, and the names of
/// those left out, in the set's order.
fn without(
    members: Vec<Member>,
    names: Vec<String>,
    out: &[usize],
) -> (Vec<Member>, Vec<String>, Vec<String>) {
    let mut kept_members = Vec::with_capacity(members.len());
    let mut kept_names = Vec::with_capacity(names.len());
    let mut left = Vec::with_capacity(out.len());
    for (at, (member, name)) in members.into_iter().zip(names).enumerate() {
        if out.contains(&at) {
            left.push(name);
        } else {
            kept_members.push(member);
            kept_names.push(name);
        }
    }
    (kept_members, kept_names, left)
}

/// `branch`, the unit's, as a start takes it up: a Strands Box start (`boxed`) refuses one
/// with no folder of its own ([`boxed_branch_refused`]), logged by its code.
fn with_a_folder_if_boxed(branch: String, boxed: bool) -> Result<String, ServiceError> {
    if boxed && grant_folder(&branch).is_none() {
        let refused = ServiceError::Set(boxed_branch_refused(&branch));
        tracing::debug!("{}", refused.logged());
        return Err(refused);
    }
    Ok(branch)
}

/// The row of `copy`, made or adopted by this creation, in `held`'s unit.
pub(super) fn new_row(plan: &SetPlan, held: &Held, copy: &Made) -> Option<NewCopy> {
    let member = plan.members.get(copy.at)?;
    Some(NewCopy {
        id: WorkingCopyId::new(),
        repo_id: member.repo.id,
        name: member.name.clone(),
        path: Some(copy.place.clone()),
        branch: held.branch.clone(),
        base: member.base.clone(),
        git_entry: copy.git_entry.clone(),
        ord: member.ord,
        from_sandbox: copy.from_sandbox,
        start_commit: copy.made_at.clone(),
        settings_hash: copy.settings_hash.clone(),
        review_baseline: copy.review_baseline.clone(),
    })
}

/// Each member of `plan`: its copy's name and its repository, the primary
/// first.
pub(super) fn members_of(plan: &SetPlan) -> Vec<(&str, &Repo)> {
    plan.members
        .iter()
        .map(|member| (member.name.as_str(), &member.repo))
        .collect()
}

/// The set's refusal while the daemon is stopping, logged by its code for
/// the making of `maker`.
fn stopped(maker: &Maker) -> ServiceError {
    let refused = ServiceError::Set(stopping(super::containers::DAEMON_STOPPING));
    maker.debug(&refused.logged());
    refused
}

/// The unit's live copies once `plan`'s agent is saved with `rows` (the
/// copies it made or adopted), in the unit's order as a read gives them:
/// those rows, each copy it kept as it is, and the copies outside its set.
/// What the agent is answered with when it cannot be read back.
pub fn copies_once_saved(plan: &SetPlan, rows: &[NewCopy]) -> Vec<AgentCopy> {
    let entry = |repo_id: RepoId, name: &str, branch: &str, base: &str| AgentCopy {
        repo_id,
        name: name.to_owned(),
        branch: Some(branch.to_owned()),
        base: Some(base.to_owned()),
    };
    let saved = rows.iter().map(|row| {
        (
            row.ord,
            entry(row.repo_id, &row.name, &row.branch, &row.base),
        )
    });
    let kept = plan
        .members
        .iter()
        .filter_map(|member| match &member.place {
            CopyPlace::Reuse(row) => Some(row),
            _ => None,
        })
        .chain(&plan.outside)
        .map(|row| {
            (
                row.ord,
                entry(row.repo_id, &row.name, &row.branch, &row.base),
            )
        });
    let mut copies: Vec<(i64, AgentCopy)> = saved.chain(kept).collect();
    copies.sort_by_key(|(ord, _)| *ord);
    copies.into_iter().map(|(_, copy)| copy).collect()
}

/// `e`, met while `member`'s copy was made, as the set's refusal: a taken
/// place is `in_the_way`; a taken branch `branch_taken`, but for a copy made
/// on the unit's branch as it is, whose branch git says is checked out in
/// another working copy, `branch_checked_out`; any other failure
/// `copy_failed`. Logged by the agent's id, the refusal's code and the git
/// error's code, never git's words or a path. A copy whose git errors pass
/// through answers `e` as it is, unlogged here.
pub(super) fn copy_refused(member: &Planned, held: &Held, e: GitError) -> ServiceError {
    if member.git_error_passes {
        return ServiceError::Git(e);
    }
    let refusal = match &e {
        GitError::WorktreeExists(_) => in_the_way(&member.name, &held.unit, &member.name),
        GitError::BranchExists(_) if member.place.on_branch() => {
            branch_checked_out(&member.name, &held.branch)
        }
        GitError::BranchExists(_) => branch_taken(&member.name, &held.branch),
        _ => copy_failed(&member.name),
    };
    let git = ServiceError::Git(e);
    let refused = ServiceError::Set(refusal);
    held.maker.warn(&format!(
        "a working copy could not be made: {}, {}",
        refused.logged(),
        git.logged()
    ));
    refused
}

/// Deletes `branch` in `repo`, made by the making of `maker`
/// at `commit`, only while it still points there: a branch that moved (on,
/// or back) or is gone is kept, and nothing is logged of it. The delete is
/// git's own compare (`update-ref -d <ref> <commit>`), never a forced one.
/// Logs codes only. The caller holds the repository's git lock.
pub(super) async fn delete_branch_still_at(repo: &Path, branch: &str, commit: &str, maker: &Maker) {
    let deleted = match git::rev_parse(repo, &format!("refs/heads/{branch}")).await {
        Ok(Some(tip)) if tip == commit => git::delete_branch_at(repo, branch, commit).await,
        Ok(_) => return,
        Err(e) => Err(e),
    };
    if let Err(e) = deleted {
        let logged = ServiceError::Git(e).logged().into_owned();
        maker.warn(&format!(
            "the branch of a working copy that was not saved could not be deleted: {logged}"
        ));
    }
}

/// The commit `branch` points at in `repo`, just made there by the creation
/// of `maker`: what a take-back compares before it deletes the
/// branch. `None` when the branch is not there, and when git fails, which
/// is logged by its code. The caller holds the repository's git lock.
async fn tip_of_new_branch(repo: &Path, branch: &str, maker: &Maker) -> Option<String> {
    match git::rev_parse(repo, &format!("refs/heads/{branch}")).await {
        Ok(tip) => tip,
        Err(e) => {
            let logged = ServiceError::Git(e).logged().into_owned();
            maker.warn(&format!("the commit a working copy's branch was made at could not be read, so a take-back keeps the branch: {logged}"));
            None
        }
    }
}

/// Removes the one registration git keeps for `place` when nothing is on
/// disk there (its folder was deleted, and git was not told): git would
/// otherwise refuse to make a copy at a place that is free. Never `prune`,
/// which would drop every worktree whose folder is missing. Best effort:
/// a failure to list or remove is logged by its code, each in its own
/// sentence, for the making of `maker`, and the add then
/// refuses as git does. The caller holds the repository's git lock.
async fn forget_stale_registration(repo: &Path, place: &Path, maker: &Maker) {
    if !matches!(tokio::fs::symlink_metadata(place).await, Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return;
    }
    let listed = match git::list_worktrees(repo).await {
        Ok(listed) => listed,
        Err(e) => {
            let logged = ServiceError::Git(e).logged().into_owned();
            maker.warn(&format!("the worktrees of a repository could not be listed to free a working copy's place: {logged}"));
            return;
        }
    };
    let Some(here) = canonical_place(place).await else {
        return;
    };
    for entry in listed {
        if canonical_place(&entry.path).await.as_ref() == Some(&here) {
            if let Err(e) = git::remove_worktree_at(repo, &entry.path).await {
                stale_registration_stays(maker, e);
            }
        }
    }
}

/// Logs by its code `e`, git's failure to remove the stale registration at
/// a working copy's place, for the making of `maker`.
fn stale_registration_stays(maker: &Maker, e: GitError) {
    let logged = ServiceError::Git(e).logged().into_owned();
    maker.warn(&format!(
        "a stale registration at a working copy's place could not be removed: {logged}"
    ));
}

/// `path` with its parent folder made canonical and its last name kept:
/// the same place however its folders were spelled (a link among them),
/// though nothing is there.
async fn canonical_place(path: &Path) -> Option<PathBuf> {
    let parent = tokio::fs::canonicalize(path.parent()?).await.ok()?;
    Some(parent.join(path.file_name()?))
}
