//! The desktop app's shell, built on GPUI through `gpui-kit`: its views,
//! its state and the window's chrome. The shell names no feature; the
//! features fill it through its registry.
//!
//! The desktop model's modules are named here as the shell's files name
//! them (`crate::desktop_model`, `crate::workspaces`, ...).

use helmsmith_desktop_model as desktop_model;
use helmsmith_desktop_model::{atomic_file, persistence, workspaces};

pub mod app_lock;
pub mod appearance;
pub mod dot_shapes;
pub mod engine;
pub mod model;
pub mod notifier;
pub mod remote_runner;
pub mod settings;
pub mod tabs;
pub mod theme_adapter;
pub mod update;
pub mod view_models;
pub mod views;
