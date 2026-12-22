//! What the daemon's own sources read from the rest of the daemon, as
//! protocol types, through one trait the daemon implements.

use async_trait::async_trait;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::IntentId;
use helmsmith_protocol::limits::LimitsStatus;

/// Why a figure could not be read now, in a fixed phrase: never a value.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct InputError(pub &'static str);

/// The daemon's figures the own sources start from and read again after a
/// lag.
#[async_trait]
pub trait RuntimeInputs: Send + Sync + 'static {
    /// The agents not closed.
    ///
    /// # Errors
    ///
    /// When the store cannot be read now.
    async fn open_agents(&self) -> Result<Vec<Agent>, InputError>;

    /// The intents waiting in the queue.
    ///
    /// # Errors
    ///
    /// When the store cannot be read now.
    async fn queued(&self) -> Result<Vec<IntentId>, InputError>;

    /// `None` when the daemon runs no limits or they cannot be read now.
    async fn limits(&self) -> Option<LimitsStatus>;
}
