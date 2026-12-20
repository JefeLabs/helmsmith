use axum::extract::State;
use axum::http::Uri;
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_protocol::action::{
    ActionBatch, ActionRun, ApproveBatch, RunFilter, RunState, StartRunsRequest,
};
use helmsmith_protocol::ids::{ActionBatchId, ActionRunId};

use super::plugins::PluginRoutes;
use helmsmith_kernel::http::{
    json_body, path_id, whole_number, ApiBytes, ApiError, ApiPath, MAX_RUNS_QUERY_VALUE_BYTES,
    QUERY_KEY_TWICE, QUERY_UNREAD,
};

// ----------------------------------------------------------- action runs
//
// The manager runs every call that changes a run on a task of its own, so a
// client that gives up after its request changes nothing: a start still
// plans and stores, an approval is still recorded and carried out. These
// handlers log nothing; the manager's lines name a run's id, plugin, action
// and state. No refusal quotes a value, an id or a body the client sent.

/// The refusal of a start's body that is JSON and not a start. Fixed, as
/// [`CHECK_BODY`] is: a parser's message quotes what it did not expect.
pub(super) const START_BODY: &str =
    r#"the body must be {"resource": "<kind>", "targets": ["<record id>", ...], "inputs": {...}}"#;

/// The action runs' routes.
pub fn routes(state: PluginRoutes) -> Router {
    Router::new()
        .route(
            "/v1/plugins/{id}/actions/{action}/runs",
            post(start_action_runs),
        )
        .route("/v1/action-runs", get(list_action_runs))
        .route("/v1/action-runs/{id}", get(get_action_run))
        .route("/v1/action-runs/{id}/approve", post(approve_action_run))
        .route("/v1/action-runs/{id}/cancel", post(cancel_action_run))
        .route(
            "/v1/action-batches/{id}/approve",
            post(approve_action_batch),
        )
        .route("/v1/action-batches/{id}/cancel", post(cancel_action_batch))
        .with_state(state)
}

