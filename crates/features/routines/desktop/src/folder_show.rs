//! A folder shown in the Finder (or the system's file manager): a port, so
//! no test opens one. The path is never logged.

use std::path::Path;

use gpui_kit::App;

/// Shows a folder to the person.
pub trait FolderShow {
    /// Shows `path`, as Show in Finder does.
    fn show(&self, path: &Path, cx: &mut App);
}

/// The system's file manager, through the platform.
pub struct SystemFolderShow;

impl FolderShow for SystemFolderShow {
    fn show(&self, path: &Path, cx: &mut App) {
        cx.reveal_path(path);
    }
}
