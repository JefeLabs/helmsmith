//! The skill packs feature's desktop part: the push of a Workspace's list
//! to the runtime shown and the fetch question its answer may ask
//! ([`shell_state::skill_packs`]), the commands over the link
//! ([`link::skill_packs`]), and the Skills view ([`views::skills`]). It
//! fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::model`, ...).

use helmsmith_desktop::{model, registry, view_models};
use helmsmith_desktop_model as desktop_model;
use helmsmith_skill_packs_model::{settings, skill_packs_vm};

/// The feature's views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;

    pub mod skills;

    /// Its Settings part, beside the shell's.
    pub mod settings {
        pub use helmsmith_desktop::views::settings::*;

        pub mod skill_packs;
    }
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`).
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;

    pub mod skill_packs;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod skill_packs;

    pub use skill_packs::{SkillPackAnswer, SkillPackCommands, SkillPackCommandsOf};
}

pub use views::skills::{register_full_view, SkillsViewReads, SKILLS_VIEW};
