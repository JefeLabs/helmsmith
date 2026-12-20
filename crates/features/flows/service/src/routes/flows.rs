use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_kernel::http::{json_body, ApiBytes, ApiError, ApiPath};
use helmsmith_kernel::tasks::{DetachedError, TaskScope};
use helmsmith_protocol::flow::{
    DeleteFlowRequest, FlowList, FlowPullRequest, FlowPullRequestAnswer, FlowRecord,
    SaveFlowRequest,
};

use crate::{FlowId, FlowsError, FlowsService};

// ----------------------------------------------------------------- flows
//
// A save, a delete and a fetch run detached: a client that gives up must not
// end a commit or a fetch midway. A refusal answers the service's code and
// sentence, and for a flow that is not valid its problem too; a body that is
// not the request's JSON answers the daemon's usual `bad_request`.

/// The id a flow named `fetch` has: `/v1/flows/fetch` is also the static
/// path of a fetch, so its read, save and delete are routed there too.
const FETCH: &str = "fetch";

/// What the flows' routes use.
#[derive(Clone)]
pub struct FlowRoutes {
    pub flows: Option<FlowsService>,
    pub tasks: TaskScope,
}

/// The flows' routes.
pub fn routes(state: FlowRoutes) -> Router {
    Router::new()
        .route("/v1/flows", get(list_flows))
        .route(
            "/v1/flows/fetch",
            post(fetch_flows)
                .get(get_fetch_flow)
                .put(save_fetch_flow)
                .delete(delete_fetch_flow),
        )
        .route(
            "/v1/flows/{id}",
            get(get_flow).put(save_flow).delete(delete_flow),
        )
        .route("/v1/flows/{id}/pull-request", post(open_pull_request))
        .with_state(state)
}

/// A flows route's refusal: the service's, or the request's own.
pub enum Refused {
    Flows(FlowsError),
    Request(ApiError),
}

impl From<FlowsError> for Refused {
    fn from(e: FlowsError) -> Self {
        Refused::Flows(e)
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
            Refused::Flows(e) => e.into_response(),
            Refused::Request(e) => e.into_response(),
        }
    }
}

fn service(s: &FlowRoutes) -> Result<FlowsService, FlowsError> {
    s.flows.clone().ok_or(FlowsError::Unavailable)
}

/// `fut` run to its end on the routes' tasks, so a dropped request cannot
/// cancel it; a task that panicked or was cancelled is `Panicked`.
async fn detached<T, F>(tasks: &TaskScope, fut: F) -> Result<T, FlowsError>
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T, FlowsError>> + Send + 'static,
{
    tasks.run_detached(fut).await.map_err(|e| match e {
        DetachedError::Service(e) => e,
        DetachedError::Panicked | DetachedError::Cancelled => FlowsError::Panicked,
    })
}

async fn list_flows(State(s): State<FlowRoutes>) -> Result<Json<FlowList>, Refused> {
    Ok(Json(service(&s)?.list().await?))
}

async fn fetch_flows(State(s): State<FlowRoutes>) -> Result<Json<FlowList>, Refused> {
    let flows = service(&s)?;
    Ok(Json(
        detached(&s.tasks, async move { flows.fetch().await }).await?,
    ))
}

async fn get_flow(
    State(s): State<FlowRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<FlowRecord>, Refused> {
    read(&s, &id).await
}

async fn get_fetch_flow(State(s): State<FlowRoutes>) -> Result<Json<FlowRecord>, Refused> {
    read(&s, FETCH).await
}

async fn read(s: &FlowRoutes, id: &str) -> Result<Json<FlowRecord>, Refused> {
    let flows = service(s)?;
    let id = FlowId::parse(id)?;
    Ok(Json(flows.get(&id).await?))
}

async fn save_flow(
    State(s): State<FlowRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FlowRecord>, Refused> {
    save(&s, &id, &body).await
}

async fn save_fetch_flow(
    State(s): State<FlowRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FlowRecord>, Refused> {
    save(&s, FETCH, &body).await
}

async fn save(
    s: &FlowRoutes,
    id: &str,
    body: &axum::body::Bytes,
) -> Result<Json<FlowRecord>, Refused> {
    let flows = service(s)?;
    let id = FlowId::parse(id)?;
    let request: SaveFlowRequest = json_body(body)?;
    let record = detached(&s.tasks, async move {
        let base = request.base_revision.as_deref();
        if request.replace {
            flows.save_replacing(&id, request.flow, base).await
        } else {
            flows.save(&id, request.flow, base).await
        }
    })
    .await?;
    Ok(Json(record))
}

async fn delete_flow(
    State(s): State<FlowRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, Refused> {
    delete(&s, &id, &body).await
}

async fn delete_fetch_flow(
    State(s): State<FlowRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, Refused> {
    delete(&s, FETCH, &body).await
}

async fn delete(s: &FlowRoutes, id: &str, body: &axum::body::Bytes) -> Result<StatusCode, Refused> {
    let flows = service(s)?;
    let id = FlowId::parse(id)?;
    let request: DeleteFlowRequest = json_body(body)?;
    detached(&s.tasks, async move {
        flows.delete(&id, request.base_revision.as_deref()).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A flow's pull request, with an optional body (no body, or `{}`: not
/// confirmed). Detached, so a client that goes away does not stop a push
/// or `gh` half-way.
async fn open_pull_request(
    State(s): State<FlowRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<FlowPullRequestAnswer>, Refused> {
    let flows = service(&s)?;
    let id = FlowId::parse(&id)?;
    let request: FlowPullRequest = if body.is_empty() {
        FlowPullRequest::default()
    } else {
        json_body(&body)?
    };
    let url = detached(&s.tasks, async move {
        flows
            .open_pull_request(&id, request.public_acknowledged)
            .await
    })
    .await?;
    Ok(Json(FlowPullRequestAnswer { url }))
}
