//! The agents' rows the isolation reads: the container agents' ids, and
//! whether an agent is stored or open in a container or a sandbox. Both the
//! engine and the sandbox tools read them; neither owns them.

use async_trait::async_trait;
use helmsmith_kernel::store::StoreError;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::sandbox::SandboxKind;

/// The container agents' ids (`isolation = 'container'`): open
/// (`closed_at IS NULL`, any state, `Dead` included) and closed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerAgentIds {
    pub open: Vec<AgentId>,
    pub closed: Vec<AgentId>,
}

/// The agents' rows the isolation reads: whether an agent is stored, and
/// which open agents are in a container or a sandbox. The runtime gives
/// them from the store.
#[async_trait]
pub trait IsolationAgents: Send + Sync {
    /// The agent of `id`, when it is stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] on read failure.
    async fn get_agent(&self, id: AgentId) -> Result<Option<Agent>, StoreError>;

    /// Whether an open agent is a container agent.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    async fn has_open_container_agent(&self) -> Result<bool, StoreError>;

    /// The container agents' ids: the open ones (any state, `Dead`
    /// included) and the closed ones.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn container_agent_ids(&self) -> Result<ContainerAgentIds, StoreError>;

    /// Whether an open agent is sandboxed by `kind`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] on read failure.
    async fn has_open_sandboxed_agent(&self, kind: SandboxKind) -> Result<bool, StoreError>;

    /// The ids of the open agents whose sandbox is `kind`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] on failure.
    async fn open_sandboxed_agent_ids(&self, kind: SandboxKind)
        -> Result<Vec<AgentId>, StoreError>;
}
