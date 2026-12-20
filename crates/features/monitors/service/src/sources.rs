//! What the monitors ask of the plugins, through a trait the plugin manager
//! implements: the manager never holds the monitors, and a test of them needs
//! no running plugin.

use helmsmith_protocol::monitor::{Declared, Watched};

use helmsmith_plugins_service::PluginManager;

/// The plugin data the monitors read.
pub trait Sources: Send + Sync {
    /// Every resource of every plugin the daemon holds.
    fn watched(&self) -> Vec<Watched>;
    /// Every monitor a manifest declares, whatever its plugin's state.
    fn declared(&self) -> Vec<Declared>;
}

impl Sources for PluginManager {
    fn watched(&self) -> Vec<Watched> {
        self.monitor_inputs().0
    }

    fn declared(&self) -> Vec<Declared> {
        self.monitor_inputs().1
    }
}
