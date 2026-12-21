//! The daemon's step runner: an agent step's attempt is a turn of a step
//! agent, the agent of a step intent the intents service makes and sends
//! through its queue, so slots, limits, program holds and the queue limit
//! apply as to any intent.
//!
//! Locks are taken in one order, never the other way: the run's draining
//! claim (held by the drainer while it calls the runner), the step's lock
//! here, the intents' start lock, an intent's reservation, a repository's
//! git lock, an agent's turn reservation. No report is ever made while any
//! of them is held: every report goes through the run's queue
//! ([`queue::RunQueues`]), whose one worker makes it with none held.

mod briefs;
mod merge;
mod needs_you;
mod publish;
mod queue;
mod texts;
mod turns;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use async_trait::async_trait;
use helmsmith_agents_service::rows::agents::AgentRows;
use helmsmith_agents_service::rows::working_copies::{CopyRow, WorkingCopyRows};
use helmsmith_agents_service::{AgentService, Sent, ServiceError};
use helmsmith_flow_spec::run_table::Program;
use helmsmith_flow_spec::{StepConfig, StepKind, TaskStep};
use helmsmith_intents_service::{FlowSteps, IntentService, NewStepIntent};
use helmsmith_kernel::git::{self, CopyRecord};
use helmsmith_kernel::paths::UnitKey;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::{FlowRunId, MessageId};
use helmsmith_protocol::intent::{Intent, IntentState};
use helmsmith_repositories_service::rows::repos::RepoRows;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::Mutex as AsyncMutex;

pub use self::needs_you::{needs_you_line, NEEDS_YOU};
use self::queue::{QueueItem, RunQueues};
use self::texts::{turn_text, with_guidance};
use crate::engine::{
    AttemptStatus, NotBuilt, Refused, StepAction, StepEvent, StepExit, StepRunner, StepStart,
    PUBLISH_ACTION_NOT_BUILT, RUNS_NOTHING,
};
use crate::rows::runs::FlowRunRows;
use crate::runs::StepExits;
use crate::{FlowsService, ProgramsHere};

/// What the step runner is made of.
pub struct StepParts {
    pub store: Store,
    pub intents: IntentService,
    pub agents: AgentService,
    pub flows: FlowsService,
    pub tasks: TaskScope,
    pub programs: Arc<dyn ProgramsHere>,
}

/// A run's step.
type StepKey = (FlowRunId, String);

/// The daemon's [`StepRunner`] of agent steps.
pub struct FlowStepRunner {
    parts: StepParts,
    /// Where it reports, once connected.
    exits: OnceLock<StepExits>,
    queues: RunQueues,
    /// One lock per run and step, so one can be taken before the step's
    /// intent exists.
    locks: Mutex<HashMap<StepKey, Arc<AsyncMutex<()>>>>,
    /// Each start asked for, by run, step and attempt: what its brief says
    /// why it starts.
    starts: Mutex<HashMap<(FlowRunId, String, u32), StepStart>>,
    /// Each attempt's current turn, once a person's turn resumed it.
    current: Mutex<HashMap<(FlowRunId, String, u32), MessageId>>,
    /// Itself, for the queues' workers.
    me: Weak<FlowStepRunner>,
}

/// A turn's message id: the first 16 bytes of SHA-256 of `helmsmith flow
/// turn`, NUL, the run id, NUL, the step id, NUL, the attempt in decimal,
/// as a UUID with the version nibble 8 and the RFC 4122 variant.
pub fn turn_message_id(run: FlowRunId, step: &str, attempt: u32) -> MessageId {
    let mut hash = Sha256::new();
    hash.update(b"helmsmith flow turn\0");
    hash.update(run.to_string().as_bytes());
    hash.update(b"\0");
    hash.update(step.as_bytes());
    hash.update(b"\0");
    hash.update(attempt.to_string().as_bytes());
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    MessageId(uuid::Uuid::from_bytes(bytes))
}

/// The protocol's program of flow-spec's.
fn agent_program(program: Program) -> AgentProgram {
    match program {
        Program::ClaudeCode => AgentProgram::ClaudeCode,
        Program::Agy => AgentProgram::Agy,
    }
}

impl FlowStepRunner {
    pub fn new(parts: StepParts) -> Arc<FlowStepRunner> {
        Arc::new_cyclic(|me| FlowStepRunner {
            parts,
            exits: OnceLock::new(),
            queues: RunQueues::default(),
            locks: Mutex::default(),
            starts: Mutex::default(),
            current: Mutex::default(),
            me: me.clone(),
        })
    }

    /// Where it reports; set once, after the runs are made over it. Before,
    /// a report is dropped with a `WARN` by its code (`runner_not_connected`).
    pub fn connect(&self, exits: StepExits) {
        let _ = self.exits.set(exits);
    }

