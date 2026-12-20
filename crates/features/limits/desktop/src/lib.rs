//! The limits feature's desktop part: Limits in Settings
//! ([`views::settings::limits`]). It fills the shell
//! (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, ...).

use helmsmith_desktop::{model, registry, view_models};
use helmsmith_desktop_model as desktop_model;
use helmsmith_limits_model::limits_vm;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;

    /// Its Settings parts, beside the shell's.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;

        pub mod limits;
    }
}

/// The shell's state (`helmsmith_desktop::shell_state`), named as the moved
/// files name it.
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;
}
