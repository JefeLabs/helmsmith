use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_kernel::http::{detached, json_body, ApiBytes, ApiError};
use helmsmith_kernel::mask::Masker;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::skill_packs::{
    FetchSkillPacksRequest, PackTags, PackTagsRequest, PutSkillPacksRequest, SkillCatalog,
    SkillPacks,
};

use crate::SkillPacksService;

// ----------------------------------------------------------- skill packs
//
// A change runs detached, as every route that changes something: a client
// that gives up must not end a write midway. A refusal answers the service's
// code and sentence; a body that is not the request's JSON answers the
// daemon's usual `bad_request`.

/// What masks the skill packs' answers: the runtime gives it.
#[async_trait]
pub trait SkillTextMask: Send + Sync {
    /// The masker of the runtime's Claude Code agent environment, asked
    /// afresh each time.
    ///
    /// # Errors
    ///
    /// The agent service's refusal, as its routes answer it (409
    /// `agent_env_unresolved` or `program_held`). Never a masker of an
    /// empty environment in its place.
    async fn masker(&self) -> Result<Masker, ApiError>;

    /// `read`, a file's start (all of it when `whole`), masked whole with
    /// `masker`, then cut as an agent's document is.
    fn text(&self, read: &[u8], whole: bool, masker: &Masker) -> FileText;
}

/// What the skill packs' routes use.
#[derive(Clone)]
pub struct SkillPackRoutes {
    /// `None` where the service could not open: every route answers
    /// `503 skill_packs_unavailable`.
    pub skill_packs: Option<SkillPacksService>,
    pub tasks: TaskScope,
    /// `None`: the catalogue answers no descriptions.
    pub mask: Option<Arc<dyn SkillTextMask>>,
    /// The most time a read of what the packs hold takes, its masker and
    /// its reads of the packs' files included.
    pub limit: Duration,
}

/// The skill packs' routes.
pub fn routes(state: SkillPackRoutes) -> Router {
    Router::new()
        .route("/v1/skill-packs", get(get_skill_packs).put(put_skill_packs))
        .route("/v1/skill-packs/fetch", post(answer_skill_packs))
        .route("/v1/skill-packs/tags", post(skill_pack_tags))
        .route("/v1/skill-packs/skills", get(skill_catalog))
        .with_state(state)
}

/// The refusal of a read of what the packs hold that took longer than its
/// limit.
fn timed_out() -> ApiError {
    ApiError::new(
        StatusCode::GATEWAY_TIMEOUT,
        "skill_packs_timeout",
        "Reading the skill packs took too long.",
    )
}

/// Every pack of the list with what it holds, within the routes' limit.
/// Its descriptions are masked with the runtime's Claude Code agent
/// environment, asked now; when that does not resolve, or there is no mask,
/// it answers no descriptions, never unmasked ones.
async fn skill_catalog(State(s): State<SkillPackRoutes>) -> Result<Json<SkillCatalog>, ApiError> {
    let skill_packs = service(&s)?;
    let work = async {
        let masker = match &s.mask {
            Some(mask) => mask.masker().await.ok(),
            None => None,
        };
        skill_packs.catalog(masker.as_ref()).await
    };
    let catalog = tokio::time::timeout(s.limit, work)
        .await
        .map_err(|_| timed_out())?;
    let skills: usize = catalog.packs.iter().map(|p| p.skills.len()).sum();
    tracing::debug!(packs = catalog.packs.len(), skills, "skill catalogue read");
    Ok(Json(catalog))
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

/// The person's answer to the fetch question; a fetch runs after the
/// answer, which comes at once.
async fn answer_skill_packs(
    State(s): State<SkillPackRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<SkillPacks>, ApiError> {
    let skill_packs = service(&s)?;
    let request: FetchSkillPacksRequest = json_body(&body)?;
    detached(&s.tasks, async move { skill_packs.answer(request).await })
        .await
        .map(Json)
}

/// A pack repository's tags, read within the service's bound.
async fn skill_pack_tags(
    State(s): State<SkillPackRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<PackTags>, ApiError> {
    let skill_packs = service(&s)?;
    let PackTagsRequest { address } = json_body(&body)?;
    detached(&s.tasks, async move { skill_packs.tags(&address).await })
        .await
        .map(Json)
}