/// `POST /v1/plugins/{id}/actions/{action}/runs`: starts a run of the
/// action on each record the body names (one for an action that applies to
/// no record) and answers their batch, without their inputs. A body that is
/// not JSON is refused as every route refuses one; JSON that is not an
/// object of the start's members, or that holds a member a start does not
/// have (a mistyped `inputs`, say), with [`START_BODY`]: a start is read
/// exactly, never with a default in the place of what was mistyped.
pub(super) async fn start_action_runs(
    State(s): State<PluginRoutes>,
    ApiPath((id, action)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<ActionBatch>, ApiError> {
    let value: serde_json::Value = json_body(&body)?;
    let req: StartRunsRequest = value
        .is_object()
        .then(|| serde_json::from_value(value).ok())
        .flatten()
        .ok_or_else(|| ApiError::bad_request(START_BODY))?;
    Ok(Json(s.plugins.start_runs(&id, &action, req).await?))
}

/// `GET /v1/action-runs`: a page of runs, newest proposal first, without
/// their inputs ([`run_filter`] reads the query).
pub(super) async fn list_action_runs(
    State(s): State<PluginRoutes>,
    uri: Uri,
) -> Result<Json<Vec<ActionRun>>, ApiError> {
    let filter = run_filter(&uri)?;
    Ok(Json(s.plugins.action_runs(&filter).await?))
}

/// `GET /v1/action-runs/{id}`: one run with its inputs, the only answer
/// that carries them.
pub(super) async fn get_action_run(
    State(s): State<PluginRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ActionRun>, ApiError> {
    let run: ActionRunId = path_id(&id, "action run")?;
    Ok(Json(s.plugins.action_run(run).await?))
}

/// `POST /v1/action-runs/{id}/approve` with `{"plan_digest": "<hex>"}`. A
/// digest that is missing, or is not a string, names no plan: the manager
/// answers `plan_changed` and approves nothing (a body that is not JSON is
/// refused first, as every route refuses one).
pub(super) async fn approve_action_run(
    State(s): State<PluginRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<ActionRun>, ApiError> {
    let run: ActionRunId = path_id(&id, "action run")?;
    let value: serde_json::Value = json_body(&body)?;
    let digest = value.get("plan_digest").and_then(serde_json::Value::as_str);
    Ok(Json(s.plugins.approve_run(run, digest).await?))
}

/// `POST /v1/action-runs/{id}/cancel`: it takes no body.
pub(super) async fn cancel_action_run(
    State(s): State<PluginRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ActionRun>, ApiError> {
    let run: ActionRunId = path_id(&id, "action run")?;
    Ok(Json(s.plugins.cancel_run(run).await?))
}

/// `POST /v1/action-batches/{id}/approve` with `{"runs": [{"id": "<run
/// id>", "plan_digest": "<hex>"}, ...]}`. A body that is JSON and not that
/// names no run with its digest: the manager refuses it as a body that
/// names none (`name each run to approve with its plan's digest`), and
/// approves nothing.
pub(super) async fn approve_action_batch(
    State(s): State<PluginRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<ActionBatch>, ApiError> {
    let batch: ActionBatchId = path_id(&id, "action batch")?;
    let value: serde_json::Value = json_body(&body)?;
    let runs = value
        .is_object()
        .then(|| serde_json::from_value::<ApproveBatch>(value).ok())
        .flatten()
        .map(|approval| approval.runs)
        .unwrap_or_default();
    Ok(Json(s.plugins.approve_batch(batch, &runs).await?))
}

/// `POST /v1/action-batches/{id}/cancel`: it takes no body.
pub(super) async fn cancel_action_batch(
    State(s): State<PluginRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ActionBatch>, ApiError> {
    let batch: ActionBatchId = path_id(&id, "action batch")?;
    Ok(Json(s.plugins.cancel_batch(batch).await?))
}

/// The runs' listing query, read by hand: `state`, `plugin`, `action`,
/// `resource`, `target`, `batch`, `approved`, `before` and `limit`, each at
/// most once;
/// a key it does not know is passed over, as every route passes one over.
/// Every value, decoded, is at most [`MAX_RUNS_QUERY_VALUE_BYTES`]. Each
/// refusal is a fixed sentence: an unknown `state`, an `approved` other
/// than `true` or `false`, a `batch` or a `before` that is not an id, a
/// `limit` that is not a whole number ([`whole_number`]), or a key given
/// twice.
pub(super) fn run_filter(uri: &Uri) -> Result<RunFilter, ApiError> {
    // Every query string reads as its pairs, each decoded with a byte that
    // is not UTF-8 replaced, so this refuses nothing today. Should it ever
    // fail, the listing is refused, never read as one with no filter.
    let pairs: Vec<(String, String)> = axum::extract::Query::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|_| ApiError::bad_request(QUERY_UNREAD))?;
    if pairs
        .iter()
        .any(|(_, value)| value.len() > MAX_RUNS_QUERY_VALUE_BYTES)
    {
        return Err(ApiError::bad_request(
            "a value of the query is longer than 4 KiB",
        ));
    }
    /// `value` into `slot`, which must not have been filled before.
    fn once<T>(slot: &mut Option<T>, value: T) -> Result<(), ApiError> {
        if slot.is_some() {
            return Err(ApiError::bad_request(QUERY_KEY_TWICE));
        }
        *slot = Some(value);
        Ok(())
    }
    let mut filter = RunFilter::default();
    for (key, value) in pairs {
        match key.as_str() {
            "state" => {
                let state = RunState::parse(&value)
                    .ok_or_else(|| ApiError::bad_request("unknown run state"))?;
                once(&mut filter.state, state)?;
            }
            "plugin" => once(&mut filter.plugin, value)?,
            "action" => once(&mut filter.action, value)?,
            "resource" => once(&mut filter.resource, value)?,
            "target" => once(&mut filter.target, value)?,
            "batch" => once(&mut filter.batch, path_id(&value, "action batch")?)?,
            "approved" => {
                let approved = match value.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => return Err(ApiError::bad_request("approved must be true or false")),
                };
                once(&mut filter.approved, approved)?;
            }
            "before" => once(&mut filter.before, path_id(&value, "action run")?)?,
            "limit" => once(&mut filter.limit, whole_number(&value)?)?,
            _ => {}
        }
    }
    Ok(filter)
}
