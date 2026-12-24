//! The routines' routes: list, make, change, delete, pause and resume a
//! routine, mark it or the history seen, read its runs, check a schedule,
//! read a range's schedule, run it now (or preview the run) and cancel a
//! run waiting to start.
//!
//! Every change runs detached, so a client that gives up never ends one
//! midway. A refusal is a `RoutineErrorBody`: its code, its sentence and,
//! for a routine that cannot be saved, its field. These handlers log only a
//! store failure, by its class: a refusal's sentence can quote a label or a
//! zone.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use helmsmith_kernel::http::{
    once, path_id, query_pairs, whole_number, ApiBytes, ApiError, ApiPath, MAX_OPERATION_BODY_BYTES,
};
use helmsmith_kernel::tasks::{DetachedError, TaskScope};
use helmsmith_protocol::ids::{RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{
    EnabledRequest, Routine, RoutineErrorBody, RoutineField, RoutineRun, RoutineRunsPage,
    RoutineWork, Routines, RunNowAnswer, RunNowRequest, RunsSeenRequest, SaveRoutine,
    ScheduleCheck, ScheduleCheckRequest, ScheduleDays, ScheduleRequest, ScheduleSpan, MAX_ROUTINES,
};
use serde::de::DeserializeOwned;

use crate::error::RoutineError;
use crate::service::RoutineService;

const NOT_A_ROUTINE: &str = "the body is not a routine: it has a key a routine does not take, \
                             or lacks or mistypes one it needs";
const NOT_ENABLED: &str = "the body is not a pause or a resume: it needs enabled, true or false";
const NOT_RUNS_SEEN: &str = "the body is not a time the history was seen: it needs until";
const NOT_A_CHECK: &str = "the body is not a schedule to check: it needs a schedule";
const UNAVAILABLE: &str = "routines are not available on this runtime";
const NEWER: &str = "This routine was made by a newer Helmsmith. Update this app to change it.";
const STORE_FAILED: &str = "the routines could not be read or written";
const UNKNOWN_QUERY_KEY: &str = "a routine's runs take only before and limit";
const NOT_HELD: &str = "Only a run waiting to start can be cancelled.";
const NOT_STARTS: &str = "the body is not a range: it needs starts, a list of times";
const NOT_A_RUN_NOW: &str = "the body is not a run: it takes only preview, true or false";

/// What the routines' routes use.
#[derive(Clone)]
pub struct RoutineRoutes {
    /// `None` where the service could not open: every route answers
    /// `503 routines_unavailable`.
    pub routines: Option<RoutineService>,
    pub tasks: TaskScope,
}

/// The routines' routes.
pub fn routes(state: RoutineRoutes) -> Router {
    Router::new()
        // A routine's body is at most 128 KiB: inside the router's 1 MiB
        // limit, so it replaces it for the routes that take one.
        .route(
            "/v1/routines",
            get(list_routines)
                .post(create_routine)
                .layer(DefaultBodyLimit::max(MAX_OPERATION_BODY_BYTES)),
        )
        .route("/v1/routines/runs-seen", post(runs_seen))
        .route("/v1/routines/check-schedule", post(check_schedule))
        .route("/v1/routines/schedule", post(routine_schedule))
        .route("/v1/routines/schedule/days", post(routine_schedule_days))
        .route(
            "/v1/routines/{id}",
            put(update_routine)
                .delete(delete_routine)
                .layer(DefaultBodyLimit::max(MAX_OPERATION_BODY_BYTES)),
        )
        .route("/v1/routines/{id}/enabled", post(set_enabled))
        .route("/v1/routines/{id}/seen", post(routine_seen))
        .route("/v1/routines/{id}/runs", get(routine_runs))
        .route("/v1/routines/{id}/work", get(routine_work))
        .route("/v1/routines/{id}/run", post(run_routine))
        .route("/v1/routines/{id}/runs/{run}/cancel", post(cancel_run))
        .with_state(state)
}

/// A refusal of a routines' route, answered as a `RoutineErrorBody`.
#[derive(Debug)]
pub struct Refusal {
    status: StatusCode,
    body: RoutineErrorBody,
}

impl Refusal {
    fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Refusal {
        Refusal {
            status,
            body: RoutineErrorBody {
                error: code.to_owned(),
                message: message.into(),
                field: None,
            },
        }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

impl From<ApiError> for Refusal {
    fn from(e: ApiError) -> Refusal {
        Refusal::new(e.status, &e.code, e.message)
    }
}

impl From<RoutineError> for Refusal {
    fn from(e: RoutineError) -> Refusal {
        use StatusCode as S;
        let with_field = |status, code: &str, field, message| Refusal {
            status,
            body: RoutineErrorBody {
                error: code.to_owned(),
                message,
                field: Some(field),
            },
        };
        match e {
            RoutineError::Bad { field, message } => {
                with_field(S::UNPROCESSABLE_ENTITY, "bad_routine", field, message)
            }
            RoutineError::BadSchedule(problem) => with_field(
                S::UNPROCESSABLE_ENTITY,
                "bad_schedule",
                problem.field,
                problem.message,
            ),
            RoutineError::NotFound => {
                Refusal::new(S::NOT_FOUND, "routine_not_found", "no such routine")
            }
            RoutineError::RunNotFound => {
                Refusal::new(S::NOT_FOUND, "run_not_found", "no such run of this routine")
            }
            RoutineError::Newer => Refusal::new(S::CONFLICT, "routine_newer", NEWER),
            RoutineError::Full => Refusal::new(
                S::CONFLICT,
                "routines_full",
                format!("This runtime keeps at most {MAX_ROUTINES} routines."),
            ),
            RoutineError::RunNotHeld => Refusal::new(S::CONFLICT, "run_not_held", NOT_HELD),
            RoutineError::Working(message) => Refusal::new(S::CONFLICT, "routine_working", message),
            RoutineError::Cap { message, own: true } => {
                with_field(S::CONFLICT, "routine_cap", RoutineField::RunsADay, message)
            }
            RoutineError::Cap {
                message,
                own: false,
            } => Refusal::new(S::CONFLICT, "routine_cap", message),
            RoutineError::RunsUnavailable => {
                Refusal::new(S::SERVICE_UNAVAILABLE, "routines_unavailable", UNAVAILABLE)
            }
            RoutineError::WorkTooLong => Refusal::new(
                S::SERVICE_UNAVAILABLE,
                "routines_unavailable",
                "Couldn't read the runs' work in time. Try again in a moment.",
            ),
            RoutineError::BadStarts(sentence) => {
                Refusal::new(S::BAD_REQUEST, "bad_request", sentence)
            }
            RoutineError::ScheduleReadSlow => Refusal::new(
                S::SERVICE_UNAVAILABLE,
                "routines_unavailable",
                "Couldn't read the routines' times in time. Try again in a moment.",
            ),
            RoutineError::Store(store) => {
                tracing::error!(
                    reason = %store.class(),
                    "a request on routines failed in the store"
                );
                Refusal::new(S::INTERNAL_SERVER_ERROR, "store_error", STORE_FAILED)
            }
        }
    }
}

impl IntoResponse for RoutineError {
    fn into_response(self) -> Response {
        Refusal::from(self).into_response()
    }
}

fn service(s: &RoutineRoutes) -> Result<RoutineService, Refusal> {
    s.routines.clone().ok_or_else(|| {
        Refusal::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "routines_unavailable",
            UNAVAILABLE,
        )
    })
}

/// `body` as a `T`, or `400 code` with `sentence`.
fn body_of<T: DeserializeOwned>(body: &Bytes, code: &str, sentence: &str) -> Result<T, Refusal> {
    serde_json::from_slice(body).map_err(|_| Refusal::new(StatusCode::BAD_REQUEST, code, sentence))
}

fn routine_id(raw: &str) -> Result<RoutineId, Refusal> {
    Ok(path_id(raw, "routine")?)
}

/// Runs a change on the routes' tasks, so a dropped request cannot cancel
/// it.
async fn detached<T, F>(tasks: &TaskScope, change: F) -> Result<T, Refusal>
where
    T: Send + 'static,
    F: std::future::Future<Output = Result<T, RoutineError>> + Send + 'static,
{
    match tasks.run_detached(change).await {
        Ok(done) => Ok(done),
        Err(DetachedError::Service(e)) => Err(e.into()),
        Err(DetachedError::Panicked | DetachedError::Cancelled) => Err(Refusal::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal error",
        )),
    }
}

/// `GET /v1/routines`.
async fn list_routines(State(s): State<RoutineRoutes>) -> Result<Json<Routines>, Refusal> {
    Ok(Json(service(&s)?.list().await?))
}

/// `POST /v1/routines`.
async fn create_routine(
    State(s): State<RoutineRoutes>,
    body: Result<ApiBytes, ApiError>,
) -> Result<(StatusCode, Json<Routine>), Refusal> {
    let routines = service(&s)?;
    let ApiBytes(body) = body?;
    let save: SaveRoutine = body_of(&body, "bad_routine", NOT_A_ROUTINE)?;
    let made = detached(&s.tasks, async move { routines.create(save).await }).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// `PUT /v1/routines/{id}`.
async fn update_routine(
    State(s): State<RoutineRoutes>,
    ApiPath(id): ApiPath<String>,
    body: Result<ApiBytes, ApiError>,
) -> Result<Json<Routine>, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    let ApiBytes(body) = body?;
    let save: SaveRoutine = body_of(&body, "bad_routine", NOT_A_ROUTINE)?;
    let changed = detached(&s.tasks, async move { routines.update(id, save).await }).await?;
    Ok(Json(changed))
}

/// `DELETE /v1/routines/{id}`.
async fn delete_routine(
    State(s): State<RoutineRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    detached(&s.tasks, async move { routines.delete(id).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/routines/{id}/enabled`: pause or resume.
async fn set_enabled(
    State(s): State<RoutineRoutes>,
    ApiPath(id): ApiPath<String>,
    body: Result<ApiBytes, ApiError>,
) -> Result<Json<Routine>, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    let ApiBytes(body) = body?;
    let request: EnabledRequest = body_of(&body, "bad_request", NOT_ENABLED)?;
    let routine = detached(&s.tasks, async move {
        routines.set_enabled(id, request.enabled).await
    })
    .await?;
    Ok(Json(routine))
}

/// `POST /v1/routines/{id}/seen`: a person opened the routine.
async fn routine_seen(
    State(s): State<RoutineRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    detached(&s.tasks, async move { routines.seen(id).await }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/routines/{id}/runs?before=&limit=`: newest first.
async fn routine_runs(
    State(s): State<RoutineRoutes>,
    ApiPath(id): ApiPath<String>,
    uri: Uri,
) -> Result<Json<RoutineRunsPage>, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    let mut before: Option<RoutineRunId> = None;
    let mut limit: Option<u32> = None;
    for (key, value) in query_pairs(&uri, "")? {
        match key.as_str() {
            "before" => once(&mut before, path_id(&value, "run")?)?,
            "limit" => once(&mut limit, whole_number(&value)?)?,
            _ => {
                return Err(Refusal::new(
                    StatusCode::BAD_REQUEST,
                    "bad_request",
                    UNKNOWN_QUERY_KEY,
                ))
            }
        }
    }
    Ok(Json(routines.runs(id, before, limit.unwrap_or(0)).await?))
}

/// `GET /v1/routines/{id}/work`: which of its runs have work not yet pushed
/// or merged; ids, times and counts only.
async fn routine_work(
    State(s): State<RoutineRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<RoutineWork>, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    Ok(Json(routines.work(id).await?))
}

/// `POST /v1/routines/runs-seen`: History was opened.
async fn runs_seen(
    State(s): State<RoutineRoutes>,
    body: Result<ApiBytes, ApiError>,
) -> Result<StatusCode, Refusal> {
    let routines = service(&s)?;
    let ApiBytes(body) = body?;
    let request: RunsSeenRequest = body_of(&body, "bad_request", NOT_RUNS_SEEN)?;
    detached(
        &s.tasks,
        async move { routines.runs_seen(request.until).await },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/routines/check-schedule`: the problem is in the body, never a
/// 422.
async fn check_schedule(
    State(s): State<RoutineRoutes>,
    body: Result<ApiBytes, ApiError>,
) -> Result<Json<ScheduleCheck>, Refusal> {
    let routines = service(&s)?;
    let ApiBytes(body) = body?;
    let request: ScheduleCheckRequest = body_of(&body, "bad_request", NOT_A_CHECK)?;
    Ok(Json(routines.check_schedule(request).await?))
}

/// `POST /v1/routines/schedule`: a week's due times, runs and days' facts.
async fn routine_schedule(
    State(s): State<RoutineRoutes>,
    body: Result<ApiBytes, ApiError>,
) -> Result<Json<ScheduleSpan>, Refusal> {
    let routines = service(&s)?;
    let ApiBytes(body) = body?;
    let request: ScheduleRequest = body_of(&body, "bad_request", NOT_STARTS)?;
    Ok(Json(routines.schedule_span(request.starts).await?))
}

/// `POST /v1/routines/schedule/days`: a month's days' facts.
async fn routine_schedule_days(
    State(s): State<RoutineRoutes>,
    body: Result<ApiBytes, ApiError>,
) -> Result<Json<ScheduleDays>, Refusal> {
    let routines = service(&s)?;
    let ApiBytes(body) = body?;
    let request: ScheduleRequest = body_of(&body, "bad_request", NOT_STARTS)?;
    Ok(Json(routines.schedule_days(request.starts).await?))
}

/// `POST /v1/routines/{id}/run`: a preview (`preview: true`) or a run now.
async fn run_routine(
    State(s): State<RoutineRoutes>,
    ApiPath(id): ApiPath<String>,
    body: Result<ApiBytes, ApiError>,
) -> Result<Json<RunNowAnswer>, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    let ApiBytes(body) = body?;
    let request: RunNowRequest = if body.is_empty() {
        RunNowRequest::default()
    } else {
        body_of(&body, "bad_request", NOT_A_RUN_NOW)?
    };
    if request.preview {
        let preview = routines.preview_run(id).await?;
        return Ok(Json(RunNowAnswer {
            preview: Some(preview),
            run: None,
        }));
    }
    let run = detached(&s.tasks, async move { routines.run_now(id).await }).await?;
    Ok(Json(RunNowAnswer {
        preview: None,
        run: Some(run),
    }))
}

/// `POST /v1/routines/{id}/runs/{run}/cancel`: a run waiting to start ends.
async fn cancel_run(
    State(s): State<RoutineRoutes>,
    ApiPath((id, run)): ApiPath<(String, String)>,
) -> Result<Json<RoutineRun>, Refusal> {
    let routines = service(&s)?;
    let id = routine_id(&id)?;
    let run: RoutineRunId = path_id(&run, "run")?;
    let cancelled = detached(&s.tasks, async move { routines.cancel_run(id, run).await }).await?;
    Ok(Json(cancelled))
}
