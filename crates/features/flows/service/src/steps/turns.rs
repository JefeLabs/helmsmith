//! A step's end: the turns of its agent, told by the agents' watch and
//! judged by the run's queue worker; what a restart finds (`status` and the
//! finisher); the daemon's stop of a step; and Step done.
//!
//! A turn's end is applied to an attempt only when it is the attempt's
//! current turn: its own turn message at first, the person's turn once that
//! turn resumed it from a question, and after a restart the agent's newest
//! user message after the attempt's own. A turn the runner stopped itself
//! is never reported: the runner already ended its attempt.

use std::borrow::Cow;
use std::sync::{Arc, PoisonError, Weak};

use async_trait::async_trait;
use helmsmith_agents_service::rows::agents::AgentRows;
use helmsmith_agents_service::rows::messages::MessageRows;
use helmsmith_agents_service::{TurnOver, TurnWatch};
use helmsmith_flow_spec::{NodeOutputContract, TaskStep};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_protocol::agent::{Agent, AgentState, Role};
use helmsmith_protocol::flow_run::{NeedsYouReason, StepState};
use helmsmith_protocol::ids::{AgentId, FlowRunId, MessageId};
use helmsmith_protocol::intent::IntentState;

use super::needs_you::needs_you_line;
use super::queue::QueueItem;
use super::{refused, turn_message_id, FlowStepRunner};
use crate::engine::{AttemptStatus, Refused, Run, StepEvent, StepExit};
use crate::rows::runs::{FlowRunRows, StepRow};

/// The most characters of a text output kept.
const TEXT_MAX: usize = 256_000;
/// The most bytes of a JSON output.
const JSON_MAX: usize = 1_048_576;

/// `text` kept to 256,000 characters, with flow-spec's marker naming the
/// characters left out.
pub(crate) fn capped_text(text: &str) -> Cow<'_, str> {
    match text.char_indices().nth(TEXT_MAX) {
        None => Cow::Borrowed(text),
        Some((at, _)) => {
            let left = text[at..].chars().count();
            Cow::Owned(format!("{}…[truncated {left} chars]", &text[..at]))
        }
    }
}

/// The error of a step agent that stopped, or was closed, before its part
/// was done.
fn agent_stopped(step: &str, closed: bool) -> StepEvent {
    let message = if closed {
        format!("{step}'s agent was closed before its part was done.")
    } else {
        format!("{step}'s agent stopped before its part was done.")
    };
    StepEvent::Exited(StepExit::Error {
        name: "AgentStopped".to_owned(),
        message: Some(message),
    })
}

/// The watch of every agent's turns, as flows fill it: each news put on its
/// run's queue, nothing judged and no lock taken.
pub(crate) struct Watch(pub(crate) Weak<FlowStepRunner>);

#[async_trait]
impl TurnWatch for Watch {
    async fn began(&self, agent: &Agent, message: MessageId) {
        if let Some((runner, run, step)) = self.step_of(agent).await {
            runner.push(run, QueueItem::TurnBegan { step, message });
        }
    }

    async fn ended(&self, agent: &Agent, message: MessageId, over: TurnOver) {
        // A turn the runner stopped itself ended its attempt already.
        if over == TurnOver::Stopped {
            return;
        }
        if let Some((runner, run, step)) = self.step_of(agent).await {
            runner.push(
                run,
                QueueItem::TurnEnded {
                    step,
                    agent: agent.id,
                    message,
                    dead: over == TurnOver::Dead,
                },
            );
        }
    }

    async fn closed(&self, agent: &Agent) {
        if let Some((runner, run, step)) = self.step_of(agent).await {
            runner.push(
                run,
                QueueItem::Closed {
                    step,
                    agent: agent.id,
                },
            );
        }
    }
}

impl Watch {
    /// The runner, and the run and step of `agent`'s step intent; none for an
    /// agent of no flow step.
    async fn step_of(&self, agent: &Agent) -> Option<(Arc<FlowStepRunner>, FlowRunId, String)> {
        let intent_id = agent.intent_id?;
        let runner = self.0.upgrade()?;
        let intent = match runner.parts.store.get_intent(intent_id).await {
            Ok(intent) => intent?,
            Err(e) => {
                tracing::warn!(agent_id = %agent.id, class = e.class(), "an agent's step could not be read");
                return None;
            }
        };
        let origin = intent.flow_step_origin()?;
        Some((runner, origin.run_id, origin.node_id.clone()))
    }
}

