//! What the app itself gives a shell, and a test's shell never does: each feature's platform
//! part, composed in this one place and named by the app's `main` alone. A feature that adds
//! a part adds its call here, and `tests/platform_parts.rs` asserts that the part is given.

use crate::app::shell_state::Given;

/// Each feature's platform part, in turn: feedback's screen capturer and file dialog, the
/// flows' Import and Export dialogs, then the routines' zone name (this computer's, read by
/// the system) and folder shower (the system's file manager).
pub fn platform_parts(given: &mut Given) {
    crate::app::feedback::state::with_platform(given);
    helmsmith_flows_desktop::with_platform(given);
    given.set(
        std::rc::Rc::new(helmsmith_routines_desktop::app_zone::SystemZone)
            as std::rc::Rc<dyn helmsmith_routines_desktop::app_zone::AppZone>,
    );
    given.set(
        std::rc::Rc::new(helmsmith_routines_desktop::folder_show::SystemFolderShow)
            as std::rc::Rc<dyn helmsmith_routines_desktop::folder_show::FolderShow>,
    );
}
