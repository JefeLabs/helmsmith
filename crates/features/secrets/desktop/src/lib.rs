//! The secrets feature's desktop part: Secrets in Settings, the secrets'
//! state ([`shell_state::secrets`]) and their link ([`link::secrets`]).
//! It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, ...).

use helmsmith_desktop::{model, registry, theme_adapter, view_models};
use helmsmith_desktop_model as desktop_model;
use helmsmith_plugins_model::tools_vm;
use helmsmith_secrets_model::secrets_vm;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;

    /// Its Settings parts, beside the shell's.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;

        pub mod secrets;
    }
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`).
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;

    pub mod secrets;

    pub use secrets::SecretsState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod secrets;

    pub use secrets::{SecretAnswer, SecretCommands, SecretCommandsOf};
}
