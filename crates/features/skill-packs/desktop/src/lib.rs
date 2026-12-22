//! The skill packs feature's desktop part: the push of a Workspace's list
//! to the runtime shown and the fetch question its answer may ask
//! ([`shell_state::skill_packs`]), and the commands over the link
//! ([`link::skill_packs`]). It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::model`, ...).

use helmsmith_desktop::model;
use helmsmith_skill_packs_model::skill_packs_vm;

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
