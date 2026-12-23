//! A flow step's intent: made `Complete` with fixed content and no polish, sent through
//! the queue like any intent, and started with the brief a seam gives, which the flows
//! feature fills (this crate never names a flows type). The person cannot change one: it
//! is the flow's.
//!
//! The seam's methods are called with the start lock and the intent's reservation held,
//! so they take no lock: `brief` only reads, and `started` and `start_failed` only hand
//! their news on and return.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::agent::{AgentProgram, Effort};
use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId, MessageId};
use helmsmith_protocol::intent::{
    slugify, Content, FlowStepOrigin, Intent, IntentKind, IntentOrigin, IntentState, IntentVersion,
    Phase, Seed, SeedSource, VersionAuthor, SLUG_MAX,
};

use super::execution::{wrong_state_or_phase, StartFailure};
use super::lifecycle::touch;
use super::rows::intents::IntentRows;
use super::{IntentError, IntentService, SLUG_SAVE_ATTEMPTS, TITLE_MAX};
use helmsmith_agents_service::rows::agents::AgentRows;

/// The refusal of a step intent named as a dependency.
pub(crate) const NOT_A_DEPENDENCY: &str = "an intent made by a flow cannot be a dependency";
/// The most characters of a step intent's slug the step's own part takes.
const STEP_PART_MAX: usize = 24;
/// What joins a step intent's slug's two parts.
const STEP_SEPARATOR: &str = "--";

/// A step intent to make: whose run and step it is, and how its agent runs.
#[derive(Debug, Clone)]
pub struct NewStepIntent {
    pub parent: IntentId,
    pub run_id: FlowRunId,
    pub step_id: String,
    pub role: String,
    pub program: AgentProgram,
    /// The run's branch: every copy is cut from it, each in its own repository.
    pub base_branch: String,
}

/// A step intent's first turn, as its flow gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct StepBrief {
    /// Added after the set's own opening sentences.
    pub system_append: String,
    pub first_message: String,
    /// The first message's id: a second send of it sends nothing.
    pub message_id: MessageId,
    pub model: Option<String>,
    pub effort: Option<Effort>,
}

/// Why the seam gives no brief.
#[derive(Debug)]
pub enum StepRefusal {
    /// The step has moved on (its attempt ended, the run stopped): the intent goes back
    /// to `Complete`, nothing is made, no start error is recorded.
    Withdrawn,
    /// The start fails with `sentence` (no model of the step fits, say); `message` is
    /// the id the attempt's first message would have had.
    Refused {
        message: MessageId,
        sentence: String,
    },
    /// The store could not be read: the intent waits `Queued` for a later pass.
    Store(StoreError),
}

/// What a step intent's start asks of its flow, and tells it.
#[async_trait]
pub trait FlowSteps: Send + Sync {
    /// The brief of `intent`'s start.
    async fn brief(&self, intent: &Intent) -> Result<StepBrief, StepRefusal>;
    /// The step intent is `Sent`, its agent made and its first message (`message`, the
    /// brief's id) accepted, sent now or before.
    async fn started(&self, intent: &Intent, agent: AgentId, message: MessageId);
    /// The start of the brief `message` failed with `sentence` (recorded as
    /// `last_start_error`); the intent is `Complete` again.
    async fn start_failed(&self, intent: &Intent, message: MessageId, sentence: &str);
}

/// A step intent's slug: `{intent slug}--{step part}`, the step part `step` as a slug of
/// at most [`STEP_PART_MAX`] characters (`step` when it holds no letter or digit), the
/// whole at most [`SLUG_MAX`], the intent part cut to fit with its trailing hyphens
/// trimmed. The repository's numbering ([`IntentService::free_slug`]) comes after.
pub(crate) fn step_slug(intent_slug: &str, step: &str) -> String {
    let step_part = if step.chars().any(|c| c.is_ascii_alphanumeric()) {
        let whole = slugify(step);
        let cut = &whole[..whole.len().min(STEP_PART_MAX)];
        cut.trim_end_matches('-').to_owned()
    } else {
        "step".to_owned()
    };
    let room = SLUG_MAX.saturating_sub(STEP_SEPARATOR.len() + step_part.len());
    let intent_part = intent_slug[..intent_slug.len().min(room)].trim_end_matches('-');
    format!("{intent_part}{STEP_SEPARATOR}{step_part}")
}

/// `InvalidState` for an intent neither a flow step nor a routine made: only they are
/// withdrawn and resolved by their owner.
fn refuse_unowned(intent: &Intent) -> Result<(), IntentError> {
    if intent.flow_step_origin().is_some() || intent.routine_origin().is_some() {
        return Ok(());
    }
    Err(wrong_state_or_phase(intent, "a flow step's or a routine's"))
}

