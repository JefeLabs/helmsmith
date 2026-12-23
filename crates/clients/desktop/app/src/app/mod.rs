//! The app's parts, as the whole-app tests and this crate name them: the
//! shell's modules (`helmsmith-desktop`), the desktop model's, and each
//! feature's model and desktop part, with the features' views, states and
//! links beside the shell's ([`views`], [`shell_state`], [`link`]).
//!
//! [`run`] opens the main window: under the Kit's `Root`, the window's root
//! view ([`app_root::AppRoot`]), which owns the web engine
//! ([`engine::Engine`]) and the list of Workspaces ([`workspaces`]), and holds
//! the docked [`shell::Shell`] of the open Workspace, connected to its daemon
//! through a [`link::DaemonLink`], with its chat tabs ([`tabs::TabManager`])
//! on that engine. `helmsmith` stays a thin `main` that builds the
//! [`AppConfig`], picks the engine and calls [`run`].

pub use helmsmith_feedback_desktop::feedback;
pub use helmsmith_flows_model::keep as flows_keep;
pub mod link;
pub mod shell_state;
pub mod views;

pub use helmsmith_plugins_desktop::plugins_elements;

pub use helmsmith_desktop::{
    app_lock, app_root, app_state, appearance, assets, data_folder, dot_shapes, engine,
    layout_store, model, notifier, pages, registry, remote_runner, settings, shell, tabs,
    theme_adapter, tool_icons, update, view_models,
};
pub use helmsmith_desktop::{
    init, init_root, main_window_options, real_side_push, remote_options, run, shell_options,
    AppConfig, AppError, AppPersistence, DAEMONS_DIR_ENV, WINDOW_TITLE,
};

pub use helmsmith_agents_model::{
    agent_card_vm, agent_rows_vm, agent_tools_vm, chat_vm, working_copies_vm,
};
pub use helmsmith_desktop_model as desktop_model;
pub use helmsmith_desktop_model::{check_vm, install_vm, persistence, workspace_vm, workspaces};
pub use helmsmith_intents_model::intent_vm;
pub use helmsmith_isolation_model::{isolation_vm, record_vm, sandbox_vm};
pub use helmsmith_limits_model::limits_vm;
pub use helmsmith_monitors_model::{
    alert_marks, alert_notice_vm, alerts_vm, monitor_form_vm, monitors,
};
pub use helmsmith_operations_model::{
    call_vm, on_alert_vm, operation_form_vm, operations, operations_vm,
};
pub use helmsmith_plugins_model::{
    action_runs, action_runs_vm, actions_vm, detail_vm, fields_vm, filters_vm, form_vm,
    plugins_model, record_actions_vm, sheet_vm, table_vm, tools_vm,
};
pub use helmsmith_programs_model::programs_vm;
pub use helmsmith_repositories_model::{deliver_vm, hosts_vm, pull_request_vm};
pub use helmsmith_routines_model::routines;
pub use helmsmith_secrets_model::secrets_vm;
pub use helmsmith_sign_ins_model::sign_ins_vm;
pub use helmsmith_skill_packs_model::skill_packs_vm;
/// An agent's terminal tab.
pub use helmsmith_terminals_desktop as terminals;
