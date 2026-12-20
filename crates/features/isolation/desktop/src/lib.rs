//! The isolation feature's desktop part: an agent's sandbox records
//! ([`views::record_sheet`]), Isolation and Sandbox in Settings with the
//! sandbox's routes, and the sandboxes' link ([`link::sandboxes`]). It
//! fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, ...).

use helmsmith_desktop::{model, registry, theme_adapter, view_models};
use helmsmith_desktop_model as desktop_model;
use helmsmith_isolation_model::{isolation_vm, record_vm, sandbox_vm};
use helmsmith_plugins_model::{sheet_vm, tools_vm};
use helmsmith_secrets_model::secrets_vm;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;
    // The plugins' approval sheet, whose width the records' sheet takes.
    pub use helmsmith_plugins_desktop::views::run_sheet;

    pub mod record_sheet;

    /// Its Settings parts, beside the shell's.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;

        pub mod isolation;
        pub mod sandbox;
        pub mod sandbox_routes;
    }
}

/// The shell's state (`helmsmith_desktop::shell_state`), named as the moved
/// files name it.
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;
    // The secrets' state, which the sandbox's routes read.
    pub use helmsmith_secrets_desktop::shell_state::{secrets, SecretsState};
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod sandboxes;

    pub use sandboxes::{RecordAnswer, RecordsAnswer, SandboxCommands, SandboxCommandsOf};
}
