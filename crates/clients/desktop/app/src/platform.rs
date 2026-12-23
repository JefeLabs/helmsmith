//! What the app itself gives a shell, and a test's shell never does: each feature's platform
//! part, composed in this one place and named by the app's `main` alone. A feature that adds
//! a part adds its call here, and `tests/platform_parts.rs` asserts that the part is given.

use crate::app::shell_state::Given;

/// Each feature's platform part, in turn: feedback's screen capturer and file dialog, then
/// the flows' Import and Export dialogs.
pub fn platform_parts(given: &mut Given) {
    crate::app::feedback::state::with_platform(given);
    helmsmith_flows_desktop::with_platform(given);
}
