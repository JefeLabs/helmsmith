//! The operations' model, as the plugins' state holds it for the
//! operations ([`OperationsIn`]).

use crate::operations::OperationsModel;
use crate::shell_state::PluginsState;

/// The operations' model, as the plugins' state holds it for the
/// operations.
pub trait OperationsIn {
    /// The prompt-based operations, their follow-ups, caps and calls.
    fn operations(&self) -> &OperationsModel;
}

impl OperationsIn for PluginsState {
    fn operations(&self) -> &OperationsModel {
        self.held_operations()
    }
}
