use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::sign_ins::{
    SignInAgentsRequest, SignInCheckRequest, SignInSettingsRequest, SignInsOverview,
};

use crate::{AgentSessions, SignInError, SignInService};
use helmsmith_kernel::http::{detached, json_object, ApiBytes, ApiError, ApiPath};
use helmsmith_kernel::store::StoreError;
use helmsmith_kernel::tasks::TaskScope;

// -------------------------------------------------------------- sign-ins

/// What the sign-ins' routes use. `sessions` is the agents' quiet window,
/// which the runtime gives.
#[derive(Clone)]
pub struct SignInRoutes {
    pub sign_ins: Option<SignInService>,
    pub sessions: Arc<dyn AgentSessions>,
    pub tasks: TaskScope,
}

/// The sign-ins' routes.
pub fn routes(state: SignInRoutes) -> Router {
    Router::new()
        .route("/v1/sign-ins", get(get_sign_ins))
        .route("/v1/sign-ins/check", post(check_sign_ins))
        .route("/v1/sign-ins/settings", put(put_sign_in_settings))
        .route("/v1/sign-ins/agents/{program}", put(put_sign_in_agents))
        .route(
            "/v1/sign-ins/agents/{program}/sign-out",
            post(post_sign_in_agents_sign_out),
        )
        .route(
            "/v1/sign-ins/agents/{program}/move-sign-in",
            post(post_sign_in_agents_move),
        )
        .with_state(state)
}

/// The refusal of a check's body that is not a [`SignInCheckRequest`]. Fixed:
/// a parser's message quotes what it did not expect. (The secrets' check
/// has its own `CHECK_BODY`.)
pub(super) const SIGN_IN_CHECK_BODY: &str = r#"the body must be {} or {"id": "<sign-in id>"}"#;
/// The refusal of a settings body that is not a [`SignInSettingsRequest`].
pub(super) const SIGN_IN_SETTINGS_BODY: &str =
    r#"the body must be {"interval_mins": <minutes or null>}"#;

/// The sign-in service the daemon connects before it serves; a router built
/// without one (tests only) answers 503.
pub(super) fn sign_in_service(s: &SignInRoutes) -> Result<SignInService, ApiError> {
    s.sign_ins.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "sign_ins_unavailable",
            "the sign-in service is not connected",
        )
    })
}

/// Every sign-in of this daemon's runtime, as it holds them: runs no check.
pub(super) async fn get_sign_ins(
    State(s): State<SignInRoutes>,
) -> Result<Json<SignInsOverview>, ApiError> {
    Ok(Json(sign_in_service(&s)?.overview().await))
}

