use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::ids::{IntentId, ItemId, QuestionId, RepoId};
use helmsmith_protocol::intent::{
    AgentDefaults, AnswerInput, CreateIntentRequest, EditItemRequest, Intent, IntentFilter,
    IntentState, IntentVersion, ListIntentsQuery, Patch, ReviewAction, SetIntentProgramRequest,
};
use helmsmith_protocol::limits::LimitsStatus;
use helmsmith_protocol::program::ProgramsStatus;
use helmsmith_protocol::queue::QueueGroups;

use crate::{AgentDefaultsRequest, IntentService};
use helmsmith_isolation_service::routes::container_image::program_status;
use helmsmith_kernel::http::{
    detached, json_body, json_object, parse_cursor, path_id, query, ApiBytes, ApiError, ApiPath,
    CursorKey, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT,
};
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_limits_service::LimitsMonitor;
use helmsmith_plugins_service::PluginManager;
use helmsmith_programs_service::ProgramService;

// --------------------------------------------------------------- intents

/// What the intents' routes use, with the agent defaults, the limits and
/// the programs' status.
#[derive(Clone)]
pub struct IntentRoutes {
    pub intents: IntentService,
    pub limits: Option<LimitsMonitor>,
    pub plugins: PluginManager,
    pub programs: Option<ProgramService>,
    pub store: Store,
    pub tasks: TaskScope,
}

/// The intents' routes, the agent defaults', the limits' and the programs'.
pub fn routes(state: IntentRoutes) -> Router {
    Router::new()
        .route("/v1/intents", post(create_intent).get(list_intents))
        .route("/v1/intents/from-record", post(create_intent_from_record))
        .route("/v1/intents/{id}", get(get_intent).patch(patch_intent))
        .route("/v1/intents/{id}/versions", get(intent_versions))
        .route(
            "/v1/intents/{id}/questions/{qid}/answer",
            post(answer_question),
        )
        .route("/v1/intents/{id}/polish/retry", post(retry_polish))
        .route("/v1/intents/{id}/items/{iid}/accept", post(accept_item))
        .route("/v1/intents/{id}/items/{iid}/drop", post(drop_item))
        .route("/v1/intents/{id}/items/{iid}/edit", post(edit_item))
        .route("/v1/intents/{id}/send", post(send_intent))
        .route("/v1/intents/{id}/resolve", post(resolve_intent))
        .route("/v1/intents/{id}/program", put(set_intent_program))
        .route(
            "/v1/settings/agent-defaults",
            get(get_agent_defaults).put(put_agent_defaults),
        )
        .route("/v1/limits", get(get_limits))
        .route("/v1/queue-groups", get(get_queue_groups))
        .route("/v1/programs", get(get_programs))
        .route("/v1/programs/check", post(check_programs))
        .route("/v1/programs/{program}/try-again", post(try_again_program))
        .with_state(state)
}

pub(super) async fn create_intent(
    State(s): State<IntentRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Intent>), ApiError> {
    let req: CreateIntentRequest = json_body(&body)?;
    let intent = s.intents.create(req).await?;
    Ok((StatusCode::CREATED, Json(intent)))
}

/// The refusal of a body that is not a `RecordIntentRequest`. Fixed, as
/// [`CHECK_BODY`] is: a parser's message quotes what it did not expect, and
/// the members are a caller's or a plugin's text.
pub(super) const RECORD_BODY: &str = r#"the body must be {"record": {"plugin_id": ..., "resource": ..., "id": ...}}, with an optional "repo_id""#;

impl From<crate::record_intent::FromRecordError> for ApiError {
    fn from(e: crate::record_intent::FromRecordError) -> Self {
        use crate::record_intent::FromRecordError as E;
        match e {
            E::Plugin(e) => e.into(),
            E::Intent(e) => e.into(),
        }
    }
}

