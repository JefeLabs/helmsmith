use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_kernel::http::{json_body, path_id, query, ApiBytes, ApiError, ApiPath};
use helmsmith_kernel::tasks::{DetachedError, TaskScope};
use helmsmith_protocol::flow_run::{
    FlowRun, FlowRunList, FlowRunSettings, RetryFlowRunRequest, RunPullRequest,
    RunPullRequestAnswer, StartFlowRunRequest, StepDecisionRequest, StepMergeRequest,
};
use helmsmith_protocol::ids::{FlowRunId, IntentId};
use serde::Deserialize;

use crate::runs::{FlowRunError, FlowRuns};

// ------------------------------------------------------------- flow runs
//
// Every route that changes a run runs detached: a request dropped midway
// never leaves a committed Stop undelivered. A refusal answers the runs'
// code and sentence (a flow's problem and lines where there are); a body or
// a query that does not read answers the daemon's usual `bad_request`.

/// What the flow runs' routes use.
#[derive(Clone)]
pub struct FlowRunRoutes {
    pub runs: Option<FlowRuns>,
    pub tasks: TaskScope,
}

/// The flow runs' routes.
pub fn routes(state: FlowRunRoutes) -> Router {
    Router::new()
        .route("/v1/intents/{id}/flow-run", post(start_run))
        .route("/v1/flow-runs", get(list_runs))
        .route("/v1/flow-runs/{id}", get(get_run))
        .route("/v1/flow-runs/{id}/stop", post(stop_run))
        .route("/v1/flow-runs/{id}/retry", post(retry_run))
        .route("/v1/flow-runs/{id}/pull-request", post(open_pull_request))
        .route("/v1/flow-runs/{id}/steps/{step}/decision", post(decide))
        .route("/v1/flow-runs/{id}/steps/{step}/done", post(step_done))
        .route("/v1/flow-runs/{id}/steps/{step}/again", post(step_again))
        .route("/v1/flow-runs/{id}/steps/{step}/merge", post(step_merge))
        .route(
            "/v1/settings/flow-runs",
            get(get_settings).put(put_settings),
        )
        .with_state(state)
}

/// A flow run route's refusal: the runs', or the request's own.
pub enum Refused {
    Runs(FlowRunError),
    Request(ApiError),
}

impl From<FlowRunError> for Refused {
    fn from(e: FlowRunError) -> Self {
        Refused::Runs(e)
    }
}

impl From<ApiError> for Refused {
    fn from(e: ApiError) -> Self {
        Refused::Request(e)
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        match self {
            Refused::Runs(e) => e.into_response(),
            Refused::Request(e) => e.into_response(),
        }
    }
}

fn runs(s: &FlowRunRoutes) -> Result<FlowRuns, FlowRunError> {
    s.runs.clone().ok_or(FlowRunError::Unavailable)
}

/// `fut` run to its end on the routes' tasks, so a dropped request cannot
/// cancel it; a task that panicked or was cancelled is `Panicked`.
async fn detached<T, F>(tasks: &TaskScope, fut: F) -> Result<T, FlowRunError>
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T, FlowRunError>> + Send + 'static,
{
    tasks.run_detached(fut).await.map_err(|e| match e {
        DetachedError::Service(e) => e,
        DetachedError::Panicked | DetachedError::Cancelled => FlowRunError::Panicked,
    })
}

fn run_id(raw: &str) -> Result<FlowRunId, ApiError> {
    path_id(raw, "flow run")
}

async fn start_run(
    State(s): State<FlowRunRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<FlowRun>), Refused> {
    let runs = runs(&s)?;
    let intent: IntentId = path_id(&id, "intent")?;
    let request: StartFlowRunRequest = json_body(&body)?;
    let run = detached(&s.tasks, async move { runs.start(intent, request).await }).await?;
    Ok((StatusCode::CREATED, Json(run)))
}

/// `GET /v1/flow-runs`'s query.
#[derive(Deserialize)]
struct ByIntent {
    intent: Option<String>,
}

async fn list_runs(State(s): State<FlowRunRoutes>, uri: Uri) -> Result<Json<FlowRunList>, Refused> {
    let runs = runs(&s)?;
    let asked: ByIntent = query(&uri)?;
    let Some(intent) = asked.intent else {
        return Err(ApiError::bad_request("the query names no intent").into());
    };
    let intent: IntentId = path_id(&intent, "intent")?;
    Ok(Json(FlowRunList {
        runs: runs.of_intent(intent).await?,
    }))
}

/// `GET /v1/flow-runs/{id}`'s query.
#[derive(Deserialize)]
struct WithNodes {
    nodes: Option<String>,
}

async fn get_run(
    State(s): State<FlowRunRoutes>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<FlowRun>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    let asked: WithNodes = query(&uri)?;
    let nodes = asked.nodes.as_deref() == Some("1");
    Ok(Json(runs.get(id, nodes).await?))
}

async fn stop_run(
    State(s): State<FlowRunRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<FlowRun>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    Ok(Json(
        detached(&s.tasks, async move { runs.stop(id).await }).await?,
    ))
}

async fn retry_run(
    State(s): State<FlowRunRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FlowRun>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    let request: RetryFlowRunRequest = json_body(&body)?;
    Ok(Json(
        detached(&s.tasks, async move { runs.retry(id, &request.step).await }).await?,
    ))
}

async fn get_settings(State(s): State<FlowRunRoutes>) -> Result<Json<FlowRunSettings>, Refused> {
    let runs = runs(&s)?;
    Ok(Json(runs.settings().await?))
}

async fn put_settings(
    State(s): State<FlowRunRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FlowRunSettings>, Refused> {
    let runs = runs(&s)?;
    let settings: FlowRunSettings = json_body(&body)?;
    Ok(Json(runs.set_settings(settings).await?))
}

async fn open_pull_request(
    State(s): State<FlowRunRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<RunPullRequestAnswer>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    let request: RunPullRequest = json_body(&body)?;
    Ok(Json(
        detached(&s.tasks, async move {
            runs.open_pull_request(id, request).await
        })
        .await?,
    ))
}

async fn decide(
    State(s): State<FlowRunRoutes>,
    ApiPath((id, step)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FlowRun>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    let request: StepDecisionRequest = json_body(&body)?;
    Ok(Json(
        detached(
            &s.tasks,
            async move { runs.decide(id, &step, request).await },
        )
        .await?,
    ))
}

async fn step_done(
    State(s): State<FlowRunRoutes>,
    ApiPath((id, step)): ApiPath<(String, String)>,
) -> Result<Json<FlowRun>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    Ok(Json(
        detached(&s.tasks, async move { runs.step_done(id, &step).await }).await?,
    ))
}

async fn step_again(
    State(s): State<FlowRunRoutes>,
    ApiPath((id, step)): ApiPath<(String, String)>,
) -> Result<Json<FlowRun>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    Ok(Json(
        detached(&s.tasks, async move { runs.step_again(id, &step).await }).await?,
    ))
}

async fn step_merge(
    State(s): State<FlowRunRoutes>,
    ApiPath((id, step)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FlowRun>, Refused> {
    let runs = runs(&s)?;
    let id = run_id(&id)?;
    let request: StepMergeRequest = json_body(&body)?;
    Ok(Json(
        detached(&s.tasks, async move {
            runs.step_merge(id, &step, request.how).await
        })
        .await?,
    ))
}
