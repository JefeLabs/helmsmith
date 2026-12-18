use super::*;

// ------------------------------------------------------------- extractors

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