    /// The seam a step intent's start asks.
    pub fn flow_steps(self: &Arc<Self>) -> Arc<dyn FlowSteps> {
        Arc::new(briefs::Seam(Arc::downgrade(self)))
    }

    /// Holds `run`'s queue worker before its next item until the guard is
    /// dropped.
    #[cfg(feature = "test-util")]
    pub async fn hold_turn_ends(&self, run: FlowRunId) -> tokio::sync::OwnedMutexGuard<()> {
        self.queues.hold_of(run).lock_owned().await
    }

    /// The start this daemon was asked for the attempt, as it was asked.
    #[cfg(feature = "test-util")]
    pub fn last_start(&self, run: FlowRunId, step: &str, attempt: u32) -> Option<StepStart> {
        self.kept_start(run, step, attempt)
    }

    /// How many runs have a report queue now.
    #[cfg(feature = "test-util")]
    pub fn report_queues(&self) -> usize {
        self.queues.queues()
    }

    /// How many attempts' starts and current turns it keeps of `run`.
    #[cfg(feature = "test-util")]
    pub fn kept_of(&self, run: FlowRunId) -> (usize, usize) {
        let starts = self
            .starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .filter(|key| key.0 == run)
            .count();
        let current = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .filter(|key| key.0 == run)
            .count();
        (starts, current)
    }

    /// Puts `item` on `run`'s queue, starting its worker when it is new.
    /// Never waits.
    pub(crate) fn push(&self, run: FlowRunId, item: QueueItem) {
        let Some(receiver) = self.queues.push(run, item) else {
            return;
        };
        if let Some(me) = self.me.upgrade() {
            self.parts.tasks.spawn(me.work(run, receiver));
        }
    }

    /// The worker of `run`'s queue: each item in order, then gone once the
    /// queue is empty.
    async fn work(self: Arc<Self>, run: FlowRunId, mut receiver: UnboundedReceiver<QueueItem>) {
        while let Some(item) = self.queues.next_or_close(run, &mut receiver) {
            let hold = self.queues.hold_of(run);
            let _held = hold.lock().await;
            self.handle(run, item).await;
        }
    }

    /// One item of a run's queue, judged with no lock held, then reported.
    async fn handle(&self, run: FlowRunId, item: QueueItem) {
        match item {
            QueueItem::Report {
                step,
                attempt,
                event,
            } => self.report(run, &step, attempt, event).await,
            QueueItem::TurnBegan { step, message } => {
                self.turn_began(run, &step, message).await;
            }
            QueueItem::TurnEnded {
                step,
                agent,
                message,
                dead,
            } => self.turn_ended(run, &step, (agent, message, dead)).await,
            QueueItem::Closed { step, agent } => self.agent_closed(run, &step, agent).await,
            QueueItem::Finish { step, attempt } => self.finish(run, &step, attempt).await,
            QueueItem::Merge { step, attempt } => self.merge_work(run, &step, attempt).await,
            QueueItem::Publish {
                step,
                attempt,
                decision,
            } => self.publish_work(run, &step, attempt, decision).await,
            QueueItem::Started {
                step,
                intent,
                agent,
                message,
            } => {
                if let Some(attempt) = self.attempt_of(run, &step, message).await {
                    let event = StepEvent::Working {
                        intent_id: intent,
                        agent_id: Some(agent),
                    };
                    self.report(run, &step, attempt, event).await;
                }
            }
            QueueItem::StartFailed {
                step,
                message,
                sentence,
            } => {
                if let Some(attempt) = self.attempt_of(run, &step, message).await {
                    let exit = StepExit::Error {
                        name: "StartRefused".to_owned(),
                        message: Some(sentence),
                    };
                    self.report(run, &step, attempt, StepEvent::Exited(exit))
                        .await;
                }
            }
        }
    }

    /// The attempt of `step` whose turn message is `message`, among the
    /// run's stored attempts; none for a message of no attempt of it.
    async fn attempt_of(&self, run: FlowRunId, step: &str, message: MessageId) -> Option<u32> {
        let stored = match self.parts.store.stored_run(run).await {
            Ok(stored) => stored?,
            Err(e) => {
                tracing::warn!(run_id = %run, class = e.class(), "a step's news could not be matched to its attempt");
                return None;
            }
        };
        stored
            .steps
            .iter()
            .filter(|row| row.step_id == step)
            .map(|row| row.attempt)
            .find(|attempt| turn_message_id(run, step, *attempt) == message)
    }

    /// Reports `event` of the attempt; logged by its code when it fails.
    async fn report(&self, run: FlowRunId, step: &str, attempt: u32, event: StepEvent) {
        let Some(exits) = self.exits.get() else {
            tracing::warn!(run_id = %run, code = "runner_not_connected", "a step's report was dropped");
            return;
        };
        if let Err(e) = exits.report(run, step, attempt, event).await {
            tracing::warn!(run_id = %run, attempt, code = e.code(), "a step's report could not be applied");
        }
    }

