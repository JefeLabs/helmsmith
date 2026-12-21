//! A run's start on an intent: every check that makes nothing first, in
//! order; then the intent's integration copies; then, in one transaction,
//! the intent `Sent` and the run's first rows. And the guard a resolve asks.

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use helmsmith_flow_spec::check::check_flow;
use helmsmith_intents_service::rows::intents::save_intent_with_version_in;
use helmsmith_intents_service::{GuardRefusal, ResolveGuard};
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_protocol::flow::FlowProblem;
use helmsmith_protocol::flow_run::{FlowRun, StartFlowRunRequest};
use helmsmith_protocol::ids::{FlowRunId, IntentId};
use helmsmith_protocol::intent::{Intent, Item, ItemStatus};
use serde_json::{json, Value};

use super::{FlowRunError, FlowRuns};
use crate::engine::{check_numbers, first_run, not_built, state_json, Event, NewRun};
use crate::rows::runs::{save_run_in, FlowRunRows, RunWrite, StepRow};
use crate::FlowId;

/// Why a resolve waits for a live run.
pub const FLOW_RUNNING: &str = "This intent's flow is still running. Stop the run first.";

/// `$.input` (design's 5.6.2): the intent, with its accepted items as text,
/// and one `{ name, branch, base }` per integration copy in the set's
/// order (each copy's folder name, branch and base).
pub(crate) fn run_input(intent: &Intent, copies: &[(&str, &str, &str)]) -> Value {
    let accepted = |items: &[Item]| -> Vec<String> {
        items
            .iter()
            .filter(|i| i.status == ItemStatus::Accepted)
            .map(|i| i.text.clone())
            .collect()
    };
    let c = &intent.content;
    let kind = serde_json::to_value(c.kind).unwrap_or(Value::Null);
    let repositories: Vec<Value> = copies
        .iter()
        .map(|(name, branch, base)| json!({"name": name, "branch": branch, "base": base}))
        .collect();
    json!({
        "intent": {
            "id": intent.id.to_string(),
            "title": c.title,
            "kind": kind,
            "current_behavior": c.current_behavior,
            "criteria": accepted(&c.criteria),
            "stories": accepted(&c.stories),
            "preconditions": accepted(&c.preconditions),
        },
        "repositories": repositories,
    })
}

/// The guard a resolve asks: refused while the intent's run is live; after
/// a resolve, the step intents of its runs resolved.
struct RunGuard {
    store: Store,
    runs: Weak<super::Inner>,
}

#[async_trait]
impl ResolveGuard for RunGuard {
    async fn may_resolve(&self, intent: &Intent) -> Result<(), GuardRefusal> {
        match self.store.live_run_of_intent(intent.id).await {
            Ok(Some(_)) => Err(GuardRefusal::Live(FLOW_RUNNING.to_owned())),
            Ok(None) => Ok(()),
            Err(e) => Err(GuardRefusal::Store(e)),
        }
    }

    async fn after_resolve(&self, intent: &Intent) {
        if let Some(inner) = self.runs.upgrade() {
            FlowRuns { inner }.after_intent_resolved(intent.id).await;
        }
    }
}

impl FlowRuns {
    /// Starts `request`'s flow on `intent`. In order: the intent (404, its
    /// state), the goal, the flow (404, `flow_changed`, `invalid_flow`,
    /// `flow_not_runnable` with every line: the flow-spec table's, then this
    /// build's, then the numbers'), the intent's dependencies, its
    /// repositories' source control, the sandbox default, its base branch;
    /// then its integration copies; then the intent `Sent` and the run's
    /// first rows in one transaction, and the run's first arrivals.
    ///
    /// # Errors
    ///
    /// The start's refusals, in that order; `Unavailable` without the flows
    /// or the intents; `Store` when the transaction fails (the copies stay
    /// for the next start).
    pub async fn start(
        &self,
        intent: IntentId,
        request: StartFlowRunRequest,
    ) -> Result<FlowRun, FlowRunError> {
        let parts = self.parts();
        let (Some(flows), Some(intents)) = (&parts.flows, &parts.intents) else {
            return Err(FlowRunError::Unavailable);
        };
        let start = intents.flow_start(intent).await?;
        if request.goal_id.is_some() {
            return Err(FlowRunError::GoalNotSupported);
        }
        let id = FlowId::parse(&request.flow_id)?;
        let record = flows.for_run(&id, request.revision.as_deref()).await?;
        if let Some(problem) = record.problem.clone() {
            return Err(FlowRunError::InvalidFlow(problem));
        }
        let checked = check_flow(&record.flow, "flow").map_err(|e| {
            FlowRunError::InvalidFlow(FlowProblem {
                path: e.path,
                message: e.message,
            })
        })?;
        let mut lines = record.not_run.clone();
        lines.extend(not_built(checked.flow(), parts.runner.as_ref()));
        lines.extend(check_numbers(checked.flow()));
        if !lines.is_empty() {
            return Err(FlowRunError::NotRunnable(lines));
        }
        start.check_set().await?;
        let made = start.make_unit().await?;
        let run_id = FlowRunId::new();
        let now = parts.clock.now();
        let new = NewRun {
            intent_id: intent,
            goal_id: None,
            flow_id: request.flow_id,
            revision: record.revision,
            flow: checked,
            input: run_input(
                start.intent(),
                &made
                    .copies
                    .iter()
                    .map(|c| (c.name.as_str(), c.branch.as_str(), c.base.as_str()))
                    .collect::<Vec<_>>(),
            ),
            trigger_output: start.first_message().await?,
        };
        let run = first_run(run_id, &new, now);
        let (sent, version) = start.sent(run_id, now);
        {
            let lock = self.lock_of(run_id);
            let _held = lock.lock().await;
            let steps: Vec<StepRow> = run.steps.clone();
            let state = state_json(&run.state, &run.book);
            let mut tx = parts.store.begin_write().await?;
            save_intent_with_version_in(&mut tx, &sent, &version).await?;
            save_run_in(
                &mut tx,
                RunWrite {
                    run: &run.row,
                    steps: &steps,
                    state_json: &state,
                },
            )
            .await?;
            tx.commit().await.map_err(StoreError::from)?;
            // A run its trigger's routes end at once has no later event.
            if run.ended() {
                self.publish(&run).await;
            }
        }
        start.finish(&sent);
        self.apply_event(run_id, Event::Ready).await?;
        self.get(run_id, false).await
    }

    /// The guard the intents service asks before a resolve.
    pub fn resolve_guard(&self) -> Arc<dyn ResolveGuard> {
        Arc::new(RunGuard {
            store: self.parts().store.clone(),
            runs: Arc::downgrade(&self.inner),
        })
    }
}