/// What the worker judges of a run's live attempt.
pub(super) struct Live {
    pub(super) run: Run,
    pub(super) row: StepRow,
}

impl FlowStepRunner {
    /// The watch the agents tell of every turn and close.
    pub fn turn_watch(self: &Arc<Self>) -> Arc<dyn TurnWatch> {
        Arc::new(Watch(Arc::downgrade(self)))
    }

    /// The run as stored, rebuilt; none when it cannot be read.
    pub(crate) async fn read_run(&self, run: FlowRunId) -> Option<Run> {
        let stored = match self.parts.store.stored_run(run).await {
            Ok(stored) => stored?,
            Err(e) => {
                tracing::warn!(run_id = %run, class = e.class(), "a run could not be read for its step");
                return None;
            }
        };
        Run::rebuild(stored, self).ok()
    }

    /// The step's live attempt: the run live, its last attempt running or
    /// waiting on the person.
    pub(super) async fn live(&self, run: FlowRunId, step: &str) -> Option<Live> {
        let read = self.read_run(run).await?;
        let row = read
            .last_attempt(step)
            .filter(|r| read.is_live_attempt(step, r.attempt))
            .cloned()?;
        Some(Live { run: read, row })
    }

    /// The attempt's current turn message: the one a person's turn that
    /// resumed it began, kept in memory; else its own turn message.
    fn current_turn(&self, run: FlowRunId, step: &str, attempt: u32) -> MessageId {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(run, step.to_owned(), attempt))
            .copied()
            .unwrap_or_else(|| turn_message_id(run, step, attempt))
    }

    fn set_current_turn(&self, run: FlowRunId, step: &str, attempt: u32, message: MessageId) {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((run, step.to_owned(), attempt), message);
    }

    /// A turn of the step's agent began: the attempt's own turn arms its time
    /// limit; a person's turn while the attempt waits on its agent's
    /// question resumes it, and becomes its current turn.
    pub(crate) async fn turn_began(&self, run: FlowRunId, step: &str, message: MessageId) {
        let lock = self.step_lock(run, step);
        let judged = {
            let _held = lock.lock().await;
            let Some(live) = self.live(run, step).await else {
                return;
            };
            let attempt = live.row.attempt;
            let held_on_agent = live
                .row
                .needs_you
                .as_ref()
                .is_some_and(|n| n.reason == NeedsYouReason::Agent);
            if live.row.state == StepState::NeedsYou && held_on_agent {
                self.set_current_turn(run, step, attempt, message);
                Some((attempt, StepEvent::Resumed))
            } else if live.row.state == StepState::Running
                && message == turn_message_id(run, step, attempt)
            {
                Some((attempt, StepEvent::TurnBegan))
            } else {
                None
            }
        };
        if let Some((attempt, event)) = judged {
            self.report(run, step, attempt, event).await;
        }
    }

    /// A turn of the step's agent ended (`dead` when it died): judged when it
    /// is the live attempt's current turn and the attempt waits on it.
    pub(crate) async fn turn_ended(
        &self,
        run: FlowRunId,
        step: &str,
        (agent, message, dead): (AgentId, MessageId, bool),
    ) {
        let lock = self.step_lock(run, step);
        let judged = {
            let _held = lock.lock().await;
            let Some(live) = self.live(run, step).await else {
                return;
            };
            if live.row.agent_id.is_some_and(|a| a != agent) {
                return;
            }
            // A turn that ends while the attempt waits on a merge conflict (the
            // merge the person asked of the agent, or the person's own message)
            // began after the hold: the merge is tried again.
            if held_on_conflict(&live.row) {
                if dead {
                    return;
                }
                let reply = self.reply_of(agent).await;
                let event = self.merge_turn_ended(run, step, &reply).await;
                (live.row.attempt, event)
            } else {
                if !waits_on_its_agent(&live.row)
                    || message != self.current_turn(run, step, live.row.attempt)
                {
                    return;
                }
                let event = if dead {
                    agent_stopped(step, false)
                } else {
                    self.judge_done(&live, agent, true).await
                };
                (live.row.attempt, event)
            }
        };
        self.report(run, step, judged.0, judged.1).await;
    }

    /// The agent's last reply, empty when it has none or it cannot be read.
    async fn reply_of(&self, agent: AgentId) -> String {
        self.parts
            .store
            .last_reply(agent)
            .await
            .ok()
            .flatten()
            .map(|m| m.text)
            .unwrap_or_default()
    }

    /// The step's agent was closed while its attempt waited on it.
    pub(crate) async fn agent_closed(&self, run: FlowRunId, step: &str, agent: AgentId) {
        let lock = self.step_lock(run, step);
        let attempt = {
            let _held = lock.lock().await;
            let Some(live) = self.live(run, step).await else {
                return;
            };
            if live.row.agent_id != Some(agent) || !waits_on_its_agent(&live.row) {
                return;
            }
            live.row.attempt
        };
        self.report(run, step, attempt, agent_stopped(step, true))
            .await;
    }

    /// The end of a `Done` turn: its agent's last reply, masked as all agent
    /// text is. With `asks`, a last line that begins `NEEDS YOU:` waits on the
    /// person; else the reply is the step's output by its contract.
    async fn judge_done(&self, live: &Live, agent: AgentId, asks: bool) -> StepEvent {
        let step = live.row.step_id.as_str();
        let reply = match self.parts.store.last_reply(agent).await {
            Ok(reply) => reply.map(|m| m.text).unwrap_or_default(),
            Err(e) => {
                tracing::warn!(run_id = %live.run.row.id, attempt = live.row.attempt, class = e.class(), "a step agent's reply could not be read");
                return agent_stopped(step, false);
            }
        };
        if asks {
            if let Some(question) = needs_you_line(&reply) {
                return StepEvent::NeedsYou {
                    reason: NeedsYouReason::Agent,
                    message: asked_as(step, question),
                };
            }
        }
        output_event(live.run.node(step), step, &reply)
    }

    /// Where an agent step's attempt is, from the store, at a restart.
    pub(crate) async fn agent_status(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
    ) -> AttemptStatus {
        let Some(read) = self.read_run(run).await else {
            return AttemptStatus::Running;
        };
        let Some(row) = read.row_of(step, attempt).cloned() else {
            return AttemptStatus::Running;
        };
        // A merge owed when the daemon stopped: made again (a merge made
        // already is found in the run's branch, so it is made once).
        if row.state == StepState::Running
            && (row.output_text.is_some() || row.output_json.is_some())
        {
            self.push(
                run,
                QueueItem::Merge {
                    step: step.to_owned(),
                    attempt,
                },
            );
            return AttemptStatus::Running;
        }
        let intent = self
            .parts
            .intents
            .step_intent(read.row.intent_id, run, step)
            .await;
        let intent = match intent {
            Ok(Some(intent)) => intent,
            Ok(None) => return AttemptStatus::NotStarted,
            Err(_) => return AttemptStatus::Running,
        };
        if intent.state == IntentState::Queued {
            return AttemptStatus::Running;
        }
        let Some(agent_id) = intent
            .agent_id
            .filter(|_| intent.state == IntentState::Sent)
        else {
            return AttemptStatus::NotStarted;
        };
        let agent = match self.parts.store.get_agent(agent_id).await {
            Ok(Some(agent)) => agent,
            _ => return AttemptStatus::Running,
        };
        if let Some(held) = &row.needs_you {
            if !matches!(agent.state, AgentState::Working | AgentState::Quiet) {
                self.push(
                    run,
                    QueueItem::Finish {
                        step: step.to_owned(),
                        attempt,
                    },
                );
            }
            return AttemptStatus::NeedsYou {
                reason: held.reason,
                message: held.message.clone(),
            };
        }
        if agent.closed_at.is_some() {
            return match agent_stopped(step, true) {
                StepEvent::Exited(exit) => AttemptStatus::Exited(exit),
                _ => AttemptStatus::Running,
            };
        }
        let own = turn_message_id(run, step, attempt);
        match self.parts.store.message_by_id(own).await {
            Ok(Some(message)) if message.agent_id == agent_id => {}
            Ok(_) => return AttemptStatus::NotStarted,
            Err(_) => return AttemptStatus::Running,
        }
        if !matches!(agent.state, AgentState::Working | AgentState::Quiet) {
            self.push(
                run,
                QueueItem::Finish {
                    step: step.to_owned(),
                    attempt,
                },
            );
        }
        AttemptStatus::Running
    }

    /// The finisher: the attempt's agent's last turn judged from the store,
    /// as the watch's end would judge it, while the attempt still waits on it.
    /// Its agent `Dead` stopped it; `Done` with that turn's end after its
    /// message is judged as a `Done` end; a message whose turn never ran
    /// stopped it too, and is never a success.
    pub(crate) async fn finish(&self, run: FlowRunId, step: &str, attempt: u32) {
        let lock = self.step_lock(run, step);
        let event = {
            let _held = lock.lock().await;
            let Some(live) = self.live(run, step).await else {
                return;
            };
            if live.row.attempt != attempt {
                return;
            }
            let Some(agent_id) = live.row.agent_id else {
                return;
            };
            if held_on_conflict(&live.row) {
                // A turn of the agent after the attempt's own (the merge asked
                // of it, or the person's message) that ended while the daemon
                // was down: the merge is tried again.
                let Some(message) = self.turn_after_own(&live, agent_id).await else {
                    return;
                };
                if !self.ended_done(agent_id, message).await {
                    return;
                }
                let reply = self.reply_of(agent_id).await;
                let event = self.merge_turn_ended(run, step, &reply).await;
                drop(_held);
                self.report(run, step, attempt, event).await;
                return;
            }
            if !waits_on_its_agent(&live.row) {
                return;
            }
            let Ok(Some(agent)) = self.parts.store.get_agent(agent_id).await else {
                return;
            };
            let Some(message) = self.turn_to_judge(&live, agent_id).await else {
                return;
            };
            self.set_current_turn(run, step, attempt, message);
            match agent.state {
                AgentState::Working | AgentState::Quiet => return,
                AgentState::Dead => agent_stopped(step, false),
                _ => match self.parts.store.turn_end_after(agent_id, message).await {
                    Ok(true) if agent.state == AgentState::Done => {
                        self.judge_done(&live, agent_id, true).await
                    }
                    Ok(_) => agent_stopped(step, false),
                    Err(_) => return,
                },
            }
        };
        self.report(run, step, attempt, event).await;
    }

    /// The turn the finisher judges: for an attempt held on its agent's
    /// question, the agent's newest user message after the turn that asked
    /// it (none: nothing to judge; the turn that ended before the hold never
    /// counts again); else the newest user message from the attempt's own on.
    async fn turn_to_judge(&self, live: &Live, agent: AgentId) -> Option<MessageId> {
        let own = turn_message_id(live.run.row.id, &live.row.step_id, live.row.attempt);
        let messages = self
            .parts
            .store
            .list_messages_range(
                agent,
                None,
                None,
                Some(&[Role::User, Role::Assistant]),
                None,
            )
            .await
            .ok()?;
        let users: Vec<usize> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| m.role == Role::User)
            .map(|(at, _)| at)
            .collect();
        let Some(held) = &live.row.needs_you else {
            let from = users.iter().position(|at| messages[*at].id == own)?;
            return users[from..].last().map(|at| messages[*at].id);
        };
        // The turn that asked: the newest whose reply's last line is the
        // question the attempt waits on.
        let step = live.row.step_id.as_str();
        let asked = users.iter().rposition(|at| {
            let reply_end = users
                .iter()
                .find(|next| **next > *at)
                .copied()
                .unwrap_or(messages.len());
            let reply = messages[*at + 1..reply_end]
                .iter()
                .rev()
                .find(|m| m.role == Role::Assistant)
                .map(|m| m.text.as_str())
                .unwrap_or_default();
            needs_you_line(reply).is_some_and(|q| asked_as(step, q) == held.message)
        })?;
        users[asked + 1..].last().map(|at| messages[*at].id)
    }

    /// The agent's newest user message after the attempt's own turn message;
    /// none when there is none.
    async fn turn_after_own(&self, live: &Live, agent: AgentId) -> Option<MessageId> {
        let own = turn_message_id(live.run.row.id, &live.row.step_id, live.row.attempt);
        let users = self
            .parts
            .store
            .list_messages_range(agent, None, None, Some(&[Role::User]), None)
            .await
            .ok()?;
        let from = users.iter().position(|m| m.id == own)?;
        users[from + 1..].last().map(|m| m.id)
    }

    /// Whether the agent is `Done` and the turn of `message` has its end.
    async fn ended_done(&self, agent: AgentId, message: MessageId) -> bool {
        let done = matches!(
            self.parts.store.get_agent(agent).await,
            Ok(Some(read)) if read.state == AgentState::Done
        );
        done && self
            .parts
            .store
            .turn_end_after(agent, message)
            .await
            .unwrap_or(false)
    }

    /// Step done: refused while the agent's turn runs, or before the step
    /// intent has an agent; otherwise the agent's last reply is the step's
    /// output, its `NEEDS YOU:` line and all, through the run's queue.
    pub(crate) async fn step_done(
        &self,
        run: FlowRunId,
        step: &str,
        attempt: u32,
    ) -> Result<(), Refused> {
        let lock = self.step_lock(run, step);
        let _held = lock.lock().await;
        let Some(live) = self.live(run, step).await else {
            return refused(format!("{step} has not started yet."));
        };
        let Some(agent) = self.agent_of(&live).await else {
            return refused(format!("{step} has not started yet."));
        };
        if self.parts.agents.turn_in_flight(agent) {
            return refused(format!(
                "{step}'s agent is still working. Wait for its turn to end, or run the step again."
            ));
        }
        let event = self.judge_done(&live, agent, false).await;
        self.push(
            run,
            QueueItem::Report {
                step: step.to_owned(),
                attempt,
                event,
            },
        );
        Ok(())
    }

    /// The live attempt's agent: its row's, else its step intent's.
    async fn agent_of(&self, live: &Live) -> Option<AgentId> {
        if let Some(agent) = live.row.agent_id {
            return Some(agent);
        }
        let intent = self
            .parts
            .intents
            .step_intent(live.run.row.intent_id, live.run.row.id, &live.row.step_id)
            .await
            .ok()??;
        intent.agent_id
    }

    /// The daemon's stop of an attempt: a step intent waiting in the queue is
    /// taken out of it; a turn of its agent is stopped, and this returns once
    /// that end is kept. Idempotent.
    pub(crate) async fn stop_step(&self, run: FlowRunId, step: &str) {
        let lock = self.step_lock(run, step);
        let _held = lock.lock().await;
        let Some(read) = self.read_run(run).await else {
            return;
        };
        let intent = match self
            .parts
            .intents
            .step_intent(read.row.intent_id, run, step)
            .await
        {
            Ok(Some(intent)) => intent,
            _ => return,
        };
        if intent.state == IntentState::Queued {
            if let Err(e) = self.parts.intents.withdraw_owned(intent.id).await {
                tracing::warn!(run_id = %run, code = e.code(), "a queued step could not be withdrawn");
            }
            return;
        }
        if let Some(agent) = intent.agent_id {
            if let Err(e) = self.parts.agents.stop_turn(agent).await {
                tracing::warn!(run_id = %run, code = e.status_and_code().1, "a step's turn could not be stopped");
            }
        }
    }
}

