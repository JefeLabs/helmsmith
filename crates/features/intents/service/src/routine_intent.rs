//! A routine's intent: made `Complete` by one of the routine's runs, with its composed
//! message as the seed and no polish, and sent only by that run (its routine); the person
//! may resolve it but never send, start or change it. While it waits to start (`Queued`,
//! or `Complete` between its making and its Send) its run may end it in one step under
//! the start lock, so the queue never starts it in between.

use chrono::Utc;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::{IntentId, RepoId};
use helmsmith_protocol::intent::{
    Content, Intent, IntentKind, IntentOrigin, IntentState, IntentVersion, Phase, RoutineRunOrigin,
    Seed, SeedSource, VersionAuthor,
};

use super::execution::wrong_state_or_phase;
use super::lifecycle::touch;
use super::rows::intents::IntentRows;
use super::{IntentError, IntentService, SLUG_SAVE_ATTEMPTS, TITLE_MAX};

/// The refusal of a routine's intent named as a dependency.
pub(crate) const NOT_A_DEPENDENCY_ROUTINE: &str =
    "an intent made by a routine cannot be a dependency";

/// A routine's run's intent to make: its origin, its title and slug, the run's composed
/// message, and where and how its agent runs.
#[derive(Clone)]
pub struct NewRoutineIntent {
    pub origin: RoutineRunOrigin,
    pub title: String,
    pub slug: String,
    pub message: String,
    pub kind: IntentKind,
    pub repo: RepoId,
    pub more_repos: Vec<RepoId>,
    pub program: Option<AgentProgram>,
}

/// What [`IntentService::withdraw_and_resolve_owned`] found.
#[derive(Debug)]
pub enum Withdrawn {
    /// It was `Queued` or `Complete`, and is `Resolved` now: no agent was made.
    Ended(Intent),
    /// It is `Sent` (the queue started it first) or `Resolved` already: left as it is.
    NotWaiting(Intent),
    /// No such intent.
    Gone,
}

impl IntentService {
    /// Makes a routine's run's intent: `Complete`, phase `Review`, with no polish; its seed
    /// the run's message (`Text`, of the routine's kind), its content the title and the
    /// kind and nothing else, origin `Routine`, the slug numbered in the repository, and
    /// its `Seed` version; publishes `IntentCreated`.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn make_routine_intent(&self, new: NewRoutineIntent) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.make_routine_now(new).await })
            .await
    }

    async fn make_routine_now(&self, new: NewRoutineIntent) -> Result<Intent, IntentError> {
        let title: String = new.title.chars().take(TITLE_MAX).collect();
        let content = Content {
            title,
            kind: new.kind,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        };
        let id = IntentId::new();
        let mut attempt = 0;
        loop {
            let now = Utc::now();
            let intent = Intent {
                id,
                repo_id: new.repo,
                more_repo_ids: new.more_repos.clone(),
                slug: self.free_slug(new.repo, &new.slug, "").await?,
                state: IntentState::Complete,
                phase: Phase::Review,
                seed: Seed {
                    source: SeedSource::Text,
                    text: new.message.clone(),
                    kind: Some(new.kind),
                },
                content: content.clone(),
                agent_id: None,
                created_at: now,
                updated_at: now,
                queued_at: None,
                sent_at: None,
                resolved_at: None,
                last_start_error: None,
                base_branch: None,
                origin: Some(IntentOrigin::Routine(new.origin.clone())),
                program: new.program,
                flow_run_id: None,
                parent_intent_id: None,
                group_id: None,
                role: None,
                references: vec![],
                skills: vec![],
            };
            let first = IntentVersion {
                intent_id: id,
                version: 1,
                author: VersionAuthor::Seed,
                content: content.clone(),
                at: now,
            };
            match self.inner.store.insert_intent(&intent, &first).await {
                Ok(()) => {
                    self.inner
                        .bus
                        .publish(helmsmith_protocol::event::EventKind::IntentCreated(
                            intent.clone(),
                        ));
                    return Ok(intent);
                }
                // Another intent took the slug since it was picked.
                Err(StoreError::Conflict(_)) if attempt < SLUG_SAVE_ATTEMPTS => attempt += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Send, for a routine's own intent: it starts now, or waits `Queued`, as Send decides.
    ///
    /// # Errors
    ///
    /// `NotFound`; `InvalidState` for an intent no routine made; then as Send.
    pub async fn send_routine_intent(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            let intent = svc.get(id).await?;
            if intent.routine_origin().is_none() {
                return Err(wrong_state_or_phase(&intent, "a routine's"));
            }
            svc.send_now(id).await
        })
        .await
    }

    /// Ends a routine's intent that has not started: under one hold of the start lock, a
    /// `Queued` or `Complete` one is saved `Resolved` in one write, then published once.
    /// Any other state is left as it is and answered.
    ///
    /// # Errors
    ///
    /// `InvalidState` for an intent no routine made; the store's.
    pub async fn withdraw_and_resolve_owned(&self, id: IntentId) -> Result<Withdrawn, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.withdraw_and_resolve_now(id).await })
            .await
    }

    pub(crate) async fn withdraw_and_resolve_now(
        &self,
        id: IntentId,
    ) -> Result<Withdrawn, IntentError> {
        let _starts = self.lock_starts().await;
        let _reservation = self.reserve(id).await;
        let Some(mut intent) = self.inner.store.get_intent(id).await? else {
            return Ok(Withdrawn::Gone);
        };
        if intent.routine_origin().is_none() {
            return Err(wrong_state_or_phase(&intent, "a routine's"));
        }
        if !matches!(intent.state, IntentState::Queued | IntentState::Complete) {
            return Ok(Withdrawn::NotWaiting(intent));
        }
        intent.state = IntentState::Resolved;
        intent.queued_at = None;
        intent.resolved_at = Some(Utc::now());
        touch(&mut intent);
        self.inner.store.save_intent(&intent).await?;
        self.publish_updated(&intent);
        Ok(Withdrawn::Ended(intent))
    }

    /// `MadeByRoutine` for a routine's intent, `MadeByFlow` for a flow step's: the person
    /// neither starts nor changes either.
    pub(crate) async fn refuse_owned_intent(&self, intent: &Intent) -> Result<(), IntentError> {
        if intent.routine_origin().is_some() {
            return Err(IntentError::MadeByRoutine);
        }
        self.refuse_step_intent(intent).await
    }

    /// [`Self::refuse_owned_intent`] of the intent `id`, read first; an intent that is not
    /// there is left to the caller to refuse.
    pub(crate) async fn refuse_owned_intent_id(&self, id: IntentId) -> Result<(), IntentError> {
        match self.inner.store.get_intent(id).await? {
            Some(intent) => self.refuse_owned_intent(&intent).await,
            None => Ok(()),
        }
    }
}