/// A step intent's title: `{role} · {intent title}`, at most [`TITLE_MAX`] characters.
fn step_title(role: &str, title: &str) -> String {
    format!("{role} · {title}")
        .chars()
        .take(TITLE_MAX)
        .collect()
}

impl IntentService {
    /// Sets the seam a step intent's start asks; `None` removes it. Kicks the scheduler,
    /// so a step intent that waited for it starts.
    pub fn set_flow_steps(&self, steps: Option<Arc<dyn FlowSteps>>) {
        *self
            .inner
            .flow_steps
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = steps;
        self.kick_scheduler();
    }

    pub(crate) fn flow_steps(&self) -> Option<Arc<dyn FlowSteps>> {
        self.inner
            .flow_steps
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Makes a step intent of `new.parent`'s run: `Complete`, phase `Review`, with no
    /// polish; its title `{role} · {parent title}`, kind `task`, no items, the parent's
    /// repositories, origin `FlowStep`, its parent, the slug of [`step_slug`] numbered
    /// in the repository, `base_branch` and `program`; its `Seed` version, and
    /// `IntentCreated`.
    ///
    /// # Errors
    ///
    /// `NotFound` (the parent); `Store`.
    pub async fn make_step_intent(&self, new: NewStepIntent) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.make_step_now(new).await })
            .await
    }

    async fn make_step_now(&self, new: NewStepIntent) -> Result<Intent, IntentError> {
        let store = &self.inner.store;
        let parent = self.get(new.parent).await?;
        let title = step_title(&new.role, &parent.content.title);
        let base_slug = step_slug(&parent.slug, &new.step_id);
        let content = Content {
            title: title.clone(),
            kind: IntentKind::Task,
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
                repo_id: parent.repo_id,
                more_repo_ids: parent.more_repo_ids.clone(),
                slug: self.free_slug(parent.repo_id, &base_slug, "").await?,
                state: IntentState::Complete,
                phase: Phase::Review,
                seed: Seed {
                    source: SeedSource::Text,
                    text: title.clone(),
                    kind: Some(IntentKind::Task),
                },
                content: content.clone(),
                agent_id: None,
                created_at: now,
                updated_at: now,
                queued_at: None,
                sent_at: None,
                resolved_at: None,
                last_start_error: None,
                base_branch: Some(new.base_branch.clone()),
                origin: Some(IntentOrigin::FlowStep(FlowStepOrigin {
                    run_id: new.run_id,
                    node_id: new.step_id.clone(),
                })),
                program: Some(new.program),
                flow_run_id: None,
                parent_intent_id: Some(parent.id),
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
            match store.insert_intent(&intent, &first).await {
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

    /// The step intent of `parent`'s run `run` for `step`, if made.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn step_intent(
        &self,
        parent: IntentId,
        run: FlowRunId,
        step: &str,
    ) -> Result<Option<Intent>, IntentError> {
        let all = self.step_intents(parent).await?;
        Ok(all.into_iter().find(|intent| {
            intent
                .flow_step_origin()
                .is_some_and(|origin| origin.run_id == run && origin.node_id == step)
        }))
    }

    /// Every step intent of `parent`, of every run.
    ///
    /// # Errors
    ///
    /// The store's.
    pub async fn step_intents(&self, parent: IntentId) -> Result<Vec<Intent>, IntentError> {
        Ok(self.inner.store.step_intents_of(parent).await?)
    }

    /// Sends a step intent as Send does: it starts now, or waits `Queued`. A `Sent` one
    /// whose agent is closed is let go first (no agent, `Complete`), so it gets a new
    /// agent on the same copies. A `Complete` one with an open agent attached (a start
    /// cut short) adopts that agent.
    ///
    /// # Errors
    ///
    /// `InvalidState` for an intent that is not a step's, or in any other state (a `Sent`
    /// one whose agent is open); then as Send.
    pub async fn send_step(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move { svc.send_step_now(id).await })
            .await
    }

    async fn send_step_now(&self, id: IntentId) -> Result<Intent, IntentError> {
        let starts = self.lock_starts().await;
        let reservation = self.reserve(id).await;
        let mut intent = self.get(id).await?;
        if intent.flow_step_origin().is_none() {
            return Err(wrong_state_or_phase(&intent, "a flow step's"));
        }
        if intent.state == IntentState::Sent && !self.agent_open(intent.agent_id).await? {
            intent.state = IntentState::Complete;
            intent.agent_id = None;
            touch(&mut intent);
            self.inner.store.save_intent(&intent).await?;
            self.publish_updated(&intent);
        }
        if intent.state != IntentState::Complete {
            return Err(wrong_state_or_phase(&intent, "complete"));
        }
        self.send_reserved(intent, starts, reservation).await
    }

    /// Whether `agent` is an open agent.
    async fn agent_open(&self, agent: Option<AgentId>) -> Result<bool, IntentError> {
        let Some(agent) = agent else {
            return Ok(false);
        };
        let read = self.inner.store.get_agent(agent).await?;
        Ok(read.is_some_and(|agent| agent.closed_at.is_none()))
    }

    /// A `Queued` flow step's or routine's intent back to `Complete`; any other state is
    /// left as it is.
    ///
    /// # Errors
    ///
    /// `NotFound`; `InvalidState` for an intent neither a flow step nor a routine made;
    /// the store's.
    pub async fn withdraw_owned(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            let _starts = svc.lock_starts().await;
            let _reservation = svc.reserve(id).await;
            let mut intent = svc.get(id).await?;
            refuse_unowned(&intent)?;
            if intent.state == IntentState::Queued {
                svc.back_to_complete(&mut intent).await?;
            }
            Ok(intent)
        })
        .await
    }

    /// A flow step's or routine's intent `Resolved`, whatever its state but `Resolved`: no
    /// guard is asked and no copy is removed.
    ///
    /// # Errors
    ///
    /// `NotFound`; `InvalidState` for an intent neither a flow step nor a routine made;
    /// the store's.
    pub async fn resolve_owned(&self, id: IntentId) -> Result<Intent, IntentError> {
        let svc = self.clone();
        self.detached(async move {
            let _reservation = svc.reserve(id).await;
            let mut intent = svc.get(id).await?;
            refuse_unowned(&intent)?;
            if intent.state != IntentState::Resolved {
                intent.state = IntentState::Resolved;
                intent.queued_at = None;
                intent.resolved_at = Some(Utc::now());
                touch(&mut intent);
                svc.inner.store.save_intent(&intent).await?;
                svc.publish_updated(&intent);
            }
            Ok(intent)
        })
        .await
    }

    /// A `Queued` intent saved `Complete` again, its start error kept, and published.
    async fn back_to_complete(&self, intent: &mut Intent) -> Result<(), IntentError> {
        intent.state = IntentState::Complete;
        intent.queued_at = None;
        touch(intent);
        self.inner.store.save_intent(intent).await?;
        self.publish_updated(intent);
        Ok(())
    }

    /// `MadeByFlow` when `intent` is a flow step's: the person changes the flow, not it.
    /// The flow's id is read from its run's row; when that cannot be read, the sentence
    /// names no flow.
    pub(crate) async fn refuse_step_intent(&self, intent: &Intent) -> Result<(), IntentError> {
        let Some(origin) = intent.flow_step_origin() else {
            return Ok(());
        };
        let flow = self
            .inner
            .store
            .flow_of_run(origin.run_id)
            .await
            .ok()
            .flatten();
        Err(IntentError::MadeByFlow { flow })
    }

    /// [`Self::refuse_step_intent`] of the intent `id`, read first (steps only: a person
    /// may resolve a routine's intent); an intent that is not there is left to the caller
    /// to refuse.
    pub(crate) async fn refuse_step_intent_id(&self, id: IntentId) -> Result<(), IntentError> {
        match self.inner.store.get_intent(id).await? {
            Some(intent) => self.refuse_step_intent(&intent).await,
            None => Ok(()),
        }
    }

    /// A step intent's start, the caller holding its reservation (and the start lock):
    /// the seam's brief first, so every failure after it is told with the brief's id.
    /// With no seam set it waits `Queued`. A withdrawn brief puts it back `Complete`
    /// with nothing made. An open agent already attached (a start cut short) is adopted.
    /// Otherwise it starts as any intent does, with the brief; a failure records its
    /// error as any does, then puts the intent back `Complete` (never retried by the
    /// queue) and tells the seam.
    pub(super) async fn start_step(&self, mut intent: Intent) -> Result<Intent, StartFailure> {
        let Some(steps) = self.flow_steps() else {
            tracing::debug!(intent_id = %intent.id, "a step intent waits for its flow");
            if intent.state == IntentState::Complete {
                self.save_queued(&mut intent, Utc::now()).await?;
            }
            return Ok(intent);
        };
        let Some(brief) = self.ask_brief(&*steps, &mut intent).await? else {
            return Ok(intent);
        };
        let open = self.inner.store.list_agents(false).await?;
        if let Some(attached) = open.into_iter().find(|a| a.intent_id == Some(intent.id)) {
            return self.adopt_step(intent, attached.id, &brief, &*steps).await;
        }
        let id = intent.id;
        match self.start_agent(intent, Some(&brief)).await {
            Ok(sent) => {
                if let (IntentState::Sent, Some(agent)) = (sent.state, sent.agent_id) {
                    steps.started(&sent, agent, brief.message_id).await;
                }
                Ok(sent)
            }
            Err(failure) => Err(self
                .step_failed(&*steps, id, brief.message_id, failure)
                .await),
        }
    }

    /// The seam's brief of `intent`'s start; `None` when the start ends here with the
    /// intent as it is left: withdrawn (back to `Complete`, nothing made), or waiting
    /// `Queued` for a store that could not be read. A refusal is recorded and told as a
    /// failed start.
    async fn ask_brief(
        &self,
        steps: &dyn FlowSteps,
        intent: &mut Intent,
    ) -> Result<Option<StepBrief>, StartFailure> {
        match steps.brief(intent).await {
            Ok(brief) => Ok(Some(brief)),
            Err(StepRefusal::Withdrawn) => {
                if intent.state == IntentState::Queued {
                    self.back_to_complete(intent).await?;
                }
                Ok(None)
            }
            Err(StepRefusal::Refused { message, sentence }) => {
                self.record_start_error(intent, sentence.clone()).await;
                let failure = StartFailure {
                    error: IntentError::Invalid(sentence),
                    recorded: true,
                };
                Err(self.step_failed(steps, intent.id, message, failure).await)
            }
            Err(StepRefusal::Store(e)) => {
                tracing::warn!(intent_id = %intent.id, class = e.class(), "a step intent's brief could not be read; it waits");
                if intent.state == IntentState::Complete {
                    self.save_queued(intent, Utc::now()).await?;
                }
                Ok(None)
            }
        }
    }

    /// A start cut short between making the agent and saving `Sent`: its first message
    /// sent once under the brief's id (already sent counts as sent), then the intent
    /// saved `Sent` with that agent and the seam told.
    async fn adopt_step(
        &self,
        intent: Intent,
        agent: AgentId,
        brief: &StepBrief,
        steps: &dyn FlowSteps,
    ) -> Result<Intent, StartFailure> {
        let sent_once = self
            .inner
            .agents
            .send_message_once(agent, brief.first_message.clone(), brief.message_id, None)
            .await;
        if let Err(e) = sent_once {
            let mut failed = intent;
            let e = IntentError::from(e);
            tracing::warn!(intent_id = %failed.id, agent_id = %agent, "could not start the intent's agent: {}", e.logged());
            self.record_start_error(&mut failed, super::execution::agent_start_error(&e))
                .await;
            let failure = StartFailure {
                error: e,
                recorded: true,
            };
            return Err(self
                .step_failed(steps, failed.id, brief.message_id, failure)
                .await);
        }
        let sent = self.save_sent(&intent, agent).await?;
        steps.started(&sent, agent, brief.message_id).await;
        Ok(sent)
    }

    /// After a step intent's failed start: the intent `Complete` again (a queued one is
    /// never tried again by the queue), and the seam told its recorded error.
    async fn step_failed(
        &self,
        steps: &dyn FlowSteps,
        id: IntentId,
        message: MessageId,
        failure: StartFailure,
    ) -> StartFailure {
        let mut read = match self.get(id).await {
            Ok(read) => read,
            Err(e) => {
                tracing::error!(intent_id = %id, "a failed step start could not be read again: {}", e.logged());
                return failure;
            }
        };
        if read.state == IntentState::Queued {
            if let Err(e) = self.back_to_complete(&mut read).await {
                tracing::error!(intent_id = %id, "a failed step start could not be put back: {}", e.logged());
            }
        }
        let sentence = read
            .last_start_error
            .clone()
            .unwrap_or_else(|| failure.error.to_string());
        steps.start_failed(&read, message, &sentence).await;
        failure
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_slug_keeps_to_its_parts() {
        let parent = "show-every-applicant-s-hometown-on-a-map";
        assert_eq!(step_slug("show-hometowns", "a"), "show-hometowns--a");
        assert_eq!(
            step_slug(parent, "Review the API"),
            "show-every-applicant-s-hometown--review-the-api"
        );
        assert_eq!(step_slug(parent, "!!!"), format!("{parent}--step"));
        assert_eq!(
            step_slug(parent, "a step id far longer than twenty four"),
            "show-every-applicant-s--a-step-id-far-longer-tha"
        );
        assert!(step_slug(&"x".repeat(48), "y").len() <= SLUG_MAX);
    }

    #[test]
    fn a_step_title_is_cut_to_the_intents_length() {
        assert_eq!(
            step_title("Builder", "Show applicants' hometowns"),
            "Builder · Show applicants' hometowns"
        );
        assert_eq!(step_title("R", &"t".repeat(200)).chars().count(), TITLE_MAX);
    }
}
