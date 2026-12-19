//! The desktop app's composition root: what it registers with the shell,
//! feature by feature ([`register`], [`FEATURES`]), and the app's setup
//! ([`init`], [`init_root`]), which the `host-desktop` binary runs and the
//! whole-app tests use.

use gpui_kit::App;

/// What the app registers with the shell.
pub mod register {
    pub use helmsmith_app::register::*;
}

pub use register::FEATURES;

/// Sets the app up for a shell: the shell's own key bindings and actions,
/// then each feature's.
pub fn init(cx: &mut App) {
    helmsmith_app::shell::init(cx);
}

/// Sets the app up for the window's root, after [`init`]: its key bindings.
pub fn init_root(cx: &mut App) {
    helmsmith_app::app_root::init(cx);
}
