//! The flows a runtime keeps: their list, a fetch of META, one flow read,
//! saved and deleted, and a flow's pull request. A flow's id goes in the
//! path as one percent-encoded segment.

use helmsmith_protocol::flow::{
    DeleteFlowRequest, FlowList, FlowPullRequest, FlowPullRequestAnswer, FlowRecord,
    SaveFlowRequest,
};

use super::Client;
use crate::error::ClientError;

impl Client {
    /// `GET /v1/flows`: the flows, by id.
    ///
    /// # Errors
    /// A [`ClientError`]: the daemon's refusal (`ClientError::Api`, its code
    /// and sentence), no answer, or an answer that could not be read.
    pub async fn flows(&self) -> Result<FlowList, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/flows"))).await
    }

    /// `POST /v1/flows/fetch`: META fetched from `origin`, then the list. A
    /// long operation.
    ///
    /// # Errors
    /// A [`ClientError`]: the daemon's refusal (`ClientError::Api`, its code
    /// and sentence), no answer, or an answer that could not be read.
    pub async fn fetch_flows(&self) -> Result<FlowList, ClientError> {
        self.fetch_long_op(self.http.post(self.url("/v1/flows/fetch")))
            .await
    }

    /// `GET /v1/flows/{id}`: one flow, as its file holds it.
    ///
    /// # Errors
    /// A [`ClientError`]: the daemon's refusal (`ClientError::Api`, its code
    /// and sentence), no answer, an answer that could not be read, or
    /// [`ClientError::InvalidPathSegment`] for an id that is empty, `.` or `..`.
    pub async fn flow(&self, id: &str) -> Result<FlowRecord, ClientError> {
        let url = self.segments_url("/v1/flows", &[id], &[])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// `PUT /v1/flows/{id}`: the flow saved, over the revision it was read
    /// at; the record as saved.
    ///
    /// # Errors
    /// A [`ClientError`]: the daemon's refusal (`ClientError::Api`, its code
    /// and sentence), no answer, an answer that could not be read, or
    /// [`ClientError::InvalidPathSegment`] for an id that is empty, `.` or `..`.
    pub async fn save_flow(
        &self,
        id: &str,
        body: &SaveFlowRequest,
    ) -> Result<FlowRecord, ClientError> {
        let url = self.segments_url("/v1/flows", &[id], &[])?;
        self.fetch_mutation(self.http.put(url).json(body)).await
    }

    /// `DELETE /v1/flows/{id}`, with the revision it was read at.
    ///
    /// # Errors
    /// A [`ClientError`]: the daemon's refusal (`ClientError::Api`, its code
    /// and sentence), no answer, an answer that could not be read, or
    /// [`ClientError::InvalidPathSegment`] for an id that is empty, `.` or `..`.
    pub async fn delete_flow(
        &self,
        id: &str,
        base_revision: Option<&str>,
    ) -> Result<(), ClientError> {
        let url = self.segments_url("/v1/flows", &[id], &[])?;
        let body = DeleteFlowRequest {
            base_revision: base_revision.map(str::to_owned),
        };
        self.send_mutation(self.http.delete(url).json(&body)).await
    }

    /// `POST /v1/flows/{id}/pull-request`: the flow's branch pushed and its
    /// pull request opened, once the person confirmed it may be public. A
    /// long operation.
    ///
    /// # Errors
    /// A [`ClientError`]: the daemon's refusal (`ClientError::Api`, its code
    /// and sentence), no answer, an answer that could not be read, or
    /// [`ClientError::InvalidPathSegment`] for an id that is empty, `.` or `..`.
    pub async fn open_flow_pull_request(
        &self,
        id: &str,
        public_acknowledged: bool,
    ) -> Result<FlowPullRequestAnswer, ClientError> {
        let url = self.segments_url("/v1/flows", &[id, "pull-request"], &[])?;
        let body = FlowPullRequest {
            public_acknowledged,
        };
        self.fetch_long_op(self.http.post(url).json(&body)).await
    }
}
