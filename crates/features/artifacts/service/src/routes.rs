//! The artifacts' routes: an intent's or a group's list (headers only), one
//! artifact with its body, one file of an artifact with fixed safety
//! headers, and an upload.
//!
//! An upload is read in the handler, each file checked as it streams into
//! a staging folder; the commit then runs detached, so a client that gives
//! up never stops it midway, and a dropped request's staging folder is
//! removed with it. Any refusal refuses the whole request, since its caller
//! can act on the error.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::{Body, Bytes};
use axum::extract::multipart::{Field, MultipartError, MultipartRejection};
use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures::StreamExt;
use helmsmith_kernel::http::{detached, path_id, query, ApiError, ApiPath};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::artifacts::{
    check_manifest, shown_name, Artifact, ArtifactSource, Artifacts, ArtifactsQuery,
    CheckedManifest, FileRefusal, MadeBy, MediaClass, NewArtifact, MANIFEST_MAX_BYTES,
};
use helmsmith_protocol::ids::ArtifactId;
use tokio::io::AsyncReadExt;

use crate::{
    ArtifactHeader, ArtifactsError, ArtifactsService, Committed, IntentGroup, Owner, Staging,
};

/// The upload's limit where the service could not open: the router's own.
const NO_SERVICE_BODY_LIMIT: usize = 1024 * 1024;

/// What one read of a served file copies at most.
const SERVED_CHUNK: usize = 64 * 1024;

/// The name of the upload's first part.
const MANIFEST_PART: &str = "manifest";

/// What the artifacts' routes use.
#[derive(Clone)]
pub struct ArtifactRoutes {
    /// `None` where the service could not open: every route answers
    /// `503 artifacts_unavailable`.
    pub artifacts: Option<ArtifactsService>,
    pub tasks: TaskScope,
}

/// The artifacts' routes.
pub fn routes(state: ArtifactRoutes) -> Router {
    Router::new()
        // An upload may pass the router's 1 MiB, so its own limit replaces it.
        .route(
            "/v1/artifacts",
            get(list_artifacts)
                .post(add_artifact)
                .layer(DefaultBodyLimit::max(upload_limit(&state))),
        )
        .route("/v1/artifacts/{id}", get(one_artifact))
        .route("/v1/artifacts/{id}/files/{name}", get(artifact_file))
        .with_state(state)
}

/// The upload's body limit: the service's, else the router's own.
fn upload_limit(state: &ArtifactRoutes) -> usize {
    state
        .artifacts
        .as_ref()
        .map_or(NO_SERVICE_BODY_LIMIT, ArtifactsService::body_limit)
}

fn service(s: &ArtifactRoutes) -> Result<ArtifactsService, ApiError> {
    s.artifacts.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "artifacts_unavailable",
            "The artifacts could not be read on this runtime.",
        )
    })
}

fn bad_manifest(sentence: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "bad_manifest", sentence)
}

fn invalid(sentence: &str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid", sentence)
}

fn too_large(sentence: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large", sentence)
}

/// A failure of the multipart stream: a body past the route's limit is
/// too large; anything else is not an upload.
fn multipart_error(status: StatusCode) -> ApiError {
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        too_large("The request is larger than an artifact may be.")
    } else {
        bad_manifest("The request is not an artifact's upload.")
    }
}

async fn list_artifacts(
    State(s): State<ArtifactRoutes>,
    uri: Uri,
) -> Result<Json<Artifacts>, ApiError> {
    let artifacts = service(&s)?;
    let query: ArtifactsQuery = query(&uri)?;
    Ok(Json(artifacts.list(query).await?))
}

/// One artifact, with its body.
async fn one_artifact(
    State(s): State<ArtifactRoutes>,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Artifact>, ApiError> {
    let artifacts = service(&s)?;
    let id: ArtifactId = path_id(&id, "artifact")?;
    let artifact = artifacts
        .get(id)
        .await?
        .ok_or(ArtifactsError::NotFound("artifact_not_found"))?;
    Ok(Json(artifact))
}

/// One file's bytes, streamed. Every answer is never sniffed, runs as no
/// page, and is not cached; HTML is a download, so no artifact runs as a
/// page of the daemon's own origin.
async fn artifact_file(
    State(s): State<ArtifactRoutes>,
    ApiPath((id, name)): ApiPath<(String, String)>,
) -> Result<Response, ApiError> {
    let artifacts = service(&s)?;
    let id: ArtifactId = path_id(&id, "artifact")?;
    let (file, opened) = artifacts.open_file(id, &name).await?;
    let chunks = futures::stream::try_unfold(opened, |mut opened| async move {
        let mut chunk = vec![0; SERVED_CHUNK];
        let n = opened.read(&mut chunk).await?;
        if n == 0 {
            return Ok::<_, std::io::Error>(None);
        }
        chunk.truncate(n);
        Ok(Some((Bytes::from(chunk), opened)))
    });
    let mut response = Body::from_stream(chunks).into_response();
    let is_html = file.media.class() == MediaClass::Html;
    let content_type = if file.media.is_text() || is_html {
        format!("{}; charset=utf-8", file.media.mime())
    } else {
        file.media.mime().to_owned()
    };
    let headers = response.headers_mut();
    let fixed = |text: &'static str| HeaderValue::from_static(text);
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(file.bytes));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, fixed("nosniff"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        fixed("sandbox; default-src 'none'"),
    );
    headers.insert(header::CACHE_CONTROL, fixed("no-store"));
    if is_html {
        // The name is a checked file name: no quote, no line break.
        if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", file.name))
        {
            headers.insert(header::CONTENT_DISPOSITION, value);
        }
    }
    Ok(response)
}

