//! The sign-ins feature's desktop part: the sign-ins' rows
//! ([`views::sign_ins`]), Sign-ins in Settings with its Assign form, the
//! sign-ins' state ([`shell_state::sign_ins`]) and their link
//! ([`link::sign_ins`]). It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::sign_ins_vm`, ...).

use helmsmith_desktop::{model, registry, theme_adapter, view_models};
use helmsmith_desktop_model::workspace_vm;
use helmsmith_programs_model::programs_vm;
use helmsmith_secrets_model::secrets_vm;
use helmsmith_sign_ins_model::sign_ins_vm;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;

    pub mod sign_ins;

    /// Its Settings parts, beside the shell's and the secrets' it opens.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;
        pub use helmsmith_secrets_desktop::views::settings::secrets;

        mod sign_in_assign;
        pub mod sign_ins;

        pub use sign_ins::{
            AGENTS_CAPTION, AGENTS_GROUP_ID, NO_PLUGIN_SIGN_INS_ID, NO_PLUGIN_SIGN_INS_TEXT,
            OTHERS_CAPTION, OTHERS_GROUP_ID,
        };
    }
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`)
/// and the secrets' it reads.
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_secrets_desktop::shell_state::secrets;

    pub mod sign_ins;

    pub use secrets::SecretsState;
    pub use sign_ins::SignInsState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`) and the secrets' and the programs' it reads
/// after.
pub mod link {
    pub use helmsmith_desktop::link::*;
    pub use helmsmith_programs_desktop::link::programs;
    pub use helmsmith_secrets_desktop::link::secrets;

    pub mod sign_ins;

    pub use secrets::{SecretAnswer, SecretCommands, SecretCommandsOf};
    pub use sign_ins::{AssignError, AssignStep, SignInAnswer, SignInCommands, SignInCommandsOf};
}
