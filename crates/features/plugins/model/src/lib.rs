//! The plugins feature's GPUI-free model: the plugins and their tools, the
//! action runs, and what a tool's pane, its table, filters, forms, sheets
//! and a record's actions say of them.

pub mod action_runs;
pub mod action_runs_vm;
pub mod actions_vm;
pub mod detail_vm;
pub mod fields_vm;
pub mod filters_vm;
pub mod plugins_model;
pub mod record_actions_vm;
pub mod sheet_vm;
pub mod table_vm;
pub mod tools_vm;

/// The form of typed inputs, the widget kit's model, kept here by its old
/// path for the plugins' users.
pub use helmsmith_desktop_model::form_vm;
