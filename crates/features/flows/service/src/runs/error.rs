//! Every refusal and failure of a flow run's routes, each with its code, its
//! status and its sentence. No sentence holds a step's input or output, a
//! flow's JSON or a path.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use helmsmith_intents_service::IntentError;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::flow::{FlowErrorBody, FlowNotRun, FlowProblem};
use helmsmith_protocol::ids::FlowRunId;

use crate::FlowsError;

/// What a person reads of a run this build cannot read.
pub const RUN_UNREADABLE: &str =
    "This Helmsmith cannot read this run (it may be from a newer one).";

/// Why a flow run request was refused or failed. `Display` is the sentence
/// a person reads.
#[derive(Debug, thiserror::Error)]
pub enum FlowRunError {
    #[error("Flow runs are not available on this runtime.")]
    Unavailable,
    #[error("No flow run {0} is kept here.")]
    RunNotFound(FlowRunId),
    #[error("This run's flow has no step {0}.")]
    StepNotFound(String),
    /// The run or the step is not in a state the request needs: the
    /// sentence says which.
    #[error("{0}")]
    WrongState(String),
    #[error("{}", .0.message)]
    InvalidFlow(FlowProblem),
    #[error("This flow cannot run here: {}", first_reason(.0))]
    NotRunnable(Vec<FlowNotRun>),
    #[error("A flow cannot run under a goal yet.")]
    GoalNotSupported,
    #[error("No decision is waiting on {0}.")]
    NoDecisionPending(String),
    /// The runner turned a step action down: its sentence.
    #[error("{0}")]
    ActionRefused(String),
    #[error("The guidance is at most 4,000 characters in all.")]
    SteeringTooLong,
    #[error("This question takes no guidance.")]
    SteeringNotAsked,
    /// The guidance names a field the approval does not ask for, or leaves
    /// a required one empty: the sentence says which.
    #[error("{0}")]
    InvalidSteering(String),
    #[error("{RUN_UNREADABLE}")]
    RunUnreadable,
    #[error("No working copy {0} is in this run.")]
    InvalidRepository(String),
    #[error("{name}'s branch {branch} has no commits to deliver.")]
    NothingToDeliver { name: String, branch: String },
    #[error("A flow run's agents at once is 1 to 16.")]
    InvalidSettings,
    #[error("{0}")]
    Flows(FlowsError),
    #[error("{0}")]
    Intent(IntentError),
    #[error("internal error")]
    Store(StoreError),
    #[error("internal error")]
    Panicked,
}

fn first_reason(lines: &[FlowNotRun]) -> &str {
    lines.first().map_or("", |line| line.message.as_str())
}

impl From<StoreError> for FlowRunError {
    fn from(e: StoreError) -> Self {
        FlowRunError::Store(e)
    }
}

impl From<FlowsError> for FlowRunError {
    fn from(e: FlowsError) -> Self {
        FlowRunError::Flows(e)
    }
}

impl From<IntentError> for FlowRunError {
    fn from(e: IntentError) -> Self {
        FlowRunError::Intent(e)
    }
}

impl FlowRunError {
    /// The code on the wire.
    pub fn code(&self) -> &str {
        match self {
            FlowRunError::Unavailable => "flow_runs_unavailable",
            FlowRunError::RunNotFound(_) => "flow_run_not_found",
            FlowRunError::StepNotFound(_) => "step_not_found",
            FlowRunError::WrongState(_) => "wrong_state",
            FlowRunError::InvalidFlow(_) => "invalid_flow",
            FlowRunError::NotRunnable(_) => "flow_not_runnable",
            FlowRunError::GoalNotSupported => "goal_not_supported",
            FlowRunError::NoDecisionPending(_) => "no_decision_pending",
            FlowRunError::ActionRefused(_) => "action_refused",
            FlowRunError::SteeringTooLong => "steering_too_long",
            FlowRunError::InvalidSteering(_) => "invalid_steering",
            FlowRunError::SteeringNotAsked => "steering_not_asked",
            FlowRunError::RunUnreadable => "run_unreadable",
            FlowRunError::InvalidRepository(_) => "invalid_repository",
            FlowRunError::NothingToDeliver { .. } => "nothing_to_deliver",
            FlowRunError::InvalidSettings => "invalid_flow_run_settings",
            FlowRunError::Flows(e) => e.code(),
            FlowRunError::Intent(e) => e.status_and_code().1,
            FlowRunError::Store(_) | FlowRunError::Panicked => "internal",
        }
    }

    /// The HTTP status it answers with.
    pub fn status(&self) -> StatusCode {
        match self {
            FlowRunError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            FlowRunError::RunNotFound(_) | FlowRunError::StepNotFound(_) => StatusCode::NOT_FOUND,
            FlowRunError::WrongState(_)
            | FlowRunError::InvalidFlow(_)
            | FlowRunError::NotRunnable(_)
            | FlowRunError::GoalNotSupported
            | FlowRunError::NoDecisionPending(_)
            | FlowRunError::ActionRefused(_)
            | FlowRunError::RunUnreadable
            | FlowRunError::NothingToDeliver { .. } => StatusCode::CONFLICT,
            FlowRunError::SteeringTooLong
            | FlowRunError::InvalidSteering(_)
            | FlowRunError::SteeringNotAsked
            | FlowRunError::InvalidRepository(_)
            | FlowRunError::InvalidSettings => StatusCode::BAD_REQUEST,
            FlowRunError::Flows(e) => e.status(),
            FlowRunError::Intent(e) => e.status_and_code().0,
            FlowRunError::Store(_) | FlowRunError::Panicked => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    /// The lines of a flow that cannot run here.
    pub fn not_run(&self) -> Option<&[FlowNotRun]> {
        match self {
            FlowRunError::NotRunnable(lines) => Some(lines),
            _ => None,
        }
    }

    /// The problem of a flow that is not valid.
    pub fn problem(&self) -> Option<&FlowProblem> {
        match self {
            FlowRunError::InvalidFlow(problem) => Some(problem),
            FlowRunError::Flows(FlowsError::InvalidFlow(problem)) => Some(problem),
            _ => None,
        }
    }
}

/// The refusal's status and `FlowErrorBody`, with a flow's problem and its
/// lines where there are; a failure of the daemon's own (500) is logged at
/// `ERROR` as `request failed: ` and its code alone.
impl IntoResponse for FlowRunError {
    fn into_response(self) -> Response {
        let status = self.status();
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            tracing::error!("request failed: {}", self.code());
        }
        let body = FlowErrorBody {
            error: self.code().to_owned(),
            message: self.to_string(),
            problem: self.problem().cloned(),
            not_run: self.not_run().map(<[FlowNotRun]>::to_vec),
        };
        (status, Json(body)).into_response()
    }
}
