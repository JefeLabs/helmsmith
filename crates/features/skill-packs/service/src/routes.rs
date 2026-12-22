use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use helmsmith_kernel::http::{detached, json_body, ApiBytes, ApiError};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::skill_packs::{PutSkillPacksRequest, SkillPacks};

use crate::SkillPacksService;

// ----------------------------------------------------------- skill packs
//
// A change runs detached, as every route that changes something: a client
// that gives up must not end a write midway. A refusal answers the service's
// code and sentence; a body that is not the request's JSON answers the
// daemon's usual `bad_request`.

/// What the skill packs' routes use.
#[derive(Clone)]
pub struct SkillPackRoutes {
    /// `None` where the service could not open: every route answers
    /// `503 skill_packs_unavailable`.
    pub skill_packs: Option<SkillPacksService>,
    pub tasks: TaskScope,
}

/// The skill packs' routes.
pub fn routes(state: SkillPackRoutes) -> Router {
    Router::new()
        .route("/v1/skill-packs", get(get_skill_packs).put(put_skill_packs))
        .with_state(state)
}

fn service(s: &SkillPackRoutes) -> Result<SkillPacksService, ApiError> {
    s.skill_packs.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "skill_packs_unavailable",
            "The skill packs could not be read on this runtime.",
        )
    })
}

async fn get_skill_packs(State(s): State<SkillPackRoutes>) -> Result<Json<SkillPacks>, ApiError> {
    Ok(Json(service(&s)?.list().await))
}

async fn put_skill_packs(
    State(s): State<SkillPackRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<SkillPacks>, ApiError> {
    let skill_packs = service(&s)?;
    let PutSkillPacksRequest { packs } = json_body(&body)?;
    detached(&s.tasks, async move { skill_packs.put(packs).await })
        .await
        .map(Json)
}
