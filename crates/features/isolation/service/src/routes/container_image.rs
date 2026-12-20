use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use helmsmith_protocol::agent::ContainerRefusal;
use helmsmith_protocol::program::ProgramsStatus;

use crate::sandbox::service::IsolationAgents;
use helmsmith_kernel::http::{detached, ApiError};
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;

/// The agent image's build, as the program service runs it.
#[async_trait]
pub trait ImageBuild: Send + Sync {
    /// Starts the agent image's build from `cwd` as a task of `tasks`, and
    /// answers the status at once.
    ///
    /// # Errors
    ///
    /// The refusal of a build that cannot start: the engine is not wanted
    /// or not ready, or a build is running.
    async fn build_image(
        &self,
        tasks: &TaskScope,
        cwd: PathBuf,
    ) -> Result<ProgramsStatus, ContainerRefusal>;
}

/// What the isolation's routes refuse with: each is answered, and logged,
/// as the agents service's variant of the same name is.
#[derive(Debug, thiserror::Error)]
pub enum IsolationError {
    #[error("agent not found")]
    AgentNotFound,
    /// A container refusal: the sentence of the design, logged by its code
    /// only since it may name a variable, an image or a file.
    #[error("{}", .0.sentence)]
    Container(ContainerRefusal),
}

impl IsolationError {
    /// The error as the daemon's log gives it: a container refusal by its
    /// code only.
    fn logged(&self) -> Cow<'_, str> {
        match self {
            Self::AgentNotFound => Cow::Owned(self.to_string()),
            Self::Container(r) => Cow::Owned(format!("refused: {}", r.code.code())),
        }
    }

    /// The HTTP status and the stable code this error is answered with.
    fn status_and_code(&self) -> (StatusCode, &'static str) {
        match self {
            Self::AgentNotFound => (StatusCode::NOT_FOUND, "agent_not_found"),
            Self::Container(r) => (status_of(r.code.status()), r.code.code()),
        }
    }
}

impl From<IsolationError> for ApiError {
    fn from(e: IsolationError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}

/// A refusal code's status number as the answer's status. No code gives a
/// number that is not a status; one would be answered as 500.
pub fn status_of(status: u16) -> StatusCode {
    StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

/// What the isolation's routes use: the agent image's build and an agent's
/// sandbox records.
#[derive(Clone)]
pub struct IsolationRoutes {
    pub paths: Paths,
    pub programs: Option<Arc<dyn ImageBuild>>,
    pub store: Store,
    pub agents: Arc<dyn IsolationAgents>,
    pub tasks: TaskScope,
}

/// The agent image's route.
pub fn routes(state: IsolationRoutes) -> Router {
    Router::new()
        .route("/v1/container-image/build", post(build_container_image))
        .with_state(state)
}

/// The program status the daemon connects before it serves; a router built
/// without one (tests only) answers 503.
///
/// # Errors
///
/// 503 `programs_unavailable` when no program status is connected.
pub fn program_status<T: Clone>(programs: &Option<T>) -> Result<T, ApiError> {
    programs.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "programs_unavailable",
            "the program status is not connected",
        )
    })
}

// -------------------------------------------------- the agent image's build

/// Builds SmithAgents' agent image, always `smithagents-agent:1`, even when
/// an image of the owner's is named under Isolation: that image is never
/// built here, and while this build runs the status's image is
/// `smithagents-agent:1`, `building`, until the check after it.
///
/// Answers 202 at once with the status; the build is a task of the daemon's
/// scope, so it keeps a daemon with no app up and ends with the daemon.
/// Reads no body. Detached, as the program checks are: a client that gives
/// up must not leave the build half started.
pub(super) async fn build_container_image(
    State(s): State<IsolationRoutes>,
) -> Result<(StatusCode, Json<ProgramsStatus>), ApiError> {
    let programs = program_status(&s.programs)?;
    let tasks = s.tasks.clone();
    let home = s.paths.home.clone();
    let status = detached(&s.tasks, async move {
        programs
            .build_image(&tasks, home)
            .await
            .map_err(IsolationError::Container)
    })
    .await?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}