/// Marks the rows `checking` and answers 202 with no body; the checks run
/// on their own. `{}` is every row, `{"id": "<id>"}` one. Any other body,
/// and a `null` id, is refused with [`SIGN_IN_CHECK_BODY`].
pub(super) async fn check_sign_ins(
    State(s): State<SignInRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let service = sign_in_service(&s)?;
    let refused = || ApiError::bad_request(SIGN_IN_CHECK_BODY);
    let value: serde_json::Value = json_object(&body).ok_or_else(refused)?;
    // serde reads `null` as an absent `id`, a check of every row: neither
    // form the route documents.
    if value.get("id").is_some_and(serde_json::Value::is_null) {
        return Err(refused());
    }
    let SignInCheckRequest { id } = serde_json::from_value(value).map_err(|_| refused())?;
    service.request_check(id.as_deref()).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Sets how often the daemon checks and answers 204. The member is
/// required; a number that is not a choice is `invalid_interval`. Detached,
/// as every write of `secrets.rs`: a client that gives up mid-request
/// cannot cancel a save half way.
pub(super) async fn put_sign_in_settings(
    State(s): State<SignInRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let service = sign_in_service(&s)?;
    let refused = || ApiError::bad_request(SIGN_IN_SETTINGS_BODY);
    let value: serde_json::Value = json_object(&body).ok_or_else(refused)?;
    if value.get("interval_mins").is_none() {
        return Err(refused());
    }
    let SignInSettingsRequest { interval_mins } =
        serde_json::from_value(value).map_err(|_| refused())?;
    detached(&s.tasks, async move {
        service.set_interval(interval_mins).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The refusal of an assignment's body that is not a
/// [`SignInAgentsRequest`]. Fixed: a parser's message quotes what it did not
/// expect.
pub(super) const SIGN_IN_AGENTS_BODY: &str = r#"the body must be {"choice": "machine", "own_folder" or "secrets", "label": <text or null>, "assigned_on": <YYYY-MM-DD or null>}"#;

/// The program a path names, or E1's 400 `unknown_program`.
fn program_of(word: &str) -> Result<AgentProgram, ApiError> {
    AgentProgram::from_adapter(word).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "unknown_program",
            "The program is claude_code, agy or codex.",
        )
    })
}

/// The refusal of a sign-out's body that is not `{}`.
pub(super) const SIGN_OUT_BODY: &str = "the body must be {}";

/// Signs the program out of the daemon's own sign-in folder and answers 204
/// once `claude auth logout` ended; the program's row is checked again at
/// once as a person's. The body is `{}`. Detached, as every write: a client
/// that gives up cannot cancel a sign-out half way. A refusal or a failure
/// answers a fixed sentence, never what the program printed.
pub(super) async fn post_sign_in_agents_sign_out(
    State(s): State<SignInRoutes>,
    ApiPath(word): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let program = program_of(&word)?;
    let service = sign_in_service(&s)?;
    let value: serde_json::Value =
        json_object(&body).ok_or_else(|| ApiError::bad_request(SIGN_OUT_BODY))?;
    if !value.as_object().is_some_and(serde_json::Map::is_empty) {
        return Err(ApiError::bad_request(SIGN_OUT_BODY));
    }
    detached(&s.tasks, async move { service.sign_out(program).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Moves the program's sign-in from the folder kept in the old data folder
/// to its own folder in this daemon's home, and answers 204; the program's
/// row is checked again at once as a person's. The body is `{}`. Detached,
/// as every write: a client that gives up cannot cancel a move half way. A
/// refusal answers a fixed sentence, never a path.
pub(super) async fn post_sign_in_agents_move(
    State(s): State<SignInRoutes>,
    ApiPath(word): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let program = program_of(&word)?;
    let service = sign_in_service(&s)?;
    let value: serde_json::Value =
        json_object(&body).ok_or_else(|| ApiError::bad_request(SIGN_OUT_BODY))?;
    if !value.as_object().is_some_and(serde_json::Map::is_empty) {
        return Err(ApiError::bad_request(SIGN_OUT_BODY));
    }
    let sessions = Arc::clone(&s.sessions);
    detached(&s.tasks, async move {
        service.move_sign_in(program, sessions.as_ref()).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Keeps what the body assigns to the program's agents and answers 204; the
/// program's row is checked again at once as a person's. Every member of the
/// body is required, and any other member is refused. Detached, as every
/// write: a client that gives up cannot cancel a save half way. A refusal
/// never repeats what was sent (a label, a date), only the sentence of its
/// code.
pub(super) async fn put_sign_in_agents(
    State(s): State<SignInRoutes>,
    ApiPath(word): ApiPath<String>,
    ApiBytes(body): ApiBytes,
) -> Result<StatusCode, ApiError> {
    let program = program_of(&word)?;
    let service = sign_in_service(&s)?;
    let request: SignInAgentsRequest =
        json_object(&body).ok_or_else(|| ApiError::bad_request(SIGN_IN_AGENTS_BODY))?;
    let sessions = Arc::clone(&s.sessions);
    detached(&s.tasks, async move {
        service.assign(program, &request, sessions.as_ref()).await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

impl From<SignInError> for ApiError {
    /// Each message is a fixed sentence (a refusal repeats nothing the client
    /// sent but a variable's name, which the design's sentence holds). A
    /// failed save or folder is logged by the kind of the error alone: its
    /// text can hold a path.
    fn from(e: SignInError) -> Self {
        use StatusCode as S;
        let (status, code) = match &e {
            SignInError::NotFound => (S::NOT_FOUND, "sign_in_not_found"),
            SignInError::InvalidInterval => (S::BAD_REQUEST, "invalid_interval"),
            SignInError::InvalidLabel(_) => (S::BAD_REQUEST, "invalid_label"),
            SignInError::InvalidDate => (S::BAD_REQUEST, "invalid_date"),
            SignInError::AssignedInFile { .. } => (S::CONFLICT, "sign_in_assigned_in_file"),
            SignInError::OwnFolderNotOffered => (S::CONFLICT, "own_folder_not_offered"),
            SignInError::TurnInProgress { .. } => (S::CONFLICT, "turn_in_progress"),
            SignInError::NotOwnFolder => (S::CONFLICT, "not_own_folder"),
            SignInError::NoKeptFolder { .. } => (S::CONFLICT, "no_kept_folder"),
            SignInError::ProgramUnavailable(_) => (S::CONFLICT, "program_unavailable"),
            SignInError::EnvUnresolved(_) => (S::CONFLICT, "agent_env_unresolved"),
            SignInError::CommandFailed { .. }
            | SignInError::TimedOut { .. }
            | SignInError::ProgramNotFound { .. } => (S::BAD_GATEWAY, "command_failed"),
            SignInError::FolderNotMade(inner) => {
                tracing::error!(kind = ?inner.kind(), "the daemon's own sign-in folder could not be made");
                (S::INTERNAL_SERVER_ERROR, "io_error")
            }
            SignInError::Save(inner) => {
                let kind = match inner {
                    StoreError::Sqlx(_) => "database",
                    StoreError::Io(_) => "file",
                    _ => "other",
                };
                tracing::error!(kind, "the sign-in settings could not be saved");
                (S::INTERNAL_SERVER_ERROR, "io_error")
            }
        };
        Self::new(status, code, e.to_string())
    }
}
