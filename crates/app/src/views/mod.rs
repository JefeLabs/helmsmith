//! The shell's GPUI views, and the start page ([`workspaces`]) the window's
//! root draws over it. Colors come only from the active gpui-component
//! theme (`cx.theme()`) and, for regions, tokens and agent accents, from
//! [`crate::theme_adapter`]; nothing here writes a literal color.

pub mod action_runs_watch;
pub mod action_start;
pub mod agent_bar;
pub mod agent_tools;
pub mod agents;
pub mod alerts;
pub mod alerts_watch;
pub mod call_sheet;
pub mod changes;
pub mod chat;
pub mod chat_panel;
pub mod feedback;
pub mod fields_sheet;
pub mod filter_bar;
pub mod hosts_watch;
pub mod intents;
pub mod monitor_sheet;
pub mod on_alert_sheet;
pub mod operation_buttons;
pub mod operation_sheet;
pub mod operations_watch;
pub mod pull_request_form;
pub mod record_pane;
pub mod record_sheet;
pub(crate) mod row_programs;
pub mod run_sheet;
pub mod settings;
pub mod sign_ins;
pub mod tool_table;
pub mod tool_view;
pub mod workspaces;

// The shell's own views and helpers that have moved to the shell crate,
// named here as before.
pub(crate) use helmsmith_desktop::views::{
    answered, close_own_dialog, dock_skin, keys, model_text, overlay, pane_heading, question,
    sheet_menu, tabs_area,
};
pub use helmsmith_desktop::views::{
    banner, bottom_pane, center, command_slot, input_form, rail, status_bar, status_dot, tab_strip,
    title_bar,
};
