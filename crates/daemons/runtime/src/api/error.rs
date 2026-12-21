//! What a store error answers, the way a client gets it.

use super::*;

mod tests {
    use http_body_util::BodyExt;

    use super::*;
    use crate::service::ServiceError;
    use crate::store::StoreError;
    use crate::test_log::Log;

    /// How many variants `StoreError` has; [`store_ordinal`] numbers them.
    const STORE_ERRORS: usize = 11;

    /// A number of its own for each `StoreError` variant. The match has no
    /// wildcard, so a new variant does not build until it is numbered here,
    /// [`STORE_ERRORS`] is raised, and [`every_store_error`] makes one.
    fn store_ordinal(error: &StoreError) -> usize {
        match error {
            StoreError::Sqlx(_) => 0,
            StoreError::Migrate(_) => 1,
            StoreError::DuplicateRepoPath => 2,
            StoreError::Conflict(_) => 3,
            StoreError::BadCursor => 4,
            StoreError::BadQuery(_) => 5,
            StoreError::Corrupt(_) => 6,
            StoreError::Io(_) => 7,
            StoreError::OverBound(_) => 8,
            StoreError::MonitorOverBound(_) => 9,
            StoreError::AlertInconsistent => 10,
        }
    }

    /// One made-up error of each variant, with the status, the body's code
    /// and message, and whether the daemon logs it.
    fn every_store_error() -> Vec<(StoreError, StatusCode, &'static str, &'static str, bool)> {
        use StatusCode as S;
        vec![
            (
                StoreError::Sqlx(sqlx::Error::PoolTimedOut),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: database error: pool timed out while waiting for an open connection",
                true,
            ),
            (
                StoreError::Migrate(sqlx::migrate::MigrateError::VersionMissing(7)),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: migration error: migration 7 was previously applied but is missing in the resolved migrations",
                true,
            ),
            (
                StoreError::DuplicateRepoPath,
                S::CONFLICT,
                "repo_exists",
                "store: a repo with this path already exists",
                false,
            ),
            (
                StoreError::Conflict("made up".to_owned()),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: conflict: made up",
                true,
            ),
            (
                StoreError::BadCursor,
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: malformed items cursor",
                true,
            ),
            (
                StoreError::BadQuery("made up"),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: the resource's fields do not allow this listing: made up",
                true,
            ),
            (
                StoreError::Corrupt("made up".to_owned()),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: corrupt stored value: made up",
                true,
            ),
            (
                StoreError::Io(std::io::Error::other("made up")),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: database file: made up",
                true,
            ),
            (
                StoreError::OverBound("made up"),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: an action run's made up is over its bound, so it is not stored",
                true,
            ),
            (
                StoreError::MonitorOverBound("made up"),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: a monitor's or an alert's made up is over its bound, so it is not stored",
                true,
            ),
            (
                StoreError::AlertInconsistent,
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "store: an alert's phase and state disagree, so it is not stored",
                true,
            ),
        ]
    }

    /// The answer to a store error, directly or as the agents' service's
    /// `Store` error: the two say the same.
    fn answers(error: StoreError, through_service: bool) -> ApiError {
        if through_service {
            ApiError::from(ServiceError::Store(error))
        } else {
            ApiError::from(error)
        }
    }

    #[tokio::test]
    async fn each_store_error_answers_its_status_and_body_and_a_server_error_is_logged() {
        let cases = every_store_error();
        let mut seen: Vec<usize> = cases.iter().map(|(e, ..)| store_ordinal(e)).collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..STORE_ERRORS).collect::<Vec<_>>(), "one of each");
        let cases = cases.into_iter().chain(every_store_error()).zip(
            [false; STORE_ERRORS]
                .into_iter()
                .chain([true; STORE_ERRORS]),
        );
        for ((error, status, code, message, logged), through_service) in cases {
            let (log, _capturing) = Log::capture();
            let answer = answers(error, through_service).into_response();
            assert_eq!(answer.status(), status, "{message}");
            let body = answer.into_body().collect().await.unwrap().to_bytes();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                body,
                serde_json::json!({"error": code, "message": message}),
                "{message}"
            );
            let lines = log.lines("request failed");
            if logged {
                assert_eq!(lines.len(), 1, "{message}: {lines:?}");
                assert!(
                    lines[0].contains(&format!("request failed: {message}")),
                    "{}",
                    lines[0]
                );
            } else {
                assert!(lines.is_empty(), "{message}: {lines:?}");
            }
        }
    }
}
