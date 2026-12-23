//! Answers that gather several features' services, so they stay with the
//! router and its whole state.

use helmsmith_protocol::sign_ins::SignIn;

use super::*;

/// Detached: a client that gives up must not end the version checks before
/// their answer is kept.
pub(super) async fn catalog(State(s): State<AppState>) -> Result<Json<Catalog>, ApiError> {
    let operations = operations_of(&OperationRoutes::from_ref(&s));
    detached(&s.tasks, async move {
        let mut catalog = s.plugins.catalog().await;
        // The monitors of this daemon, when it runs any. A failure reading
        // them leaves the rest of the catalog: `monitors` is then empty,
        // which says "none, or not readable now", never "none exist".
        if let Some(monitors) = &s.monitors {
            match monitors.list(None).await {
                Ok(list) => catalog.monitors = list,
                Err(e) => tracing::warn!(
                    reason = %e.reason(),
                    "the catalog could not read the monitors"
                ),
            }
        }
        // The prompt-based operations, the same way: empty when they cannot
        // be read now.
        match operations.list().await {
            Ok(list) => catalog.operations = list,
            Err(e) => tracing::warn!(
                reason = %e.reason(),
                "the catalog could not read the prompt-based operations"
            ),
        }
        if let Some(live) = &s.live {
            catalog.live_sources = live.declarations();
        }
        Ok::<_, ApiError>(catalog)
    })
    .await
    .map(Json)
}

/// The sign-in rows the daemon holds now: none when it has no sign-in service.
pub(super) async fn sign_in_rows(s: &AppState) -> Vec<SignIn> {
    match &s.sign_ins {
        Some(service) => service.overview().await.sign_ins,
        None => Vec::new(),
    }
}
