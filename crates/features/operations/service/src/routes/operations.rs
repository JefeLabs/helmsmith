use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_protocol::prompt_operation::{
    MonitorFollowUp, NewPromptOperation, OnAlert, OperationCall, OperationCallRequest,
    OperationCallsQuery, OperationCaps, PromptOperation, MAX_RECORD_CAP, MAX_RUN_CAP,
};

use crate::rows::operations::OperationRows;
use crate::{cap_range, CallAnswer, OperationError, OperationService};
use helmsmith_agents_service::AgentService;
use helmsmith_intents_service::IntentService;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::http::{
    agent_id, detached, once, path_id, query_pairs, read_body, whole_number, ApiBytes, ApiError,
    ApiPath, MAX_OPERATION_BODY_BYTES,
};
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_monitors_service::routes::monitors::monitor_service;
use helmsmith_monitors_service::MonitorService;
use helmsmith_plugins_service::PluginManager;

// ------------------------------------------------- prompt-based operations
//
// Every call that changes an operation, and every call of one, runs
// detached: a client that gives up must not end a change midway, nor leave a
// call between its row and its agent's message or its intent. These handlers
// log only a fixed line (a store failure, by its class); the service's lines
// name a call by its id.

const NOT_AN_OPERATION: &str = "the body is not a prompt-based operation: it has a key an \
                                operation does not take, or lacks or mistypes one it needs";
const NOT_A_CALL: &str = "the body is not a call of an operation: it has a key a call does not \
                          take, or lacks or mistypes one it needs";
const NOT_CAPS: &str = "the body is not the caps' defaults: both record_cap and run_cap are \
                        needed, each a number or null";
const NOT_AN_ON_ALERT: &str = "the body is not a monitor's operation: it has a key one does not \
                               take, or lacks or mistypes one it needs";

/// What the prompt-based operations' routes use: every service an
/// operation's service is made of.
#[derive(Clone)]
pub struct OperationRoutes {
    pub bus: EventBus,
    pub intents: IntentService,
    pub monitors: Option<MonitorService>,
    pub plugins: PluginManager,
    pub service: AgentService,
    pub store: Store,
    pub tasks: TaskScope,
}

/// The prompt-based operations' routes, a monitor's operation's among them.
pub fn routes(state: OperationRoutes) -> Router {
    Router::new()
        .route(
            "/v1/monitors/{id}/on-alert",
            get(get_monitor_on_alert)
                .put(put_monitor_on_alert)
                .delete(delete_monitor_on_alert)
                .layer(DefaultBodyLimit::max(MAX_OPERATION_BODY_BYTES)),
        )
        .route("/v1/monitor-follow-ups", get(list_monitor_follow_ups))
        // An operation's body is at most 128 KiB: inside the router's 1 MiB
        // limit, so it replaces it for these two routes. A call's body keeps
        // the router's.
        .route(
            "/v1/prompt-operations",
            get(list_prompt_operations)
                .post(create_prompt_operation)
                .layer(DefaultBodyLimit::max(MAX_OPERATION_BODY_BYTES)),
        )
        .route(
            "/v1/prompt-operations/{id}",
            get(get_prompt_operation)
                .put(update_prompt_operation)
                .delete(delete_prompt_operation)
                .layer(DefaultBodyLimit::max(MAX_OPERATION_BODY_BYTES)),
        )
        .route(
            "/v1/prompt-operations/{id}/calls",
            post(call_prompt_operation),
        )
        .route("/v1/operation-calls", get(list_operation_calls))
        .route(
            "/v1/settings/operation-caps",
            get(get_operation_caps).put(put_operation_caps),
        )
        .with_state(state)
}

/// A person's operation, as `POST` and `PUT` take it.
fn operation_body(body: &Bytes) -> Result<NewPromptOperation, ApiError> {
    read_body(body, || {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_operation",
            NOT_AN_OPERATION,
        )
    })
}

