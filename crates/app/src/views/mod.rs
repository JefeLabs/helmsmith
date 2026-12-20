//! The shell's GPUI views, and the start page ([`workspaces`]) the window's
//! root draws over it. Colors come only from the active gpui-component
//! theme (`cx.theme()`) and, for regions, tokens and agent accents, from
//! [`crate::theme_adapter`]; nothing here writes a literal color.

pub use helmsmith_agents_desktop::views::{agent_bar, agent_tools, agents};
pub use helmsmith_monitors_desktop::views::{alerts, alerts_watch};
pub mod call_sheet;
pub use helmsmith_agents_desktop::views::{chat, chat_panel};
pub mod feedback;
pub use helmsmith_repositories_desktop::views::hosts_watch;
pub mod intents;
pub use helmsmith_monitors_desktop::views::monitor_sheet;
pub mod on_alert_sheet;
pub mod operation_buttons;
pub mod operation_sheet;
pub mod operations_watch;
pub use helmsmith_isolation_desktop::views::record_sheet;
pub(crate) use helmsmith_programs_desktop::views::row_programs;
pub use helmsmith_repositories_desktop::views::{pull_request_form, record_clone};
pub mod settings;
pub use helmsmith_sign_ins_desktop::views::sign_ins;
pub mod workspaces;

// The plugins' views, named here as before.
pub use helmsmith_plugins_desktop::views::{
    action_runs_watch, action_start, changes, fields_sheet, filter_bar, record_pane, run_sheet,
    tool_table, tool_view,
};

// The shell's own views and helpers that have moved to the shell crate,
// named here as before.
pub(crate) use helmsmith_desktop::views::{
    answered, close_own_dialog, keys, model_text, overlay, pane_heading, question, sheet_menu,
};
pub use helmsmith_desktop::views::{
    banner, bottom_pane, center, command_slot, input_form, rail, status_bar, status_dot, tab_strip,
    title_bar,
};
