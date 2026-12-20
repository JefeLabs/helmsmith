use super::*;

/// Proves daemon identity without sending the bearer token: returns
/// `{ pid, hmac: HMAC-SHA256(token, nonce) }` for a 32-hex nonce.
pub(super) async fn identify(
    State(s): State<AppState>,
    uri: Uri,
) -> Result<Json<IdentifyResponse>, ApiError> {
    use std::fmt::Write as _;

    let IdentifyQuery { nonce } = query(&uri)?;
    if nonce.len() != IDENTIFY_NONCE_HEX_LEN || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::bad_request("nonce must be 32 hex characters"));
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(s.token.as_bytes()).map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal error",
        )
    })?;
    mac.update(nonce.as_bytes());
    let tag = mac.finalize().into_bytes();
    let mut hmac = String::with_capacity(tag.len() * 2);
    for byte in tag {
        let _ = write!(hmac, "{byte:02x}");
    }
    Ok(Json(IdentifyResponse {
        pid: std::process::id(),
        hmac,
    }))
}

/// `latest_seq` and `instance_id` let a client tell whether its last seen
/// event seq still means anything: seqs restart with every daemon. `git`
/// says whether git could be run the last time something asked for it, or
/// is `null` before that: nothing here runs git. `host` is the machine the
/// daemon runs on, read at each request; its `user_home` goes to a client
/// that holds the token, as every answer does, and is never logged.
pub(super) async fn health(State(s): State<AppState>) -> Json<Health> {
    Json(Health {
        version: helmsmith_protocol::VERSION.to_owned(),
        protocol: helmsmith_protocol::PROTOCOL,
        schema_hash: Some(helmsmith_protocol::WIRE_SCHEMA_HASH.to_owned()),
        pid: std::process::id(),
        instance_id: (*s.instance_id).to_owned(),
        latest_seq: s.bus.latest_seq(),
        running_agents: s.service.running_agent_count(),
        ws_clients: s.ws_clients.load(Ordering::SeqCst),
        git: git::installed_as_last_found(),
        host: Some(HostInfo::this_machine()),
    })
}
