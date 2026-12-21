//! The monitors feature's desktop part: Alerts ([`views::alerts`]) and the
//! watch of the monitors and open alerts ([`views::alerts_watch`]), a
//! monitor's sheet with the tool view's Save this filter as a monitor…, the
//! monitors' model as the plugins' state hosts it
//! ([`shell_state::monitors`]) and their link ([`link::monitors`]). It fills
//! the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::alerts_vm`, ...).

use helmsmith_desktop::{model, notifier, registry, theme_adapter, view_models};
use helmsmith_monitors_model::{alert_notice_vm, alerts_vm, monitor_form_vm, monitors};
use helmsmith_plugins_model::{form_vm, table_vm, tools_vm};

/// The feature's views, beside the shell's (`helmsmith_desktop::views`) and
/// the plugins' it draws in or reads.
pub mod views {
    pub use helmsmith_desktop::views::*;
    pub use helmsmith_plugins_desktop::views::{changes, tool_view};

    pub mod alerts;
    pub mod alerts_watch;
    pub mod monitor_sheet;
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`)
/// and the plugins' that hosts its model.
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_plugins_desktop::shell_state::plugins;

    pub mod monitors;

    pub use plugins::PluginsState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod monitors;

    pub use monitors::{MonitorCommands, MonitorCommandsOf};
}
