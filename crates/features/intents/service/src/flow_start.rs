//! An intent sent with a flow: reserved and checked as a start is, its
//! unit's working copies made with no agent (the run's integration copies),
//! then written `Sent` by the caller in the run's own transaction. And the
//! guard a resolve asks, which the flows feature gives: this crate never
//! names a flows type.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helmsmith_agents_service::named_repo_of_start;
use helmsmith_agents_service::rows::working_copies::{CopyRow, WorkingCopyRows};
use helmsmith_kernel::paths::{repo_folder_name, UnitKey};
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::agent::{Isolation, Repo};
use helmsmith_protocol::ids::{FlowRunId, IntentId, RepoId};
use helmsmith_protocol::intent::{Intent, IntentState, IntentVersion, VersionAuthor};

use super::brief::{self, Place};
use super::error::named_repo;
use super::execution::{intent_sandbox, wrong_state_or_phase};
use super::lifecycle::{snapshot, touch};
use super::{queue, IntentError, IntentService, Reservation};

/// The integration copies a flow's start made: the unit's branch, and
/// every live copy of the unit in the set's order.
pub struct UnitMade {
    pub branch: String,
    pub copies: Vec<CopyRow>,
}

/// One copy an intent's unit has had: its repository, its folder's name,
/// its branch, the branch its changes are counted against, whether it was
/// removed, and why a removal kept it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitCopy {
    pub repo_id: RepoId,
    pub name: String,
    pub branch: String,
    pub base: String,
    pub removed: bool,
    pub kept: Option<String>,
    /// The commit its branch was cut from, when Helmsmith cut it.
    pub start_commit: Option<String>,
    /// When its row was made.
    pub created_at: DateTime<Utc>,
    /// Its entry under the repository's `worktrees/`, as recorded when it was
    /// made.
    pub git_entry: Option<String>,
    /// Its folder, as recorded when it was made.
    pub path: Option<std::path::PathBuf>,
}

/// Why a resolve may not go on now.
#[derive(Debug)]
pub enum GuardRefusal {
    /// The run is live: `FlowRunning` with this sentence.
    Live(String),
    /// The store failed: the resolve is refused as the intents service
    /// refuses a store failure (`IntentError::Store`, `store_error`, 500).
    Store(StoreError),
}

/// What a resolve asks before it goes on.
#[async_trait]
pub trait ResolveGuard: Send + Sync {
    /// `Err` when `intent` may not be resolved now. Reads the run's `state`
    /// column alone, so a run whose other columns are corrupt is live until
    /// Stop.
    async fn may_resolve(&self, intent: &Intent) -> Result<(), GuardRefusal>;

    /// After `intent` was resolved: the flows' clean-up. Its failures are
    /// logged by code.
    async fn after_resolve(&self, _intent: &Intent) {}
}

/// An intent reserved for a flow run's start: checked, its copies made,
/// then written by the caller in the run's transaction. Dropping it
/// releases the reservation.
pub struct FlowStart {
    service: IntentService,
    _reservation: Reservation,
    intent: Intent,
    primary: Repo,
}

impl IntentService {
    /// Reserves `id` and reads it.
    ///
    /// # Errors
    ///
    /// `NotFound`; `InvalidState` unless it is `Complete`; `RepoNotFound`
    /// when its repository is gone; the store's.
    pub async fn flow_start(&self, id: IntentId) -> Result<FlowStart, IntentError> {
        let reservation = self.reserve(id).await;
        let intent = self.get(id).await?;
        self.refuse_owned_intent(&intent).await?;
        if intent.state != IntentState::Complete {
            return Err(wrong_state_or_phase(&intent, "complete"));
        }
        let primary = named_repo_of_start(&self.inner.store, intent.repo_id, &intent)
            .await?
            .ok_or(IntentError::RepoNotFound)?;
        Ok(FlowStart {
            service: self.clone(),
            _reservation: reservation,
            intent,
            primary,
        })
    }

    /// Sets the guard every resolve asks first; `None` removes it.
    pub fn set_resolve_guard(&self, guard: Option<Arc<dyn ResolveGuard>>) {
        *self
            .inner
            .resolve_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = guard;
    }

    /// The guard every resolve asks first.
    pub(crate) fn resolve_guard(&self) -> Option<Arc<dyn ResolveGuard>> {
        self.inner
            .resolve_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Every copy the intent's unit has had, in the set's order.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn unit_copies(&self, id: IntentId) -> Result<Vec<UnitCopy>, IntentError> {
        let rows = self.inner.store.copies_of_unit(UnitKey::Intent(id)).await?;
        Ok(rows
            .into_iter()
            .map(|row| UnitCopy {
                repo_id: row.repo_id,
                name: row.name,
                branch: row.branch,
                base: row.base,
                removed: row.removed_at.is_some(),
                kept: row.kept,
                start_commit: row.start_commit,
                created_at: row.created_at,
                git_entry: row.git_entry,
                path: row.path,
            })
            .collect())
    }
}

impl FlowStart {
    pub fn intent(&self) -> &Intent {
        &self.intent
    }

