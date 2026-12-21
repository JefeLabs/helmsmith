//! What this build cannot run yet, before a run starts: the steps its
//! runner does not run (agent and publish steps, each with its sentence).

use helmsmith_flow_spec::{FlowDef, StepKind};
use helmsmith_protocol::flow::FlowNotRun;

use super::StepRunner;

/// The id of every line this build adds.
pub const NOT_BUILT_ID: &str = "not-built-yet";

/// The lines of what neither the engine nor `runner` runs, in the flow's
/// order: an agent or publish step the runner refuses (with its
/// sentence).
pub fn not_built(flow: &FlowDef, runner: &dyn StepRunner) -> Vec<FlowNotRun> {
    let mut lines = Vec::new();
    for step in &flow.nodes {
        if matches!(step.kind(), StepKind::Agent | StepKind::Publish) {
            if let Err(refused) = runner.runs(step) {
                lines.push(line(&step.id, refused.message));
            }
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
