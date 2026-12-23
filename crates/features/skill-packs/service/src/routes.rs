use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_kernel::http::{detached, json_body, once, query_pairs, ApiBytes, ApiError};
use helmsmith_kernel::mask::Masker;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::skill_packs::{
    FetchSkillPacksRequest, PackTags, PackTagsRequest, PutSkillPacksRequest, SkillCatalog,
    SkillPacks,
};

use crate::{SkillFileStart, SkillPacksService};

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
    /// `None`: the catalogue answers no descriptions, and a skill's text
    /// `503 skill_packs_unavailable`.
    pub mask: Option<Arc<dyn SkillTextMask>>,
    /// The most time a read of what the packs hold, or of a skill's text,
    /// takes, its masker and its reads of the packs' files included.
    pub limit: Duration,
}

/// The skill packs' routes.
pub fn routes(state: SkillPackRoutes) -> Router {
    Router::new()
        .route("/v1/skill-packs", get(get_skill_packs).put(put_skill_packs))
        .route("/v1/skill-packs/fetch", post(answer_skill_packs))
        .route("/v1/skill-packs/tags", post(skill_pack_tags))
        .route("/v1/skill-packs/skills", get(skill_catalog))
        .route("/v1/skill-packs/skill-text", get(skill_text))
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
    s.skill_packs.clone().ok_or_else(unavailable)
}

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "skill_packs_unavailable",
        "The skill packs could not be read on this runtime.",
    )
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

/// `GET /v1/skill-packs/skill-text?pack=<pack>&skill=<name>`: one listed
/// skill's `SKILL.md`, each value of the runtime's Claude Code agent
/// environment masked in it, then cut as an agent's document is; or a
/// binary file's size. Each key is given once. The masker is asked first:
/// its refusal is answered as it is, and no file is read. A pack that is not
/// on and fetched here, or a skill it does not list, is `404
/// skill_not_found`. No log line holds the query, the text or a path.
async fn skill_text(
    State(s): State<SkillPackRoutes>,
    uri: Uri,
) -> Result<Json<FileText>, ApiError> {
    let skill_packs = service(&s)?;
    let (pack, skill) = skill_query(&uri)?;
    let mask = s.mask.clone().ok_or_else(unavailable)?;
    let work = async move {
        let masker = mask.masker().await?;
        let start =
            tokio::task::spawn_blocking(move || skill_packs.skill_file_start(&pack, &skill))
                .await
                .map_err(|_| {
                    ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal",
                        "The skill's text could not be read.",
                    )
                })?;
        match start {
            None => Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "skill_not_found",
                "This skill is not in a skill pack fetched on this runtime.",
            )),
            Some(SkillFileStart::Binary { size }) => Ok(FileText::Binary { size }),
            Some(SkillFileStart::Text { read, whole }) => Ok(mask.text(&read, whole, &masker)),
        }
    };
    let answer = match tokio::time::timeout(s.limit, work).await {
        Ok(answer) => answer,
        Err(_) => Err(timed_out()),
    };
    answer
        .map(Json)
        .inspect_err(|e| tracing::debug!(code = %e.code, "skill text refused"))
}

/// The pack and the skill a text read names, each given once.
fn skill_query(uri: &Uri) -> Result<(String, String), ApiError> {
    let (mut pack, mut skill) = (None, None);
    for (key, value) in query_pairs(uri, "")? {
        match key.as_str() {
            "pack" => once(&mut pack, value)?,
            "skill" => once(&mut skill, value)?,
            _ => {}
        }
    }
    match (pack, skill) {
        (Some(pack), Some(skill)) => Ok((pack, skill)),
        _ => Err(ApiError::bad_request("the query names a pack and a skill")),
    }
}
