use std::borrow::Cow;
use std::future::Future;

use axum::body::{Body, Bytes};
use axum::extract::rejection::BytesRejection;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{FromRequest, FromRequestParts, Path, Request};
use axum::http::request::Parts;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use helmsmith_protocol::daemon::ErrorBody;
use helmsmith_protocol::ids::AgentId;
use serde::de::DeserializeOwned;

use crate::store::StoreError;
use crate::tasks::TaskScope;

pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// The most a person's prompt-based operation's body is: a label, a target
/// and a prompt of at most 20,000 characters, each up to four bytes.
pub const MAX_OPERATION_BODY_BYTES: usize = 128 * 1024;
pub const MAX_MESSAGE_LIMIT: u32 = 1000;
pub const DEFAULT_LIST_LIMIT: u32 = 200;
pub const MAX_LIST_LIMIT: u32 = 1000;

// ---------------------------------------------------------------- errors

/// JSON error `{ "error": <code>, "message": <text> }`.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    /// One of the daemon's own codes (a feedback step's is a `String`).
    pub code: Cow<'static, str>,
    pub message: String,
}

/// A refusal code's status number as the answer's status. No code gives a
/// number that is not a status; one would be answered as 500.
pub fn status_of(status: u16) -> StatusCode {
    StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

impl ApiError {
    pub fn new(
        status: StatusCode,
        code: impl Into<Cow<'static, str>>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: self.code.into_owned(),
            message: self.message,
        };
        (self.status, Json(body)).into_response()
    }
}

/// A store error as the agents' service's `Store` error answers it: a
/// repository folder already stored is a conflict, anything else the
/// daemon's own failure, logged.
impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        let message = format!("store: {e}");
        if matches!(e, StoreError::DuplicateRepoPath) {
            return Self::new(StatusCode::CONFLICT, "repo_exists", message);
        }
        tracing::error!("request failed: {message}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "store_error", message)
    }
}

/// Runs `fut` to completion on `tasks` so a dropped request cannot cancel it.
impl<E: Into<ApiError>> From<crate::tasks::DetachedError<E>> for ApiError {
    fn from(e: crate::tasks::DetachedError<E>) -> Self {
        match e {
            crate::tasks::DetachedError::Service(inner) => inner.into(),
            crate::tasks::DetachedError::Panicked | crate::tasks::DetachedError::Cancelled => {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "internal error",
                )
            }
        }
    }
}

/// # Errors
///
/// `fut`'s error as its [`ApiError`], or `internal` when its task panicked
/// or was cancelled.
pub async fn detached<T, E, F>(tasks: &TaskScope, fut: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    E: Into<ApiError> + Send + 'static,
    F: Future<Output = Result<T, E>> + Send + 'static,
{
    tasks.run_detached(fut).await.map_err(ApiError::from)
}

// ------------------------------------------------------------- extractors

pub struct ApiBytes(pub Bytes);

impl<S: Send + Sync> FromRequest<S> for ApiBytes {
    type Rejection = ApiError;

    async fn from_request(req: Request<Body>, state: &S) -> Result<Self, Self::Rejection> {
        match Bytes::from_request(req, state).await {
            Ok(bytes) => Ok(Self(bytes)),
            Err(BytesRejection::FailedToBufferBody(err)) => {
                let status = err.status();
                if status == StatusCode::PAYLOAD_TOO_LARGE {
                    Err(ApiError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "payload_too_large",
                        "request body is too large",
                    ))
                } else {
                    Err(ApiError::new(
                        status,
                        "bad_request",
                        "could not read request body",
                    ))
                }
            }
            Err(_) => Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "could not read request body",
            )),
        }
    }
}

pub struct ApiPath<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiPath<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Send,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(val)) => Ok(Self(val)),
            Err(rejection) => {
                let _ = rejection.into_response();
                Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    "invalid path parameter",
                ))
            }
        }
    }
}

pub struct ApiWs(pub WebSocketUpgrade);

impl<S: Send + Sync> FromRequestParts<S> for ApiWs {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match WebSocketUpgrade::from_request_parts(parts, state).await {
            Ok(ws) => Ok(Self(ws)),
            Err(err) => {
                let status = match err {
                    WebSocketUpgradeRejection::MethodNotGet(_) => StatusCode::METHOD_NOT_ALLOWED,
                    _ => StatusCode::BAD_REQUEST,
                };
                let code = if status == StatusCode::METHOD_NOT_ALLOWED {
                    "method_not_allowed"
                } else {
                    "bad_request"
                };
                Err(ApiError::new(status, code, err.body_text()))
            }
        }
    }
}

/// # Errors
///
/// `bad_request` when the query does not read as a `T`.
pub fn query<T: DeserializeOwned>(uri: &Uri) -> Result<T, ApiError> {
    axum::extract::Query::<T>::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|e| ApiError::bad_request(e.to_string()))
}

/// # Errors
///
/// `bad_request` when the body is not JSON of a `T`.
pub fn json_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|e| ApiError::bad_request(format!("invalid JSON: {e}")))
}

/// # Errors
///
/// `bad_request` when `raw` is not an id of `what`.
pub fn path_id<T: std::str::FromStr>(raw: &str, what: &str) -> Result<T, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request(format!("invalid {what} id")))
}

/// # Errors
///
/// `bad_request` when `raw` is not an agent's id.
pub fn agent_id(raw: &str) -> Result<AgentId, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request("invalid agent id"))
}

