//! The desktop app's composition root: what it registers with the shell,
//! feature by feature ([`register`], [`FEATURES`]), and the app's setup
//! ([`init`], [`init_root`]), which the `host-desktop` binary runs and the
//! whole-app tests use; and the options those tests build a shell with
//! ([`ShellOptions`]).

use gpui_kit::App;

/// The app's parts, as the whole-app tests and this crate name them: the
/// shell, the desktop model, and each feature's model and desktop part.
pub use helmsmith_app as app;
pub mod options;
pub mod register;

/// The accessors of the states a shell's services hold for the features,
/// one trait each, wherever each feature keeps its own: what the whole-app
/// tests import.
pub mod accessors {
    pub use helmsmith_app::shell_state::agents::AgentsOf;
    pub use helmsmith_app::shell_state::chats::ChatsOf;
    pub use helmsmith_app::shell_state::hosts::HostsOf;
    pub use helmsmith_app::shell_state::intents::IntentsOf;
    pub use helmsmith_app::shell_state::monitors::MonitorsIn;
    pub use helmsmith_app::shell_state::operations::OperationsIn;
    pub use helmsmith_app::shell_state::plugins::PluginsOf;
    pub use helmsmith_app::shell_state::secrets::SecretsOf;
    pub use helmsmith_app::shell_state::sign_ins::SignInsOf;
}

pub use options::ShellOptions;
pub use register::{connect_reads, FEATURES};

/// Sets the app up for a shell: the shell's own key bindings and actions,
/// then each feature's.
pub fn init(cx: &mut App) {
    helmsmith_app::init(FEATURES, cx);
}

/// Sets the app up for the window's root, after [`init`]: its key bindings,
/// then its start page's.
pub fn init_root(cx: &mut App) {
    helmsmith_app::init_root(FEATURES, cx);
}