/// An intent from a plugin's ticket: see [`crate::record_intent`] for what
/// the daemon does with a ticket's title and body, which whoever opened it
/// wrote. The address is checked (400 `invalid`), the record read from the
/// store (404 `plugin_not_found`, `resource_not_found`, `record_not_found`;
/// 409 `not_a_ticket`), its repository found by reading remotes with `git`,
/// and the intent made: 201 and the intent, a draft. Making it starts the
/// polish passes, which run the agent program on the ticket's text with
/// read-only tools that read only inside the intent's repository folder, as
/// every intent's passes do, and tell it outside the fences that the text is
/// an outside author's; their answer is shown for review and is what an
/// agent started on the intent is later given, under a note that it was
/// derived from an outside author's ticket. No agent is started and no
/// plugin command is run here.
/// Detached, as every route that changes something.
pub(super) async fn create_intent_from_record(
    State(s): State<IntentRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<(StatusCode, Json<Intent>), ApiError> {
    let req: helmsmith_protocol::intent::RecordIntentRequest =
        json_object(&body).ok_or_else(|| ApiError::bad_request(RECORD_BODY))?;
    let (plugins, store, intents) = (s.plugins, s.store, s.intents);
    let made = async move { crate::record_intent::create(&plugins, &store, &intents, req).await };
    let intent = detached(&s.tasks, made).await?;
    Ok((StatusCode::CREATED, Json(intent)))
}

pub(super) fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid", message)
}

pub(super) async fn list_intents(
    State(s): State<IntentRoutes>,
    uri: Uri,
) -> Result<Json<Vec<Intent>>, ApiError> {
    let q: ListIntentsQuery = query(&uri)?;
    let state = q
        .state
        .map(|raw| {
            serde_json::from_value::<IntentState>(serde_json::Value::String(raw.clone()))
                .map_err(|_| invalid(format!("unknown intent state '{raw}'")))
        })
        .transpose()?;
    let repo_id = q
        .repo_id
        .map(|raw| {
            raw.parse::<RepoId>()
                .map_err(|_| invalid("invalid repo id"))
        })
        .transpose()?;
    let filter = IntentFilter { state, repo_id };
    if q.limit.is_none() && q.after.is_none() {
        return Ok(Json(s.intents.list(filter).await?));
    }
    let limit = q
        .limit
        .unwrap_or(DEFAULT_LIST_LIMIT)
        .clamp(1, MAX_LIST_LIMIT);
    let after = match q.after.as_deref() {
        None => None,
        Some(raw) => match parse_cursor::<IntentId>(raw, "intent")? {
            CursorKey::TimestampAndId(at, id) => Some((at, id)),
            CursorKey::IdOnly(id) => {
                let intent = s.intents.get(id).await?;
                Some((intent.updated_at, intent.id))
            }
        },
    };
    Ok(Json(s.intents.list_page(filter, after, limit).await?))
}

pub(super) async fn get_intent(
    State(s): State<IntentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.get(id).await?))
}

pub(super) async fn intent_versions(
    State(s): State<IntentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Vec<IntentVersion>>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.versions(id).await?))
}

pub(super) async fn patch_intent(
    State(s): State<IntentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let patch: Patch = json_body(&body)?;
    Ok(Json(s.intents.update(id, patch).await?))
}

pub(super) async fn answer_question(
    State(s): State<IntentRoutes>,
    ApiPath((id, qid)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let qid: QuestionId = path_id(&qid, "question")?;
    let answer: AnswerInput = json_body(&body)?;
    Ok(Json(s.intents.answer(id, qid, answer).await?))
}

pub(super) async fn retry_polish(
    State(s): State<IntentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.retry_polish(id).await?))
}

pub(super) async fn review_item(
    s: IntentRoutes,
    id: &str,
    iid: &str,
    action: ReviewAction,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(id, "intent")?;
    let iid: ItemId = path_id(iid, "item")?;
    Ok(Json(s.intents.review(id, iid, action).await?))
}

pub(super) async fn accept_item(
    State(s): State<IntentRoutes>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
) -> Result<Json<Intent>, ApiError> {
    review_item(s, &id, &iid, ReviewAction::Accept).await
}