impl From<OperationError> for ApiError {
    /// The Texts table's status, code and sentence; the agent, intent and
    /// monitor services' own through their own conversion. A failure of the
    /// store is answered `internal` with a fixed sentence and logged by its
    /// class: its own text can hold a row's text.
    fn from(e: OperationError) -> Self {
        use StatusCode as S;
        let status = match &e {
            OperationError::Invalid(_)
            | OperationError::InvalidCall(_)
            | OperationError::InvalidOnAlert(_) => S::BAD_REQUEST,
            OperationError::NotFound
            | OperationError::RecordNotFound
            | OperationError::AlertNotFound => S::NOT_FOUND,
            OperationError::NotEditable
            | OperationError::InUse
            | OperationError::TooMany
            | OperationError::NoRepository
            | OperationError::RepositoryGone => S::CONFLICT,
            // An automatic run's own, which no route answers.
            OperationError::MisplacedAgent
            | OperationError::Agent(_)
            | OperationError::Intent(_)
            | OperationError::Monitor(_)
            | OperationError::Store(_) => S::INTERNAL_SERVER_ERROR,
        };
        match e {
            OperationError::Agent(e) => e.into(),
            OperationError::Intent(e) => e.into(),
            OperationError::Monitor(e) => e.into(),
            OperationError::Store(ref store) => {
                tracing::error!(
                    reason = %store.class(),
                    "a request on prompt-based operations failed in the store"
                );
                Self::new(status, "internal", e.message())
            }
            other => Self::new(status, other.code(), other.message()),
        }
    }
}

/// The operation service over this state: every service over one store
/// takes the same lock for its changes.
pub fn operations_of(s: &OperationRoutes) -> OperationService {
    OperationService::new(
        s.store.clone(),
        s.bus.clone(),
        s.plugins.clone(),
        s.service.clone(),
        s.intents.clone(),
        s.monitors.clone(),
    )
}

// ------------------------------------------------------- a monitor's operation
//
// The operation a monitor runs when it alerts is the operations' (their
// service and their lock); a monitor that cannot be read answers as it does
// on the monitor routes, and nothing is written for it.

