use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use helmsmith_protocol::program::ProgramsStatus;

use super::http::{detached, ApiError};
use crate::paths::Paths;
use crate::programs::ProgramService;
use crate::service::ServiceError;
use crate::store::Store;
use crate::tasks::TaskScope;

/// What the isolation's routes use: the agent image's build and an agent's
/// sandbox records.
#[derive(Clone)]
pub struct IsolationRoutes {
    pub paths: Paths,
    pub programs: Option<ProgramService>,
    pub store: Store,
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
pub(super) fn program_status(
    programs: &Option<ProgramService>,
) -> Result<ProgramService, ApiError> {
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
            .map_err(ServiceError::Container)
    })
    .await?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}
