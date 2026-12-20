//! What this build cannot run yet, before a run starts: the steps its
//! runner does not run (agent and publish steps, each with its sentence),
//! and approvals, which the engine itself does not run yet.

use helmsmith_flow_spec::{FlowDef, StepKind};
use helmsmith_protocol::flow::FlowNotRun;

use super::{StepRunner, APPROVAL_NOT_BUILT};

/// The id of every line this build adds.
pub const NOT_BUILT_ID: &str = "not-built-yet";

/// The lines of what neither the engine nor `runner` runs, in the flow's
/// order: an agent or publish step the runner refuses (with its
/// sentence), then a step with the `approval` tag.
pub fn not_built(flow: &FlowDef, runner: &dyn StepRunner) -> Vec<FlowNotRun> {
    let mut lines = Vec::new();
    for step in &flow.nodes {
        if matches!(step.kind(), StepKind::Agent | StepKind::Publish) {
            if let Err(refused) = runner.runs(step) {
                lines.push(line(&step.id, refused.message));
            }
        }
        if step.tags.as_ref().is_some_and(|t| t.approval.is_some()) {
            lines.push(line(&step.id, APPROVAL_NOT_BUILT));
        }
    }
    lines
}

fn line(step: &str, message: &str) -> FlowNotRun {
    FlowNotRun {
        id: NOT_BUILT_ID.to_owned(),
        step: Some(step.to_owned()),
        message: message.to_owned(),
    }
}