/// `GET /v1/monitors/{id}/on-alert`: its operation, or `null`.
pub(super) async fn get_monitor_on_alert(
    State(s): State<OperationRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Option<MonitorFollowUp>>, ApiError> {
    monitor_service(&s.monitors)?;
    Ok(Json(operations_of(&s).follow_up(&id).await?))
}

/// `PUT /v1/monitors/{id}/on-alert`: sets its operation and run cap.
pub(super) async fn put_monitor_on_alert(
    State(s): State<OperationRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<MonitorFollowUp>, ApiError> {
    monitor_service(&s.monitors)?;
    let on_alert: OnAlert = read_body(&body, || {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_on_alert", NOT_AN_ON_ALERT)
    })?;
    let ops = operations_of(&s);
    let set = async move { ops.set_follow_up(&id, on_alert).await };
    Ok(Json(detached(&s.tasks, set).await?))
}

/// `DELETE /v1/monitors/{id}/on-alert`: takes its operation off; one with
/// none is not refused.
pub(super) async fn delete_monitor_on_alert(
    State(s): State<OperationRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    monitor_service(&s.monitors)?;
    let ops = operations_of(&s);
    detached(&s.tasks, async move { ops.remove_follow_up(&id).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/monitor-follow-ups`: every monitor's operation.
pub(super) async fn list_monitor_follow_ups(
    State(s): State<OperationRoutes>,
) -> Result<Json<Vec<MonitorFollowUp>>, ApiError> {
    monitor_service(&s.monitors)?;
    Ok(Json(operations_of(&s).follow_ups().await?))
}

/// `GET /v1/prompt-operations`: a person's own, then each enabled plugin's.
pub(super) async fn list_prompt_operations(
    State(s): State<OperationRoutes>,
) -> Result<Json<Vec<PromptOperation>>, ApiError> {
    Ok(Json(operations_of(&s).list().await?))
}

/// `POST /v1/prompt-operations`: makes a person's operation.
pub(super) async fn create_prompt_operation(
    State(s): State<OperationRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<PromptOperation>), ApiError> {
    let new = operation_body(&body)?;
    let ops = operations_of(&s);
    let made = detached(&s.tasks, async move { ops.create(new).await }).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// `GET /v1/prompt-operations/{id}`: a plugin's (`tickets:summarize`) or a
/// person's.
pub(super) async fn get_prompt_operation(
    State(s): State<OperationRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PromptOperation>, ApiError> {
    Ok(Json(operations_of(&s).get(&id).await?))
}

/// `PUT /v1/prompt-operations/{id}`: replaces a person's operation.
pub(super) async fn update_prompt_operation(
    State(s): State<OperationRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<PromptOperation>, ApiError> {
    let new = operation_body(&body)?;
    let ops = operations_of(&s);
    let changed = detached(&s.tasks, async move { ops.update(&id, new).await }).await?;
    Ok(Json(changed))
}

/// `DELETE /v1/prompt-operations/{id}`: removes a person's operation.
pub(super) async fn delete_prompt_operation(
    State(s): State<OperationRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let ops = operations_of(&s);
    detached(&s.tasks, async move { ops.delete(&id).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/prompt-operations/{id}/calls`: `200` and the preview with
/// `preview: true`, else `201` and the call, started.
pub(super) async fn call_prompt_operation(
    State(s): State<OperationRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Response, ApiError> {
    let req: OperationCallRequest = read_body(&body, || {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_call", NOT_A_CALL)
    })?;
    let ops = operations_of(&s);
    let answer = detached(&s.tasks, async move { ops.call(&id, req).await }).await?;
    Ok(match answer {
        CallAnswer::Preview(preview) => (StatusCode::OK, Json(preview)).into_response(),
        CallAnswer::Started(call) => (StatusCode::CREATED, Json(call)).into_response(),
    })
}

/// `GET /v1/operation-calls?agent=&alert=&monitor=&limit=`: newest first,
/// `limit` 1 to 200 (50).
pub(super) async fn list_operation_calls(
    State(s): State<OperationRoutes>,
    uri: Uri,
) -> Result<Json<Vec<OperationCall>>, ApiError> {
    let mut q = OperationCallsQuery::default();
    for (key, value) in query_pairs(&uri, "")? {
        match key.as_str() {
            "agent" => once(&mut q.agent, agent_id(&value)?)?,
            "alert" => once(&mut q.alert, path_id(&value, "alert")?)?,
            "monitor" => once(&mut q.monitor, value)?,
            "limit" => once(&mut q.limit, whole_number(&value)?)?,
            _ => {}
        }
    }
    let calls = s.store.calls(&q).await.map_err(OperationError::Store)?;
    Ok(Json(calls))
}

/// `GET /v1/settings/operation-caps`: the caps' defaults.
pub(super) async fn get_operation_caps(
    State(s): State<OperationRoutes>,
) -> Result<Json<OperationCaps>, ApiError> {
    let caps = s
        .store
        .operation_caps()
        .await
        .map_err(OperationError::Store)?;
    Ok(Json(caps))
}

/// `PUT /v1/settings/operation-caps`: both members, each 1 to its most or
/// `null` for no limit (a zero reads as `null`); the answer is what is
/// stored.
pub(super) async fn put_operation_caps(
    State(s): State<OperationRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<OperationCaps>, ApiError> {
    let asked: OperationCaps = read_body(&body, || {
        ApiError::new(StatusCode::BAD_REQUEST, "invalid_caps", NOT_CAPS)
    })?;
    let caps = checked_caps(asked)?;
    s.store
        .set_operation_caps(&caps)
        .await
        .map_err(OperationError::Store)?;
    Ok(Json(caps))
}

/// `caps` within their bounds, a zero read as no limit; a refusal names the
/// bound passed.
fn checked_caps(caps: OperationCaps) -> Result<OperationCaps, ApiError> {
    let within = |cap: Option<u32>, most: u32, what: &str| match cap {
        Some(n) if n > most => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_caps",
            format!("{}, or null for no limit", cap_range(what, most)),
        )),
        other => Ok(other.filter(|&n| n > 0)),
    };
    Ok(OperationCaps {
        record_cap: within(caps.record_cap, MAX_RECORD_CAP, "record")?,
        run_cap: within(caps.run_cap, MAX_RUN_CAP, "run")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_agents_service::ServiceError;
    use helmsmith_intents_service::IntentError;
    use helmsmith_kernel::store::StoreError;

    /// The store's fixed sentence for a call it cannot read.
    const UNREADABLE_CALL: &str = "a stored operation call cannot be read";
    const UNREADABLE_OPERATION: &str = "a stored prompt-based operation cannot be read";

    #[test]
    fn a_store_failure_answers_a_fixed_sentence_whatever_the_store_said() {
        let said = |e: StoreError| {
            let answer = ApiError::from(OperationError::Store(e));
            (answer.status, answer.code.into_owned(), answer.message)
        };
        let internal = |says: &str| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal".to_owned(),
                says.to_owned(),
            )
        };
        assert_eq!(
            said(StoreError::Corrupt(UNREADABLE_OPERATION.into())),
            internal(UNREADABLE_OPERATION)
        );
        assert_eq!(
            said(StoreError::Corrupt(UNREADABLE_CALL.into())),
            internal(UNREADABLE_CALL)
        );
        // Another row's, or a parser's words about one: none of its text.
        assert_eq!(
            said(StoreError::Corrupt("secret-marker".into())),
            internal("internal error")
        );
        assert_eq!(
            said(StoreError::Io(std::io::Error::other("secret-marker"))),
            internal("internal error")
        );
        // The agent service's store failure is answered the same way, alone or inside the
        // intent service's error.
        let answer = ApiError::from(OperationError::from(ServiceError::Store(
            StoreError::Corrupt("secret-marker".into()),
        )));
        assert_eq!(
            (answer.status, answer.code.into_owned(), answer.message),
            internal("internal error")
        );
        let nested = OperationError::from(IntentError::Service(ServiceError::Store(
            StoreError::Corrupt("secret-marker".into()),
        )));
        assert_eq!(nested.reason(), "unreadable");
        let answer = ApiError::from(nested);
        assert_eq!(
            (answer.status, answer.code.into_owned(), answer.message),
            internal("internal error")
        );
    }

    #[test]
    fn a_store_failure_has_a_fixed_class_never_its_text() {
        let classes = [
            (
                StoreError::Corrupt("secret-marker".to_owned()),
                "unreadable",
            ),
            (StoreError::Io(std::io::Error::other("secret-marker")), "io"),
            (StoreError::Sqlx(sqlx::Error::PoolTimedOut), "database"),
        ];
        for (e, class) in classes {
            assert_eq!(OperationError::Store(e).reason(), class);
        }
        assert_eq!(OperationError::NotFound.reason(), "operation_not_found");
    }

    #[test]
    fn the_caps_are_held_to_their_bounds_and_a_zero_is_no_limit() {
        let caps = |record_cap, run_cap| OperationCaps {
            record_cap,
            run_cap,
        };
        let checked = |c| checked_caps(c).map_err(|e| e.message);
        assert_eq!(checked(caps(Some(0), Some(0))), Ok(caps(None, None)));
        assert_eq!(
            checked(caps(Some(MAX_RECORD_CAP), Some(MAX_RUN_CAP))),
            Ok(caps(Some(MAX_RECORD_CAP), Some(MAX_RUN_CAP)))
        );
        // Each refusal names its bound.
        assert_eq!(
            checked(caps(Some(MAX_RECORD_CAP + 1), None)),
            Err(format!(
                "a record cap is 1 to {MAX_RECORD_CAP}, or null for no limit"
            ))
        );
        assert_eq!(
            checked(caps(None, Some(MAX_RUN_CAP + 1))),
            Err(format!(
                "a run cap is 1 to {MAX_RUN_CAP}, or null for no limit"
            ))
        );
    }
}