/// Reads the manifest part, at most [`MANIFEST_MAX_BYTES`].
async fn read_manifest(field: &mut Field<'_>) -> Result<Vec<u8>, ApiError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field
        .chunk()
        .await
        .map_err(|e| multipart_error(e.status()))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MANIFEST_MAX_BYTES {
            return Err(bad_manifest("The manifest part is larger than 64 KiB."));
        }
    }
    Ok(bytes)
}

/// The owner of an upload: its intent, and the intent's group, which a
/// given group must be.
async fn owner_of(artifacts: &ArtifactsService, new: &NewArtifact) -> Result<Owner, ApiError> {
    let Some(intent) = new.intent else {
        return Err(invalid("Give an intent."));
    };
    let group = match artifacts.group_of(intent).await? {
        IntentGroup::Missing => return Err(invalid("No such intent.")),
        IntentGroup::NoGroup => None,
        IntentGroup::Group(group) => Some(group),
    };
    if new.group.is_some() && new.group != group {
        return Err(invalid("That group is not the intent's."));
    }
    Ok(Owner::of(Some(intent), group)?)
}

/// Streams each file part into `staging`, each named exactly as a listed
/// file, once; then checks every listed file came.
async fn read_files(
    multipart: &mut Multipart,
    checked: &CheckedManifest,
    staging: &mut Staging,
) -> Result<(), ApiError> {
    let mut sent = HashSet::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| multipart_error(e.status()))?
    {
        // The part's own file name is never read.
        let name = field.name().unwrap_or_default().to_owned();
        let shown = shown_name(&name);
        if !checked.files().contains(&name) {
            return Err(bad_manifest(format!("{shown}: not listed")));
        }
        if !sent.insert(name.clone()) {
            return Err(bad_manifest(format!("{shown}: sent twice")));
        }
        let failed: Arc<Mutex<Option<StatusCode>>> = Arc::default();
        let seen = Arc::clone(&failed);
        let chunks = field.map(move |chunk| {
            chunk.inspect_err(|e: &MultipartError| {
                *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(e.status());
            })
        });
        if let Err(why) = staging.add_stream(&name, chunks).await {
            let status = *failed.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(status) = status {
                return Err(multipart_error(status));
            }
            let sentence = format!("{shown}: {}", why.sentence());
            return Err(match why {
                FileRefusal::TooLarge | FileRefusal::ArtifactTooLarge => too_large(sentence),
                _ => bad_manifest(sentence),
            });
        }
    }
    if let Some(missing) = checked.files().iter().find(|name| !sent.contains(*name)) {
        return Err(bad_manifest(format!(
            "{}: {}",
            shown_name(missing),
            FileRefusal::Missing.sentence()
        )));
    }
    Ok(())
}

/// Adds an artifact: the `manifest` part first, then one part per listed
/// file. Its maker is the holder of the token it came with.
async fn add_artifact(
    State(s): State<ArtifactRoutes>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<Artifact>), ApiError> {
    let artifacts = service(&s)?;
    let mut multipart =
        multipart.map_err(|_| bad_manifest("The request is not an artifact's upload."))?;
    let first = multipart
        .next_field()
        .await
        .map_err(|e| multipart_error(e.status()))?;
    let Some(mut field) = first.filter(|f| f.name() == Some(MANIFEST_PART)) else {
        return Err(bad_manifest("The manifest part must come first."));
    };
    let bytes = read_manifest(&mut field).await?;
    drop(field);
    let new: NewArtifact = serde_json::from_slice(&bytes)
        .map_err(|_| bad_manifest("The manifest part is not an artifact's manifest."))?;
    let checked = check_manifest(&new.manifest, ArtifactSource::Route).map_err(bad_manifest)?;
    if let Some(refused) = checked.refused().first() {
        return Err(bad_manifest(format!("{}: {}", refused.name, refused.why)));
    }
    let owner = owner_of(&artifacts, &new).await?;
    let header = ArtifactHeader::new(
        checked.kind(),
        ArtifactSource::Route,
        checked.title(),
        checked.step().map(str::to_owned),
        checked.criterion().map(str::to_owned),
        owner,
        MadeBy {
            agent: None,
            role: None,
        },
        None,
    )?;
    let mut staging = artifacts.staging().await?;
    read_files(&mut multipart, &checked, &mut staging).await?;
    let committed = detached(
        &s.tasks,
        async move { artifacts.commit(staging, header).await },
    )
    .await?;
    match committed {
        Committed::Added(artifact) => Ok((StatusCode::CREATED, Json(artifact))),
        // A route's artifact has no key, so none is ever unchanged.
        Committed::Unchanged(_) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "io_error",
            "The artifact was not kept.",
        )),
    }
}
