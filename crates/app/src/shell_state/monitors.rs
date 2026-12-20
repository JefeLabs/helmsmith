//! The monitors' model, as the plugins' state holds it for the monitors
//! ([`MonitorsIn`]).

use crate::monitors::MonitorsModel;
use crate::shell_state::PluginsState;

/// The monitors' model, as the plugins' state holds it for the monitors.
pub trait MonitorsIn {
    /// The monitors and their alerts.
    fn monitors(&self) -> &MonitorsModel;
}

impl MonitorsIn for PluginsState {
    fn monitors(&self) -> &MonitorsModel {
        self.held_monitors()
    }
}
