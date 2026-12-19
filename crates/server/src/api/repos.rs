use axum::extract::State;
use axum::http::Uri;
use axum::routing::{get, post};
use axum::{Json, Router};
use helmsmith_protocol::agent::{AddRepoRequest, Repo, RepoMatchQuery};

use super::hosts::{add_clone, RepositoryRoutes};
use super::http::{detached, json_body, match_param, ApiBytes, ApiError};
use crate::service::ServiceError;
use crate::store::repos::RepoRows;

/// The repositories' own routes.
pub fn routes(state: RepositoryRoutes) -> Router {
    Router::new()
        .route("/v1/repos", post(add_repo).get(list_repos))
        .route("/v1/repos/match", get(repo_match))
        .with_state(state)
}

pub(super) async fn add_repo(
    State(s): State<RepositoryRoutes>,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Repo>, ApiError> {
    let AddRepoRequest {
        path,
        source_control,
        clone_from,
    } = json_body(&body)?;
    let choice = source_control.unwrap_or_default();
    if choice == helmsmith_protocol::agent::AddSourceControl::Clone {
        return add_clone(s, path, clone_from).await;
    }
    if clone_from.is_some() {
        return Err(ApiError::bad_request(CLONE_FROM_WITHOUT_CLONE));
    }
    let coord = s.repo_coord;
    detached(&s.tasks, async move {
        coord
            .add_repo(&path, choice)
            .await
            .map_err(ServiceError::from)
    })
    .await
    .map(Json)
}

/// The refusal of a `clone_from` that comes with any choice but `clone`.
pub(super) const CLONE_FROM_WITHOUT_CLONE: &str = "clone_from is taken only with the choice clone.";

pub(super) async fn list_repos(
    State(s): State<RepositoryRoutes>,
) -> Result<Json<Vec<Repo>>, ApiError> {
    Ok(Json(s.store.list_repos().await?))
}

/// The refusal of a match query that cannot be read (a parameter given
/// twice): fixed, since a parser's message can quote what it read.
pub(super) const MATCH_QUERY: &str = "the query must be repository=<identity>&branch=<name>";

/// Whether a source repository of this daemon is the record's
/// `repository` (its identity, compared in lower case as an intent from a
/// record compares it) and has the record's `branch` as a local branch
/// ([`crate::repo_identity::repo_match`]). Both values come from a record a
/// stranger may have written: each is required and bounded, a refusal names
/// the parameter and never its value, and neither is logged. It reads, and
/// fetches nothing.
pub(super) async fn repo_match(
    State(s): State<RepositoryRoutes>,
    uri: Uri,
) -> Result<Json<helmsmith_protocol::agent::RepoMatch>, ApiError> {
    let RepoMatchQuery { repository, branch } = axum::extract::Query::try_from_uri(&uri)
        .map(|q| q.0)
        .map_err(|_| ApiError::bad_request(MATCH_QUERY))?;
    let repository = match_param(
        repository,
        "repository",
        helmsmith_protocol::agent::MAX_REPOSITORY_BYTES,
    )?;
    let branch = match_param(
        branch,
        "branch",
        helmsmith_protocol::agent::MAX_BRANCH_BYTES,
    )?;
    let found =
        crate::repo_identity::repo_match(s.store.list_repos(), &repository.to_lowercase(), &branch)
            .await?;
    Ok(Json(found))
}
