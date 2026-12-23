//! The desktop app's shell, built on GPUI through `gpui-kit`: its views,
//! its state and the window's chrome. The shell names no feature; the
//! features fill it through its registry.
//!
//! The desktop model's modules are named here as the shell's files name
//! them (`crate::desktop_model`, `crate::workspaces`, ...).

use helmsmith_desktop_model as desktop_model;
use helmsmith_desktop_model::{
    atomic_file, check_vm, install_vm, persistence, workspace_vm, workspaces,
};

pub mod app;
pub mod app_lock;
pub mod app_root;
pub mod app_state;
pub mod appearance;
pub mod assets;
pub mod data_folder;
pub mod dot_shapes;
pub mod engine;
pub mod layout_store;
pub mod left_menu_state;
pub mod link;
pub mod model;
pub mod notifier;
pub mod pages;
pub mod registry;
pub mod remote_runner;
pub mod settings;
pub mod shell;
pub mod shell_state;
pub mod tabs;
pub mod theme_adapter;
pub mod tool_icons;
pub mod update;
pub mod view_models;
pub mod views;

pub use app::{
    init, init_root, main_window_options, real_side_push, remote_options, run, shell_options,
    AppConfig, AppError, AppPersistence, DAEMONS_DIR_ENV,
};
pub use views::title_bar::WINDOW_TITLE;