/// The value of the match route's parameter `name`: present, not empty and
/// at most `max` bytes.
///
/// # Errors
///
/// `bad_request` when it is missing, empty or longer.
pub fn match_param(value: Option<String>, name: &str, max: usize) -> Result<String, ApiError> {
    match value {
        Some(value) if value.len() > max => Err(ApiError::bad_request(format!(
            "{name} is at most {max} bytes"
        ))),
        Some(value) if !value.is_empty() => Ok(value),
        _ => Err(ApiError::bad_request(format!("{name} is required"))),
    }
}

pub enum CursorKey<T> {
    TimestampAndId(chrono::DateTime<chrono::Utc>, T),
    IdOnly(T),
}

/// # Errors
///
/// `bad_request` when `raw` is no cursor of `what`.
pub fn parse_cursor<T: std::str::FromStr>(raw: &str, what: &str) -> Result<CursorKey<T>, ApiError> {
    if let Some((ts_part, id_part)) = raw.split_once(',').or_else(|| raw.split_once('|')) {
        let at = chrono::DateTime::parse_from_rfc3339(ts_part)
            .map_err(|_| ApiError::bad_request(format!("invalid {what} cursor timestamp")))?
            .with_timezone(&chrono::Utc);
        let id: T = id_part
            .parse()
            .map_err(|_| ApiError::bad_request(format!("invalid {what} cursor id")))?;
        return Ok(CursorKey::TimestampAndId(at, id));
    }
    let id: T = raw
        .parse()
        .map_err(|_| ApiError::bad_request(format!("invalid {what} cursor")))?;
    Ok(CursorKey::IdOnly(id))
}

pub async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "not_found", "not found")
}

/// A value of the runs' listing query, decoded, is at most this many bytes.
pub const MAX_RUNS_QUERY_VALUE_BYTES: usize = 4096;
/// The refusal of a listing whose query gives a key it reads twice.
pub const QUERY_KEY_TWICE: &str = "a key of the query is given twice";
/// The refusal of a listing whose `limit` is not a whole number.
pub(crate) const LIMIT_NOT_A_NUMBER: &str = "limit must be a whole number";
/// The refusal of a listing whose query cannot be read as its pairs.
pub const QUERY_UNREAD: &str = "the query cannot be read";

/// A listing's `limit`: a value of digits alone is a number whatever its
/// size, one beyond what a `u32` holds read as the largest (the store
/// brings every limit into 1 to 200); any other, empty or with a sign
/// included, is refused with [`LIMIT_NOT_A_NUMBER`].
///
/// # Errors
///
/// `bad_request` with [`LIMIT_NOT_A_NUMBER`], as above.
pub fn whole_number(value: &str) -> Result<u32, ApiError> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ApiError::bad_request(LIMIT_NOT_A_NUMBER));
    }
    // Digits alone fail to parse only when they are too many.
    Ok(value.parse().unwrap_or(u32::MAX))
}

const NOT_JSON: &str = "the body is not JSON";

/// A body read as JSON, then as `T`; each failure is a fixed sentence, which
/// quotes nothing of the body.
///
/// # Errors
///
/// `bad_request` with that sentence.
pub fn read_body<T: DeserializeOwned>(
    body: &Bytes,
    wrong: impl FnOnce() -> ApiError,
) -> Result<T, ApiError> {
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "bad_request", NOT_JSON))?;
    serde_json::from_value(value).map_err(|_| wrong())
}

/// The query's pairs, each decoded. A value is at most 4 KiB, except the
/// one of the key `long_ok` (the caller bounds it).
///
/// # Errors
///
/// `bad_request` when the query cannot be read or a value is too long.
pub fn query_pairs(uri: &Uri, long_ok: &str) -> Result<Vec<(String, String)>, ApiError> {
    let pairs: Vec<(String, String)> = axum::extract::Query::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|_| ApiError::bad_request(QUERY_UNREAD))?;
    if pairs
        .iter()
        .any(|(key, value)| key != long_ok && value.len() > MAX_RUNS_QUERY_VALUE_BYTES)
    {
        return Err(ApiError::bad_request(
            "a value of the query is longer than 4 KiB",
        ));
    }
    Ok(pairs)
}

/// `value` into `slot`, which must not have been filled before.
///
/// # Errors
///
/// `bad_request` when a key of the query is given twice.
pub fn once<T>(slot: &mut Option<T>, value: T) -> Result<(), ApiError> {
    if slot.is_some() {
        return Err(ApiError::bad_request(QUERY_KEY_TWICE));
    }
    *slot = Some(value);
    Ok(())
}

/// The refusal of a check's body that is not the secrets' `CheckRequest`.
pub const CHECK_BODY: &str = r#"the body must be {}, {"plugin_id": "<id>"} or {"agent_env": true}"#;

/// `body` as a `T`, when it is a JSON object that is one. Only an object:
/// serde also reads a struct, or an enum tagged inside, from a list of its
/// values (`["env", "NAME"]`), a form no route documents. The parser's
/// message is dropped, since it can quote what it read.
pub fn json_object<T: DeserializeOwned>(body: &Bytes) -> Option<T> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    if !value.is_object() {
        return None;
    }
    serde_json::from_value(value).ok()
}

pub fn invalid_sort(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_sort", message)
}

pub fn invalid_filter(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "invalid_filter", message)
}
