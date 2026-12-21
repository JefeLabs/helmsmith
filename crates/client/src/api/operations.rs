//! A daemon's prompt-based operations, their calls, and the caps' defaults.

use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallTarget, NewPromptOperation, OperationCall, OperationCallRequest,
    OperationCallsQuery, OperationCaps, PromptOperation,
};

use super::Client;
use crate::error::ClientError;

const OPERATIONS: &str = "/v1/prompt-operations";
const CAPS: &str = "/v1/settings/operation-caps";

/// A call's body.
fn call_body(
    target: &CallTarget,
    repository: Option<RepoId>,
    preview: bool,
) -> OperationCallRequest {
    OperationCallRequest {
        target: target.clone(),
        repository,
        preview,
    }
}

impl Client {
    /// The daemon's operations: a person's own, then each enabled plugin's.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code.
    pub async fn prompt_operations(&self) -> Result<Vec<PromptOperation>, ClientError> {
        self.fetch_read(self.http.get(self.url(OPERATIONS))).await
    }

    /// Operation `id`: a plugin's (`tickets:summarize`) or a person's.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code; and [`ClientError::InvalidPathSegment`] for an
    /// empty, `.` or `..` id.
    pub async fn prompt_operation(&self, id: &str) -> Result<PromptOperation, ClientError> {
        let url = self.segments_url(OPERATIONS, &[id], &[])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// Makes a person's operation.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code.
    pub async fn create_prompt_operation(
        &self,
        new: &NewPromptOperation,
    ) -> Result<PromptOperation, ClientError> {
        self.fetch_mutation(self.http.post(self.url(OPERATIONS)).json(new))
            .await
    }

    /// Replaces a person's operation `id`; a plugin's is not edited.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code; and [`ClientError::InvalidPathSegment`] for an
    /// empty, `.` or `..` id.
    pub async fn update_prompt_operation(
        &self,
        id: &str,
        new: &NewPromptOperation,
    ) -> Result<PromptOperation, ClientError> {
        let url = self.segments_url(OPERATIONS, &[id], &[])?;
        self.fetch_mutation(self.http.put(url).json(new)).await
    }

    /// Removes a person's operation `id`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code; and [`ClientError::InvalidPathSegment`] for an
    /// empty, `.` or `..` id.
    pub async fn delete_prompt_operation(&self, id: &str) -> Result<(), ClientError> {
        let url = self.segments_url(OPERATIONS, &[id], &[])?;
        self.send_mutation(self.http.delete(url)).await
    }

    /// `preview: true`: the message and the counts; nothing is started.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code; and [`ClientError::InvalidPathSegment`] for an
    /// empty, `.` or `..` id.
    pub async fn preview_prompt_operation(
        &self,
        id: &str,
        target: &CallTarget,
        repository: Option<RepoId>,
    ) -> Result<CallPreview, ClientError> {
        let url = self.segments_url(OPERATIONS, &[id, "calls"], &[])?;
        let body = call_body(target, repository, true);
        self.fetch_mutation(self.http.post(url).json(&body)).await
    }

    /// Starts the call: the agent or the intent it made. Waited for as an
    /// agent's making is, since a container agent's clone can take minutes.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code; and [`ClientError::InvalidPathSegment`] for an
    /// empty, `.` or `..` id.
    pub async fn call_prompt_operation(
        &self,
        id: &str,
        target: &CallTarget,
        repository: Option<RepoId>,
    ) -> Result<OperationCall, ClientError> {
        let url = self.segments_url(OPERATIONS, &[id, "calls"], &[])?;
        let body = call_body(target, repository, false);
        self.fetch_long_op(self.http.post(url).json(&body)).await
    }

    /// The calls `q` names, newest first.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code.
    pub async fn operation_calls(
        &self,
        q: &OperationCallsQuery,
    ) -> Result<Vec<OperationCall>, ClientError> {
        let mut url = self.parse_url("/v1/operation-calls")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(agent) = q.agent {
                pairs.append_pair("agent", &agent.to_string());
            }
            if let Some(alert) = q.alert {
                pairs.append_pair("alert", &alert.to_string());
            }
            if let Some(monitor) = &q.monitor {
                pairs.append_pair("monitor", monitor);
            }
            if let Some(limit) = q.limit {
                pairs.append_pair("limit", &limit.to_string());
            }
        }
        self.fetch_read(self.http.get(url)).await
    }

    /// The caps' defaults of this daemon.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code.
    pub async fn operation_caps(&self) -> Result<OperationCaps, ClientError> {
        self.fetch_read(self.http.get(self.url(CAPS))).await
    }

    /// Replaces the caps' defaults; the answer is what is now stored.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code.
    pub async fn set_operation_caps(
        &self,
        caps: &OperationCaps,
    ) -> Result<OperationCaps, ClientError> {
        self.fetch_mutation(self.http.put(self.url(CAPS)).json(caps))
            .await
    }
}
