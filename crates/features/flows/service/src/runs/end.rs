//! A run's end, after the commit that ends it, outside its lock, on the
//! flows' task scope: a done run closes each step agent whose work is merged
//! into the run's branch (with a line in its chat), removes that agent's
//! clean copies, and resolves its step intents; a stopped run resolves its
//! step intents and keeps every agent; a failed run keeps everything until
//! its intent is resolved. Each failure is logged by its code with the run's
//! id.

use helmsmith_agents_service::CloseAnswer;
use helmsmith_intents_service::IntentService;
use helmsmith_kernel::paths::UnitKey;
use helmsmith_protocol::flow_run::RunState;
use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId};
use helmsmith_protocol::intent::{Intent, IntentState};

use super::FlowRuns;

/// The line a closed step agent's chat ends with.
fn closed_line(branch: &str) -> String {
    format!("Closed when the flow ended: its work is on {branch}.")
}

impl FlowRuns {
    /// After the commit that ended run `id` (of `intent`) as `state`: its
    /// step intents and agents, on the flows' task scope.
    pub(crate) fn after_end(&self, id: FlowRunId, intent: IntentId, state: RunState) {
        self.parts().runner.forget(id);
        if !matches!(state, RunState::Done | RunState::Stopped) {
            return;
        }
        let runs = self.clone();
        self.parts().tasks.spawn(async move {
            let Some(intents) = runs.parts().intents.clone() else {
                return;
            };
            let steps = steps_of(&intents, Some(id), intent).await;
            if state == RunState::Done {
                runs.close_merged(&intents, id, intent, &steps).await;
            }
            resolve_all(&intents, id, &steps).await;
        });
    }

    /// After the run's intent `intent` was resolved: every step intent of its
    /// runs resolved (none of them is live then).
    pub(crate) async fn after_intent_resolved(&self, intent: IntentId) {
        let Some(intents) = self.parts().intents.clone() else {
            return;
        };
        for step in steps_of(&intents, None, intent).await {
            if step.state == IntentState::Resolved {
                continue;
            }
            if let Err(e) = intents.resolve_owned(step.id).await {
                tracing::warn!(intent_id = %intent, code = e.code(), "a step intent could not be resolved");
            }
        }
    }

    /// Each step agent of `steps` closed when its work is in the run's
    /// branch, then its clean copies removed (branches kept).
    async fn close_merged(
        &self,
        intents: &IntentService,
        id: FlowRunId,
        intent: IntentId,
        steps: &[Intent],
    ) {
        let Some(branch) = run_branch(intents, id, intent).await else {
            return;
        };
        let line = closed_line(&branch);
        for step in steps {
            if let Some(agent) = step.agent_id {
                close_one(intents, id, step.id, agent, &branch, &line).await;
            }
        }
    }
}

/// The run's branch, read from its integration copies.
async fn run_branch(intents: &IntentService, id: FlowRunId, intent: IntentId) -> Option<String> {
    match intents.unit_copies(intent).await {
        Ok(copies) => copies
            .into_iter()
            .find(|copy| !copy.removed)
            .map(|copy| copy.branch),
        Err(e) => {
            tracing::warn!(run_id = %id, code = e.code(), "the run's branch could not be read at its end");
            None
        }
    }
}

/// The step intent `step`'s agent closed when its work is in `branch`, then
/// its clean copies removed.
async fn close_one(
    intents: &IntentService,
    id: FlowRunId,
    step: IntentId,
    agent: AgentId,
    branch: &str,
    line: &str,
) {
    let agents = intents.agents();
    match agents.close_if_merged(agent, branch, line).await {
        Ok(CloseAnswer::Closed) => {
            if let Err(e) = agents.remove_clean_unit_copies(UnitKey::Intent(step)).await {
                let (_, code) = e.status_and_code();
                tracing::warn!(run_id = %id, code, "a closed step agent's copies could not be removed");
            }
        }
        Ok(CloseAnswer::Kept) => {}
        Err(e) => {
            let (_, code) = e.status_and_code();
            tracing::warn!(run_id = %id, code, "a step agent could not be closed at its run's end");
        }
    }
}

/// The step intents of `intent`'s runs: of run `run` alone, when given.
async fn steps_of(
    intents: &IntentService,
    run: Option<FlowRunId>,
    intent: IntentId,
) -> Vec<Intent> {
    match intents.step_intents(intent).await {
        Ok(steps) => steps
            .into_iter()
            .filter(|step| {
                step.flow_step_origin()
                    .is_some_and(|origin| run.is_none_or(|run| origin.run_id == run))
            })
            .collect(),
        Err(e) => {
            tracing::warn!(intent_id = %intent, code = e.code(), "the step intents could not be read");
            Vec::new()
        }
    }
}

/// Each of `steps` resolved.
async fn resolve_all(intents: &IntentService, id: FlowRunId, steps: &[Intent]) {
    for step in steps {
        if let Err(e) = intents.resolve_owned(step.id).await {
            tracing::warn!(run_id = %id, code = e.code(), "a step intent could not be resolved at its run's end");
        }
    }
}
