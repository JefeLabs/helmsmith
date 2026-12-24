//! The routines feature's desktop part: the routines' state
//! ([`shell_state::routines`]), their commands over the link
//! ([`link::routines`]) and the watch that reads them
//! ([`views::routines_watch`]). It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::routines`, ...).

use helmsmith_desktop::{model, registry};

pub mod app_zone;
pub mod folder_show;
use helmsmith_routines_model::routines;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;

    pub mod calendar_legend;
    pub mod calendar_month;
    pub mod calendar_week;
    pub mod mention_menu;
    pub mod routine_form;
    pub mod routine_items;
    pub mod routine_work;
    pub mod routines_calendar;
    pub mod routines_paint;
    pub mod routines_view;
    pub mod routines_watch;
    pub mod run_history;
    pub mod run_preview;
    pub mod schedule_fields;
}

/// The feature's state, beside the shell's (`helmsmith_desktop::shell_state`).
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;

    pub mod routines;

    pub use routines::RoutinesState;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod routines;

    pub use routines::{RoutineCommands, RoutineCommandsOf};
}