    /// The checks of the start that make nothing: the intent not a design or
    /// a plan; its accepted dependencies resolved; each of its repositories with source control
    /// (the primary, then the others in order); no sandbox default, which
    /// would apply to a step's agent (a step intent starts from a branch of
    /// this computer, so as a worktree agent: any sandbox default applies);
    /// then its base branch, as every start checks it.
    ///
    /// # Errors
    ///
    /// `FlowDocumentKind` for a design or a plan; `DependenciesUnresolved`;
    /// `FlowNeedsSourceControl` with the
    /// repository's folder name; `FlowIsolation` with the sandbox's name;
    /// `Invalid` for a base branch that is not valid or is gone; the
    /// store's.
    pub async fn check_set(&self) -> Result<(), IntentError> {
        // A design or a plan is one agent's document: a flow's steps file
        // nothing as the intent's.
        if crate::brief::files_document(&self.intent) {
            return Err(IntentError::FlowDocumentKind);
        }
        let service = &self.service;
        let store = &service.inner.store;
        let resolved = queue::resolved_ids(store).await?;
        if !queue::dependencies_resolved(&self.intent, &resolved) {
            return Err(IntentError::DependenciesUnresolved);
        }
        if self.primary.is_plain() {
            return Err(IntentError::FlowNeedsSourceControl(repo_folder_name(
                &self.primary.path,
            )));
        }
        for id in &self.intent.more_repo_ids {
            let repo = named_repo(store, *id)
                .await?
                .ok_or(IntentError::RepoNotFound)?;
            if repo.is_plain() {
                return Err(IntentError::FlowNeedsSourceControl(repo_folder_name(
                    &repo.path,
                )));
            }
        }
        let defaults = store.agent_defaults().await?;
        if let Some(kind) = intent_sandbox(Isolation::Worktree, defaults.isolation.sandbox.default)
        {
            return Err(IntentError::FlowIsolation(kind.label()));
        }
        service
            .checked_base_branch(&self.intent, &self.primary)
            .await?;
        Ok(())
    }

    /// The unit's copies made as an intent's start makes its set, with no
    /// agent: its plan decided and checked first, then each copy made, and
    /// what a failure made taken back.
    ///
    /// # Errors
    ///
    /// The set's refusals, as a start's; the store's.
    pub async fn make_unit(&self) -> Result<UnitMade, IntentError> {
        let service = &self.service;
        let agents = &service.inner.agents;
        let base = service
            .checked_base_branch(&self.intent, &self.primary)
            .await?;
        let plan = agents
            .plan_intent_set(&self.intent, &self.primary, base.as_deref(), false)
            .await?;
        let branch = plan.branch.clone().unwrap_or_default();
        let copies = agents.make_unit_copies(plan).await?;
        Ok(UnitMade { branch, copies })
    }

    /// The intent as the run's start writes it (`Sent` now, `sent_at`,
    /// `flow_run_id`, no agent, no start error), and its `Send` version, as
    /// Send writes one.
    pub fn sent(&self, run: FlowRunId, now: DateTime<Utc>) -> (Intent, IntentVersion) {
        let mut sent = self.intent.clone();
        sent.state = IntentState::Sent;
        sent.agent_id = None;
        sent.sent_at = Some(now);
        sent.flow_run_id = Some(run);
        sent.last_start_error = None;
        touch(&mut sent);
        let version = snapshot(&sent, VersionAuthor::Send);
        (sent, version)
    }

    /// The intent rendered as a lone agent's first message renders it, as a
    /// flow run's trigger gives it: the accepted dependencies' summaries
    /// listed, its References by their labels alone (nothing is copied for a
    /// run), and no sentence telling anyone to fetch or rebase (a flow's
    /// steps do not push or rebase).
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn first_message(&self) -> Result<String, IntentError> {
        let deps = self.service.dep_summaries(&self.intent).await?;
        let extras = brief::BriefExtras {
            references: self
                .intent
                .references
                .iter()
                .map(|r| brief::GivenReference {
                    kind: r.kind,
                    label: r.shown_label(),
                    given: brief::Given::NotGiven(String::new()),
                })
                .collect(),
            ..brief::BriefExtras::default()
        };
        Ok(brief::compose_with(&self.intent, &deps, Place::FlowRun, &[], &extras).first_message)
    }

    /// After the caller's commit: publishes the intent's update, then
    /// releases it.
    pub fn finish(self, written: &Intent) {
        self.service.publish_updated(written);
    }
}
