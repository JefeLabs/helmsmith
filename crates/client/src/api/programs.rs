//! Agent program endpoints.

use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::program::ProgramsStatus;

use super::Client;
use crate::error::ClientError;

impl Client {
    /// Every agent program's status and git's, as the daemon holds them: it
    /// runs nothing for this.
    pub async fn programs(&self) -> Result<ProgramsStatus, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/programs")))
            .await
    }

    /// Checks every program and git on the daemon's machine, then reads
    /// agy's plan through its plan run, then answers the status. Each check
    /// takes at most 10 seconds, and agy's plan run at most 15 more, or up to
    /// twice that (30) while a turn's plan run is in progress: the daemon
    /// waits for that run to end, then makes its own.
    pub async fn check_programs(&self) -> Result<ProgramsStatus, ClientError> {
        self.fetch_mutation(
            self.http
                .post(self.url("/v1/programs/check"))
                .json(&serde_json::json!({})),
        )
        .await
    }

    /// `POST /v1/container-image/build`: the status with the image
    /// `building`. The daemon builds in its own task and answers at once;
    /// the build's end comes as `programs_updated`.
    ///
    /// # Errors
    ///
    /// The daemon's refusal (`container_unavailable`, `image_building`), or
    /// the transport's.
    pub async fn build_container_image(&self) -> Result<ProgramsStatus, ClientError> {
        self.fetch_mutation(self.http.post(self.url("/v1/container-image/build")))
            .await
    }

    /// Ends `program`'s hold on the daemon and starts its probe, then
    /// answers the status.
    ///
    /// # Errors
    ///
    /// Returns [`ClientError`] when the daemon cannot be reached or refuses:
    /// `unknown_program` for a program it does not know. A hold Try again
    /// does not lift is no error: the status comes back with it unchanged.
    pub async fn try_again(&self, program: AgentProgram) -> Result<ProgramsStatus, ClientError> {
        self.fetch_mutation(
            self.http
                .post(self.url(&format!("/v1/programs/{}/try-again", program.adapter())))
                .json(&serde_json::json!({})),
        )
        .await
    }
}