    /// The lock of `run`'s `step`.
    fn step_lock(&self, run: FlowRunId, step: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        locks.retain(|key, lock| (key.0 == run && key.1 == step) || Arc::strong_count(lock) > 1);
        Arc::clone(locks.entry((run, step.to_owned())).or_default())
    }

    /// The start kept for the attempt, when this daemon was asked it.
    pub(crate) fn kept_start(&self, run: FlowRunId, step: &str, attempt: u32) -> Option<StepStart> {
        self.starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(run, step.to_owned(), attempt))
            .cloned()
    }

    /// An agent step's attempt starts, under the step's lock: the run's branch
    /// read from its integration copies, which must hold no nested repository;
    /// its step intent made when there is none; then sent, or its agent given
    /// the attempt's turn.
    async fn start_agent(&self, start: StepStart) -> Result<(), Refused> {
        let lock = self.step_lock(start.run_id, &start.step.id);
        let _held = lock.lock().await;
        let step = start.step.id.clone();
        let StepConfig::Agent(def) = &start.step.config else {
            return refused(RUNS_NOTHING);
        };
        let Some(program) = Program::for_adapter(&def.agent.adapter) else {
            return refused(format!(
                "Helmsmith has no program for {}.",
                def.agent.adapter
            ));
        };
        self.starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((start.run_id, step.clone(), start.attempt), start.clone());
        let copies = self
            .parts
            .store
            .live_copies(UnitKey::Intent(start.intent_id))
            .await
            .unwrap_or_default();
        let Some(branch) = copies.first().map(|copy| copy.branch.clone()) else {
            return refused(format!(
                "{step} found no working copy of this run to start from."
            ));
        };
        for copy in &copies {
            if self.holds_gitlinks(copy).await {
                return refused(format!(
                    "{step} cannot run here: {} holds a nested repository, so its work could not be merged.",
                    copy.name
                ));
            }
        }
        let intents = &self.parts.intents;
        let intent = match intents
            .step_intent(start.intent_id, start.run_id, &step)
            .await
        {
            Ok(Some(intent)) => intent,
            Ok(None) => intents
                .make_step_intent(NewStepIntent {
                    parent: start.intent_id,
                    run_id: start.run_id,
                    step_id: step.clone(),
                    role: def.agent.role.clone(),
                    program: agent_program(program),
                    base_branch: branch,
                })
                .await
                .or_else(|e| refused(e.to_string()))?,
            Err(e) => return refused(e.to_string()),
        };
        self.push(
            start.run_id,
            QueueItem::Report {
                step: step.clone(),
                attempt: start.attempt,
                event: StepEvent::Working {
                    intent_id: intent.id,
                    agent_id: None,
                },
            },
        );
        self.send(&start, &def.agent.role, intent).await
    }

    /// Whether `copy`, a run's integration copy, holds a nested repository:
    /// read under the guard from its row; a copy that cannot be read so is
    /// taken as holding one.
    async fn holds_gitlinks(&self, copy: &CopyRow) -> bool {
        let Some(work_tree) = copy.path.clone() else {
            return true;
        };
        let repository = match self.parts.store.get_repo(copy.repo_id).await {
            Ok(repo) => repo.map(|repo| repo.path),
            Err(_) => None,
        };
        let record = CopyRecord {
            repository,
            entry: copy.git_entry.clone(),
            work_tree,
        };
        match git::has_gitlinks(&record).await {
            Ok(holds) => holds,
            Err(e) => {
                let logged = ServiceError::Git(e).logged().into_owned();
                tracing::warn!(working_copy = %copy.id, "a run's working copy could not be read for nested repositories: {logged}");
                true
            }
        }
    }

    /// The attempt's step intent sent (a `Complete` one, or one whose agent is
    /// closed, through the queue), or its open agent given the attempt's turn
    /// once, under its message id. A start the intents service refused it has
    /// told the run of already, through the seam.
    async fn send(&self, start: &StepStart, role: &str, intent: Intent) -> Result<(), Refused> {
        let step = start.step.id.as_str();
        let agents = &self.parts.agents;
        let open_agent = match intent.agent_id {
            Some(agent) => match self.parts.store.get_agent(agent).await {
                Ok(Some(read)) if read.closed_at.is_none() => Some(read.id),
                _ => None,
            },
            None => None,
        };
        let sent_now = match (intent.state, open_agent) {
            (IntentState::Queued, _) => return Ok(()),
            (IntentState::Sent, Some(agent)) => {
                let text = with_guidance(
                    turn_text(&start.reason, role, &start.input, false),
                    &start.guidance,
                );
                let message = turn_message_id(start.run_id, step, start.attempt);
                // A turn still running is the earlier attempt's, whose stop was
                // owed: stopped first, its end kept, so this one starts.
                if agents.turn_in_flight(agent) {
                    if let Err(e) = agents.stop_turn(agent).await {
                        return refused(e.to_string());
                    }
                }
                return match agents.send_message_once(agent, text, message, None).await {
                    Ok(Sent::Started(_) | Sent::AlreadySent(_)) => {
                        self.push(
                            start.run_id,
                            QueueItem::Report {
                                step: step.to_owned(),
                                attempt: start.attempt,
                                event: StepEvent::Working {
                                    intent_id: intent.id,
                                    agent_id: Some(agent),
                                },
                            },
                        );
                        Ok(())
                    }
                    Err(ServiceError::MessageIdTaken) => refused(format!(
                        "{step}'s first turn could not be sent: its message id is taken."
                    )),
                    Err(e) => refused(e.to_string()),
                };
            }
            (IntentState::Complete | IntentState::Sent, _) => {
                self.parts.intents.send_step(intent.id).await
            }
            _ => return refused(RUNS_NOTHING),
        };
        match sent_now {
            Ok(_) => Ok(()),
            Err(e) => {
                // A failed start is recorded on the intent and told through the
                // seam; anything else is this start's refusal.
                // Its record changed now: an earlier attempt's error is not this
                // one's.
                let told = self.parts.intents.get(intent.id).await.is_ok_and(|read| {
                    read.state == IntentState::Complete
                        && read.last_start_error.is_some()
                        && read.updated_at > intent.updated_at
                });
                if told {
                    Ok(())
                } else {
                    refused(e.to_string())
                }
            }
        }
    }
}

