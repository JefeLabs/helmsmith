//! The live socket, `GET /v1/live`.
//!
//! Whoever holds the daemon's token may open one; the token is read from
//! the header by the daemon's own layer, never from the address. Nothing here
//! logs a source's values.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use helmsmith_kernel::http::{ApiError, ApiWs};
use helmsmith_protocol::live::MAX_CLIENT_MESSAGE_BYTES;

use crate::service::LiveService;
use crate::socket::serve;

/// What the live route uses.
#[derive(Clone)]
pub struct LiveRoutes {
    /// `None`: this daemon serves no live data.
    pub live: Option<LiveService>,
}

/// `GET /v1/live`. Before the upgrade: 503 `live_unavailable` when `live` is
/// `None`; the socket's slot is taken, or 429 `too_many_live_connections`.
/// The slot moves into the upgrade, so a failed upgrade gives it back.
pub fn routes(state: LiveRoutes) -> Router {
    Router::new().route("/v1/live", get(live)).with_state(state)
}

async fn live(State(s): State<LiveRoutes>, ApiWs(ws): ApiWs) -> Result<Response, ApiError> {
    let live = s.live.ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "live_unavailable",
            "this daemon serves no live data",
        )
    })?;
    let slot = live.take_socket_slot().ok_or_else(|| {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_live_connections",
            "this daemon holds as many live sockets as it serves",
        )
    })?;
    let timing = live.timing();
    Ok(ws
        .max_message_size(MAX_CLIENT_MESSAGE_BYTES)
        .on_upgrade(move |socket| serve(socket, live, slot, timing)))
}
