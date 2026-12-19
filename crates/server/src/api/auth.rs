use super::*;
use crate::tls::carries_token;

// ------------------------------------------------------------------ auth

/// Zero-secret identity challenge endpoint on loopback only (`GET`).
pub(super) const IDENTIFY_PATH: &str = "/v1/identify";
pub(super) const IDENTIFY_NONCE_HEX_LEN: usize = 32;

#[derive(Clone)]
pub(super) struct AuthConfig {
    pub(super) token: Arc<str>,
    pub(super) allow_identify: bool,
}

pub(super) async fn authenticate(
    State(auth): State<AuthConfig>,
    req: Request,
    next: Next,
) -> Response {
    if auth.allow_identify && req.method() == Method::GET && req.uri().path() == IDENTIFY_PATH {
        return next.run(req).await;
    }
    if carries_token(&req, &auth.token) {
        next.run(req).await
    } else {
        ApiError::unauthorized().into_response()
    }
}