fn refused<T>(message: impl Into<String>) -> Result<T, Refused> {
    Err(Refused {
        message: message.into(),
    })
}

#[async_trait]
impl StepRunner for FlowStepRunner {
    fn runs(&self, step: &TaskStep) -> Result<(), NotBuilt> {
        match step.kind() {
            StepKind::Agent => Ok(()),
            StepKind::Publish if Self::publishes(&step.config) => Ok(()),
            StepKind::Publish => Err(NotBuilt {
                message: PUBLISH_ACTION_NOT_BUILT,
            }),
            StepKind::Tool
            | StepKind::Script
            | StepKind::Transform
            | StepKind::Gate
            | StepKind::Subflow
            | StepKind::Trigger => Err(NotBuilt {
                message: RUNS_NOTHING,
            }),
        }
    }

    async fn start(&self, start: StepStart) -> Result<(), Refused> {
        match start.step.kind() {
            StepKind::Agent => self.start_agent(start).await,
            StepKind::Publish if Self::publishes(&start.step.config) => {
                self.push(
                    start.run_id,
                    QueueItem::Publish {
                        step: start.step.id.clone(),
                        attempt: start.attempt,
                        decision: None,
                    },
                );
                Ok(())
            }
            _ => refused(RUNS_NOTHING),
        }
    }

    async fn stop(&self, run: FlowRunId, step: &str, _attempt: u32) {
        self.stop_step(run, step).await;
    }

    fn forget(&self, run: FlowRunId) {
        self.starts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| key.0 != run);
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| key.0 != run);
        self.locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, lock| key.0 != run || Arc::strong_count(lock) > 1);
    }

    async fn status(&self, run: FlowRunId, step: &str, attempt: u32) -> AttemptStatus {
        match self.publish_status(run, step, attempt).await {
            Some(status) => status,
            None => self.agent_status(run, step, attempt).await,
        }
    }

    async fn act(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
        action: StepAction,
    ) -> Result<(), Refused> {
        match action {
            StepAction::Done => self.step_done(run, step, attempt).await,
            StepAction::MergeWork => {
                self.push(
                    run,
                    QueueItem::Merge {
                        step: step.to_owned(),
                        attempt,
                    },
                );
                Ok(())
            }
            StepAction::Merge(how) => self.person_merges(run, step, attempt, how).await,
            StepAction::Decide(decision) => {
                self.push(
                    run,
                    QueueItem::Publish {
                        step: step.to_owned(),
                        attempt,
                        decision: Some(decision),
                    },
                );
                Ok(())
            }
            StepAction::Again => refused(RUNS_NOTHING),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_turn_message_id_is_stable_and_apart_by_attempt() {
        let run = FlowRunId::new();
        let first = turn_message_id(run, "a", 1);
        assert_eq!(first, turn_message_id(run, "a", 1));
        assert_ne!(first, turn_message_id(run, "a", 2));
        assert_ne!(first, turn_message_id(run, "b", 1));
        assert_ne!(first, turn_message_id(FlowRunId::new(), "a", 1));
        assert_eq!(first.0.get_version_num(), 8);
        assert_eq!(first.0.get_variant(), uuid::Variant::RFC4122);
    }
}
