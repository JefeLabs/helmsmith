//! How a run ends once nothing runs, nothing is ready and no retry waits:
//! `failed` with its failure; `failed` at a `terminal: fail` step that
//! completed, with no output contract applied; else the flow's output
//! contract decides between `done` with its output and `failed`.

use helmsmith_flow_spec::output::parse_flow_output;
use helmsmith_protocol::flow_run::RunState;

use super::run::Run;

/// How the run ends: its state, its failure and its output's JSON.
pub(crate) fn ending(run: &Run) -> (RunState, Option<String>, Option<String>) {
    if let Some(failure) = &run.row.failure {
        return (RunState::Failed, Some(failure.clone()), None);
    }
    if let Some(step) = &run.book.terminal_failed {
        return (
            RunState::Failed,
            Some(format!(
                "The flow ended at {step}, which ends the run as failed."
            )),
            None,
        );
    }
    match parse_flow_output(run.flow.output.as_ref(), &run.state.output) {
        Ok(value) => (RunState::Done, None, serde_json::to_string(&value).ok()),
        Err(sentence) => (
            RunState::Failed,
            Some(format!(
                "The flow's output does not match its contract: {sentence}"
            )),
            None,
        ),
    }
}
