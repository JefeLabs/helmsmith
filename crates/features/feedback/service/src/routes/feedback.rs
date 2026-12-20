use axum::body::Bytes;
use axum::extract::multipart::MultipartRejection;
use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use helmsmith_protocol::agent::{Repo, SetSourceControlRequest, SwitchSourceControl};
use helmsmith_protocol::feedback::{
    FeedbackOutcome, FeedbackSettings, FeedbackTargets, SubmissionId,
};
use helmsmith_protocol::ids::{IntentId, RepoId};
use helmsmith_protocol::intent::{IdeaActionRequest, Intent};

use crate::{upload, FeedbackService};
use helmsmith_agents_service::AgentService;
use helmsmith_kernel::http::{detached, json_body, path_id, ApiBytes, ApiError, ApiPath};
use helmsmith_kernel::tasks::TaskScope;

/// What the feedback's routes use.
#[derive(Clone)]
pub struct FeedbackRoutes {
    pub feedback: FeedbackService,
    pub service: AgentService,
    pub tasks: TaskScope,
}

/// The feedback's routes, an idea intent's two actions and a repository's
/// source control.
pub fn routes(state: FeedbackRoutes) -> Router {
    Router::new()
        .route("/v1/repos/{id}", patch(set_source_control))
        .route("/v1/intents/{id}/pull-request", post(open_pull_request))
        .route(
            "/v1/intents/{id}/implementation",
            post(create_implementation_intent),
        )
        .route(
            "/v1/settings/feedback",
            get(get_feedback_settings).put(put_feedback_settings),
        )
        .route("/v1/feedback/targets", get(feedback_targets))
        // Inside the router's 1 MiB limit, so it replaces it for this route.
        .route(
            "/v1/feedback",
            post(submit_feedback)
                .layer(DefaultBodyLimit::max(state.feedback.limits().body_limit())),
        )
        .route("/v1/feedback/{submission_id}/retry", post(retry_feedback))
        .with_state(state)
}

pub(super) async fn get_feedback_settings(
    State(s): State<FeedbackRoutes>,
) -> Result<Json<FeedbackSettings>, ApiError> {
    Ok(Json(s.feedback.settings().await?))
}

pub(super) async fn put_feedback_settings(
    State(s): State<FeedbackRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FeedbackSettings>, ApiError> {
    let settings: FeedbackSettings = json_body(&body)?;
    Ok(Json(s.feedback.set_settings(settings).await?))
}

pub(super) async fn feedback_targets(
    State(s): State<FeedbackRoutes>,
) -> Result<Json<FeedbackTargets>, ApiError> {
    Ok(Json(s.feedback.targets().await?))
}

/// The upload is staged here, so a request that ends or is dropped while it
/// streams takes its files with it; the commit and what follows run
/// detached inside `FeedbackService`, so once they start, a client that goes
/// away cannot stop them half-way.
pub(super) async fn submit_feedback(
    State(s): State<FeedbackRoutes>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<FeedbackOutcome>, ApiError> {
    let multipart = multipart.map_err(|_| upload::not_multipart())?;
    let staged = upload::stage(multipart, &s.feedback.staging_root(), &s.feedback.limits()).await?;
    Ok(Json(s.feedback.submit(staged).await?))
}

/// Detached inside `FeedbackService`: a client that goes away does not stop a
/// push or `gh` half-way.
pub(super) async fn retry_feedback(
    State(s): State<FeedbackRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<FeedbackOutcome>, ApiError> {
    let id: SubmissionId = path_id(&id, "submission")?;
    Ok(Json(s.feedback.retry(id).await?))
}

pub(super) async fn set_source_control(
    State(s): State<FeedbackRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Repo>, ApiError> {
    let id: RepoId = path_id(&id, "repo")?;
    let SetSourceControlRequest { source_control } = json_body(&body)?;
    let on = matches!(source_control, SwitchSourceControl::Git);
    let (svc, feedback) = (s.service, s.feedback);
    detached(&s.tasks, async move {
        let repo = svc.set_source_control(id, on).await?;
        // A plain folder is never the META repository: the choice is
        // cleared before the answer. Also when it was off already, so a
        // request repeated after a failure here clears it.
        if !on {
            feedback.clear_plain_meta_repo().await?;
        }
        Ok::<_, ApiError>(repo)
    })
    .await
    .map(Json)
}

/// An idea action's body: none, or `{}`, is not acknowledged; a body that is
/// not that JSON is the usual 400.
pub(super) fn idea_action_body(body: &Bytes) -> Result<IdeaActionRequest, ApiError> {
    if body.is_empty() {
        Ok(IdeaActionRequest::default())
    } else {
        json_body(body)
    }
}

/// An idea intent's "Open pull request", with an optional body (no body, or
/// `{}`: not acknowledged). Detached inside `FeedbackService`, so a client that
/// goes away does not stop a push or `gh` half-way.
pub(super) async fn open_pull_request(
    State(s): State<FeedbackRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let IdeaActionRequest {
        public_acknowledged,
    } = idea_action_body(&body)?;
    Ok(Json(
        s.feedback
            .open_pull_request(id, public_acknowledged)
            .await?,
    ))
}

/// An idea intent's "Create implementation intent", with the same optional
/// body as "Open pull request": 201 with the intent (also when it was made
/// before). Detached inside `FeedbackService` like the other mutating routes.
pub(super) async fn create_implementation_intent(
    State(s): State<FeedbackRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Intent>), ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let IdeaActionRequest {
        public_acknowledged,
    } = idea_action_body(&body)?;
    let intent = s
        .feedback
        .create_implementation_intent(id, public_acknowledged)
        .await?;
    Ok((StatusCode::CREATED, Json(intent)))
}
