//! The operations feature's desktop part: the buttons of prompt-based
//! operations ([`views::operation_buttons`]) in a tool view, the Record
//! panel and an alert's row, the call sheet ([`views::call_sheet`]), an
//! operation's editor ([`views::operation_sheet`]) and its follow-up on an
//! alert ([`views::on_alert_sheet`]), the watch of the operations
//! ([`views::operations_watch`]), the operations and their caps in
//! Settings, the operations' model the plugins' state hosts
//! ([`shell_state::operations`]) and their link ([`link::operations`]). It
//! fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::operations_vm`, ...).

use helmsmith_agents_model::chat_vm;
use helmsmith_desktop::{model, registry, theme_adapter, view_models};
use helmsmith_operations_model::{
    call_vm, on_alert_vm, operation_form_vm, operations, operations_vm,
};
use helmsmith_plugins_model::{
    form_vm, plugins_model, record_actions_vm, sheet_vm, table_vm, tools_vm,
};
use helmsmith_programs_model::programs_vm;

// Named by a doc link only (the caps group's `Features::all`).
#[cfg(doc)]
use helmsmith_desktop::app_root;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`) and
/// the lower features' its buttons are drawn in.
pub mod views {
    pub use helmsmith_desktop::views::*;
    pub use helmsmith_monitors_desktop::views::{alerts, alerts_watch};
    pub use helmsmith_plugins_desktop::views::{record_pane, run_sheet, tool_view};

    pub mod call_sheet;
    pub mod on_alert_sheet;
    pub mod operation_buttons;
    pub mod operation_sheet;
    pub mod operations_watch;

    /// Its Settings parts, beside the shell's.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;

        pub mod operation_caps;
        pub mod operations;
    }
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`)
/// and the lower features' it reads.
pub mod shell_state {
    pub use helmsmith_agents_desktop::shell_state::agents;
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_intents_desktop::shell_state::intents;
    pub use helmsmith_monitors_desktop::shell_state::monitors;
    pub use helmsmith_plugins_desktop::shell_state::plugins;

    pub mod operations;

    pub use intents::IntentsState;
    pub use plugins::PluginsState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod operations;

    pub use operations::{OperationCommands, OperationCommandsOf};
}
