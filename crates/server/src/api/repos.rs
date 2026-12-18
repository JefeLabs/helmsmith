use super::*;

pub(super) async fn add_repo(
    State(s): State<AppState>,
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
    let svc = s.service;
    detached(&s.tasks, async move { svc.add_repo(&path, choice).await })
        .await
        .map(Json)
}

/// The refusal of a `clone_from` that comes with any choice but `clone`.
pub(super) const CLONE_FROM_WITHOUT_CLONE: &str = "clone_from is taken only with the choice clone.";

pub(super) async fn list_repos(State(s): State<AppState>) -> Result<Json<Vec<Repo>>, ApiError> {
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
    State(s): State<AppState>,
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
        crate::repo_identity::repo_match(&s.store, &repository.to_lowercase(), &branch).await?;
    Ok(Json(found))
}
