//! The shell's GPUI views, and the start page ([`workspaces`]) the window's
//! root draws over it. Colors come only from the active gpui-component
//! theme (`cx.theme()`) and, for regions, tokens and agent accents, from
//! [`crate::app::theme_adapter`]; nothing here writes a literal color.

pub use helmsmith_agents_desktop::views::{agent_bar, agent_tools, agents};
pub use helmsmith_agents_desktop::views::{chat, chat_panel, document_panel};
pub use helmsmith_feedback_desktop::views::feedback;
pub use helmsmith_intents_desktop::views::intents;
pub use helmsmith_isolation_desktop::views::record_sheet;
pub use helmsmith_monitors_desktop::views::monitor_sheet;
pub use helmsmith_monitors_desktop::views::{alerts, alerts_watch};
pub use helmsmith_operations_desktop::views::call_sheet;
pub use helmsmith_operations_desktop::views::{
    on_alert_sheet, operation_buttons, operation_sheet, operations_watch,
};
pub use helmsmith_repositories_desktop::views::hosts_watch;
pub use helmsmith_repositories_desktop::views::{pull_request_form, record_clone};
pub use helmsmith_routines_desktop::views::{
    calendar_legend, calendar_month, calendar_week, mention_menu, routine_form, routine_row,
    routine_work, routines_calendar, routines_view, routines_watch, run_history, run_preview,
    schedule_fields,
};
pub mod settings;
pub use helmsmith_sign_ins_desktop::views::sign_ins;
pub use helmsmith_workspaces_desktop::views::workspaces;

// The plugins' views, named here as before.
pub use helmsmith_plugins_desktop::views::{
    action_runs_watch, action_start, changes, fields_sheet, filter_bar, record_pane, run_sheet,
    tool_table, tool_view,
};

// The shell's own views and helpers that have moved to the shell crate,
// named here as before.
pub use helmsmith_desktop::views::{
    banner, bottom_pane, center, command_slot, full_view_frame, input_form, left_menu, rail,
    status_bar, status_dot, tab_strip, title_bar,
};