/// The item's message of a question: the question, or when the line asks
/// nothing, the sentence that sends the person to the chat.
fn asked_as(step: &str, question: String) -> String {
    if question.is_empty() {
        format!("{step}'s agent asks for you in its chat.")
    } else {
        question
    }
}

/// Whether the attempt waits on the person past a merge conflict.
fn held_on_conflict(row: &StepRow) -> bool {
    row.state == StepState::NeedsYou
        && row
            .needs_you
            .as_ref()
            .is_some_and(|n| n.reason == NeedsYouReason::MergeConflict)
}

/// Whether the attempt waits on its agent's turn: running with no output
/// held, or waiting on its agent's question.
fn waits_on_its_agent(row: &StepRow) -> bool {
    let holds = row.output_text.is_some() || row.output_json.is_some();
    match row.state {
        StepState::Running => !holds,
        StepState::NeedsYou => row
            .needs_you
            .as_ref()
            .is_some_and(|n| n.reason == NeedsYouReason::Agent),
        StepState::Waiting | StepState::Done | StepState::Failed | StepState::NotReached => false,
    }
}

/// A reply as the step's output, by its contract: a text output kept to its
/// cap; a JSON output past 1 MB is `OutputTooLarge`; else a success, which
/// the engine checks.
fn output_event(node: Option<&TaskStep>, step: &str, reply: &str) -> StepEvent {
    let json = matches!(
        node.and_then(|n| n.output.as_ref()),
        Some(NodeOutputContract::Json { .. })
    );
    if json && reply.len() > JSON_MAX {
        return StepEvent::Exited(StepExit::Error {
            name: "OutputTooLarge".to_owned(),
            message: Some(format!(
                "{step}'s output is {} bytes; a JSON output may be at most 1 MB.",
                reply.len()
            )),
        });
    }
    let output = if json {
        reply.to_owned()
    } else {
        capped_text(reply).into_owned()
    };
    StepEvent::Exited(StepExit::Success { output })
}

#[cfg(test)]
mod tests {
    use super::capped_text;

    #[test]
    fn a_long_text_is_cut_with_flow_spec_s_marker() {
        let text = "é".repeat(256_001);
        let kept = capped_text(&text);
        assert_eq!(kept, format!("{}…[truncated 1 chars]", "é".repeat(256_000)));
        assert_eq!(capped_text("short"), "short");
        assert_eq!(capped_text(&"x".repeat(256_000)).len(), 256_000);
    }
}
