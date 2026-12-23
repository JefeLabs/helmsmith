//! The colours the Routines view and its parts draw with, read through the
//! center's region (the view takes the content area), as the other views
//! read theirs.

use gpui_kit::{App, Hsla};
use helmsmith_desktop::theme_adapter::{region_paint, region_token_paint, Region};

use crate::shell_state::ShellServices;

/// The Routines view's colours.
#[derive(Debug, Clone, Copy)]
pub struct RoutinesPaint {
    pub background: Hsla,
    pub foreground: Hsla,
    pub muted_foreground: Hsla,
    pub border: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub accent: Hsla,
    pub popover: Hsla,
}

impl RoutinesPaint {
    /// The colours of the shell of `services`, as its appearance holds them.
    pub fn of(services: &ShellServices, cx: &App) -> Self {
        let native = services.appearance.read(cx).native_theme();
        let (background, foreground) = region_paint(native, Region::Center, cx);
        let token = |name| region_token_paint(native, Region::Center, name, cx);
        Self {
            background,
            foreground,
            muted_foreground: token("muted-foreground"),
            border: token("border"),
            danger: token("destructive"),
            warning: token("status-warn"),
            accent: token("accent"),
            popover: token("popover"),
        }
    }
}
