//! The programs feature's desktop part: the agents' rows' programs
//! ([`views::row_programs`]), Agent programs in Settings, and the
//! programs' link ([`link::programs`]). It fills the shell
//! (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, ...).

use helmsmith_desktop::{model, registry, view_models};
use helmsmith_desktop_model as desktop_model;
use helmsmith_isolation_model::isolation_vm;
use helmsmith_programs_model::programs_vm;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;

    pub mod row_programs;

    /// Its Settings parts, beside the shell's.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;

        pub mod agent_programs;
    }
}

/// The shell's state (`helmsmith_desktop::shell_state`), named as the moved
/// files name it.
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod programs;

    pub use programs::{
        InstallAnswerFuture, InstallPlanAnswer, ProgramAnswer, ProgramCommands, ProgramCommandsOf,
    };
}