pub(super) async fn drop_item(
    State(s): State<IntentRoutes>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
) -> Result<Json<Intent>, ApiError> {
    review_item(s, &id, &iid, ReviewAction::Drop).await
}

pub(super) async fn edit_item(
    State(s): State<IntentRoutes>,
    ApiPath((id, iid)): ApiPath<(String, String)>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let EditItemRequest { text } = json_body(&body)?;
    review_item(s, &id, &iid, ReviewAction::Edit(text)).await
}

pub(super) async fn send_intent(
    State(s): State<IntentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.send(id).await?))
}

pub(super) async fn resolve_intent(
    State(s): State<IntentRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    Ok(Json(s.intents.resolve(id).await?))
}

pub(super) async fn set_intent_program(
    State(s): State<IntentRoutes>,
    ApiPath(id): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Intent>, ApiError> {
    let id: IntentId = path_id(&id, "intent")?;
    let SetIntentProgramRequest { program } = json_body(&body)?;
    Ok(Json(s.intents.set_program(id, program).await?))
}

pub(super) async fn get_agent_defaults(
    State(s): State<IntentRoutes>,
) -> Result<Json<AgentDefaults>, ApiError> {
    Ok(Json(s.intents.agent_defaults().await?))
}

pub(super) async fn put_agent_defaults(
    State(s): State<IntentRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<AgentDefaults>, ApiError> {
    let request: AgentDefaultsRequest = json_body(&body)?;
    Ok(Json(s.intents.put_agent_defaults(request).await?))
}

/// What the limits monitor knows now, built for this request from its last
/// sample: `limits_updated` is not published for the machine's numbers
/// moving, so this is where a client reads them. The daemon always connects
/// a monitor; a router built without one (tests only) answers 503.
/// The queue's groups, by rank then id, and caps, by name. Read-only: the
/// daemon's own coordination writes them.
pub(super) async fn get_queue_groups(
    State(s): State<IntentRoutes>,
) -> Result<Json<QueueGroups>, ApiError> {
    Ok(Json(s.intents.queue_groups().await?))
}

pub(super) async fn get_limits(
    State(s): State<IntentRoutes>,
) -> Result<Json<LimitsStatus>, ApiError> {
    let monitor = s.limits.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "limits_unavailable",
            "this daemon does not measure limits",
        )
    })?;
    Ok(Json(monitor.status().await?))
}

/// Every program's status and git's, from the held answers: runs nothing.
pub(super) async fn get_programs(
    State(s): State<IntentRoutes>,
) -> Result<Json<ProgramsStatus>, ApiError> {
    Ok(Json(program_status(&s.programs)?.status().await))
}

/// Checks every program and git, then answers the status. Detached: a client
/// that gives up must not end the checks before their answers are kept.
pub(super) async fn check_programs(
    State(s): State<IntentRoutes>,
) -> Result<Json<ProgramsStatus>, ApiError> {
    let programs = program_status(&s.programs)?;
    detached(&s.tasks, async move {
        Ok::<_, ApiError>(programs.check().await)
    })
    .await
    .map(Json)
}

/// Ends a program's hold and starts its probe, then answers the status; the
/// same status when the program is not held or its reason is not one Try
/// again lifts. Reads no body. The answer to an unknown program is a fixed
/// sentence that never repeats the word. Detached, as the check is: a client
/// that gives up must not leave the hold half changed.
pub(super) async fn try_again_program(
    State(s): State<IntentRoutes>,
    ApiPath(word): ApiPath<String>,
) -> Result<Json<ProgramsStatus>, ApiError> {
    let program = AgentProgram::from_adapter(&word).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "unknown_program",
            "The program is claude_code, agy or codex.",
        )
    })?;
    let programs = program_status(&s.programs)?;
    detached(&s.tasks, async move { programs.try_again(program).await })
        .await
        .map(Json)
}
