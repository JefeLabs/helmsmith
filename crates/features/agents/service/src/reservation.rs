//! What a reservation claims: an agent, for one slot, and for a turn of an
//! agent that works in place its folder too. Public only to the tests
//! (`test-util`), through the service's tests' world.

use std::sync::Arc;

use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, RepoId};

use crate::{Inner, ServiceError};

/// What an agent is reserved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Turn,
    Closing,
    /// The agent's program is having its sign-in folder changed
    /// ([`AgentService::quiet_program`](crate::AgentService::quiet_program)):
    /// a message to it or a close of it is refused as for a turn in flight,
    /// but it is no turn, so nothing that counts turns counts it.
    SignInChange,
    /// A container agent's push: no turn, no close and no second push meanwhile.
    Delivering,
    /// A sandbox tool's clearing up again after a turn
    /// ([`AgentService::clean_again_later`](crate::AgentService::clean_again_later)):
    /// a message to the agent or a close of it is refused as for a turn in
    /// flight, but it is no turn, so nothing that counts turns counts it.
    Cleaning,
}

/// Exclusive claim on one agent, and for a turn of an agent that works in
/// place on its folder too; both are released when it is dropped.
pub struct Reservation {
    pub(crate) inner: Arc<Inner>,
    pub(crate) id: AgentId,
    /// The plain repository whose folder this claim holds.
    pub(crate) folder: Option<RepoId>,
    pub(crate) armed: bool,
}

impl Reservation {
    /// Claims the folder of plain repository `repo` as well; `FolderBusy`
    /// while another agent's turn holds it.
    pub(crate) fn claim_folder(&mut self, repo: RepoId) -> Result<(), ServiceError> {
        // A second claim would overwrite the first, which then never frees.
        debug_assert!(self.folder.is_none(), "a reservation holds one folder");
        if !self.inner.reserved().folders.insert(repo) {
            return Err(ServiceError::FolderBusy);
        }
        self.folder = Some(repo);
        Ok(())
    }

    /// Releases the reservation and publishes `kind` under the same lock, so a
    /// new reservation of this agent or its folder (and everything it
    /// publishes) comes after `kind`.
    pub(crate) fn release_with(mut self, kind: EventKind) {
        self.armed = false;
        let mut reserved = self.inner.reserved();
        reserved.release(self.id, self.folder);
        self.inner.bus.publish(kind);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.armed {
            self.inner.reserved().release(self.id, self.folder);
        }
    }
}
