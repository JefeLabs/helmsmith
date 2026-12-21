//! The plugins feature's desktop part: a tool's view ([`views::tool_view`])
//! and table, its filter chips and fields sheet, the Record panel, the
//! plugins' actions' start, approval sheet and runs, Changes, the plugins'
//! state ([`shell_state::plugins`]) and their link ([`link::tools`],
//! [`link::vocabulary`]), and the rail's tools ([`plugins_elements`]). It
//! fills the shell (`helmsmith-desktop`) and names no other feature.
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::tools_vm`, ...).

use helmsmith_desktop::{model, registry, shell, theme_adapter, tool_icons, view_models};
use helmsmith_desktop_model as desktop_model;
use helmsmith_desktop_model::workspace_vm;
use helmsmith_plugins_model::{
    action_runs, action_runs_vm, actions_vm, detail_vm, fields_vm, filters_vm, form_vm,
    plugins_model, record_actions_vm, sheet_vm, table_vm, tools_vm,
};

pub mod plugins_elements;

/// The plugins' views, beside the shell's (`helmsmith_desktop::views`).
pub mod views {
    pub use helmsmith_desktop::views::*;

    pub mod action_runs_watch;
    pub mod action_start;
    pub mod changes;
    pub mod fields_sheet;
    pub mod filter_bar;
    pub mod record_pane;
    pub mod run_sheet;
    pub mod tool_table;
    pub mod tool_view;
}

/// The plugins' state, beside the shell's (`helmsmith_desktop::shell_state`).
pub mod shell_state {
    pub use helmsmith_desktop::shell_state::*;

    pub mod plugins;

    pub use plugins::{PluginsEvent, PluginsState};
}

/// The plugins' commands over the link, beside the link itself
/// (`helmsmith_desktop::link`).
pub mod link {
    pub use helmsmith_desktop::link::*;

    pub mod tools;
    pub mod vocabulary;

    pub use tools::{ToolCommands, ToolCommandsOf};
    pub use vocabulary::{VocabularyCommands, VocabularyCommandsOf, VocabularySaved};
}
