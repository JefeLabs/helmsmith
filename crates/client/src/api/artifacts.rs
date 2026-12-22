//! Artifact endpoints.

use helmsmith_protocol::artifacts::{Artifact, Artifacts, ArtifactsQuery};
use helmsmith_protocol::ids::ArtifactId;

use super::Client;
use crate::error::ClientError;

/// The most an artifact's file answer is read: a file's limit, as a `usize`.
pub const FILE_ANSWER_MAX: usize = 64 * 1024 * 1024;

impl Client {
    /// The artifacts of an intent or of a group, newest first, each without
    /// its body or its files' bytes: [`Client::artifact`] reads a body.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 422 `invalid` (not exactly one of
    /// intent and group), 503 `artifacts_unavailable`, or the client's own.
    pub async fn artifacts(&self, query: &ArtifactsQuery) -> Result<Artifacts, ClientError> {
        let intent = query.intent.map(|id| id.to_string());
        let group = query.group.map(|id| id.to_string());
        let mut params = Vec::new();
        if let Some(intent) = &intent {
            params.push(("intent", intent.as_str()));
        }
        if let Some(group) = &group {
            params.push(("group", group.as_str()));
        }
        let url = self.segments_url("/v1/artifacts", &[], &params)?;
        self.fetch_read(self.http.get(url)).await
    }

    /// One artifact, with its body.
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `artifact_not_found`, 503
    /// `artifacts_unavailable`, or the client's own.
    pub async fn artifact(&self, id: ArtifactId) -> Result<Artifact, ClientError> {
        let id = id.to_string();
        let url = self.segments_url("/v1/artifacts", &[&id], &[])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// One file of an artifact, its bytes, at most [`FILE_ANSWER_MAX`].
    ///
    /// # Errors
    /// `ClientError` with the daemon's 404 `artifact_not_found` or
    /// `file_not_found`, 503 `artifacts_unavailable`, `ResponseTooLarge`, or
    /// the client's own.
    pub async fn artifact_file(&self, id: ArtifactId, name: &str) -> Result<Vec<u8>, ClientError> {
        let id = id.to_string();
        let url = self.segments_url("/v1/artifacts", &[&id, "files", name], &[])?;
        self.fetch_bytes(self.http.get(url), FILE_ANSWER_MAX).await
    }
}
