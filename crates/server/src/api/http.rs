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

use crate::tasks::TaskScope;

pub(super) const MAX_BODY_BYTES: usize = 1024 * 1024;
/// The most a person's prompt-based operation's body is: a label, a target
/// and a prompt of at most 20,000 characters, each up to four bytes.
pub(super) const MAX_OPERATION_BODY_BYTES: usize = 128 * 1024;
pub(super) const MAX_MESSAGE_LIMIT: u32 = 1000;
pub(super) const DEFAULT_LIST_LIMIT: u32 = 200;
pub(super) const MAX_LIST_LIMIT: u32 = 1000;

// ---------------------------------------------------------------- errors

/// JSON error `{ "error": <code>, "message": <text> }`.
#[derive(Debug)]
pub struct ApiError {
    pub(crate) status: StatusCode,
    /// One of the daemon's own codes (a feedback step's is a `String`).
    pub(crate) code: Cow<'static, str>,
    pub(crate) message: String,
}

impl ApiError {
    pub(crate) fn new(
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

    pub(super) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub(super) fn unauthorized() -> Self {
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

pub(super) async fn detached<T, E, F>(tasks: &TaskScope, fut: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    E: Into<ApiError> + Send + 'static,
    F: Future<Output = Result<T, E>> + Send + 'static,
{
    tasks.run_detached(fut).await.map_err(ApiError::from)
}

// ------------------------------------------------------------- extractors

pub(super) struct ApiBytes(pub(super) Bytes);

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

pub(super) struct ApiPath<T>(pub(super) T);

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

pub(super) struct ApiWs(pub(super) WebSocketUpgrade);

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

pub(super) fn query<T: DeserializeOwned>(uri: &Uri) -> Result<T, ApiError> {
    axum::extract::Query::<T>::try_from_uri(uri)
        .map(|q| q.0)
        .map_err(|e| ApiError::bad_request(e.to_string()))
}

pub(super) fn json_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|e| ApiError::bad_request(format!("invalid JSON: {e}")))
}

pub(super) fn path_id<T: std::str::FromStr>(raw: &str, what: &str) -> Result<T, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request(format!("invalid {what} id")))
}

pub(super) fn agent_id(raw: &str) -> Result<AgentId, ApiError> {
    raw.parse()
        .map_err(|_| ApiError::bad_request("invalid agent id"))
}

/// The value of the match route's parameter `name`: present, not empty and
/// at most `max` bytes.
pub(super) fn match_param(
    value: Option<String>,
    name: &str,
    max: usize,
) -> Result<String, ApiError> {
    match value {
        Some(value) if value.len() > max => Err(ApiError::bad_request(format!(
            "{name} is at most {max} bytes"
        ))),
        Some(value) if !value.is_empty() => Ok(value),
        _ => Err(ApiError::bad_request(format!("{name} is required"))),
    }
}

pub(super) enum CursorKey<T> {
    TimestampAndId(chrono::DateTime<chrono::Utc>, T),
    IdOnly(T),
}

pub(super) fn parse_cursor<T: std::str::FromStr>(
    raw: &str,
    what: &str,
) -> Result<CursorKey<T>, ApiError> {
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
