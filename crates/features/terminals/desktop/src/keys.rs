//! The terminal's actions and its key bindings.

use gpui_kit::{App, KeyBinding, NoAction};

gpui_kit::actions!(
    helmsmith_terminal,
    [
        /// Copy the selection to the clipboard.
        Copy,
        /// Paste the clipboard's text into the terminal.
        Paste,
        /// Show the find bar.
        Find,
        /// Go to the next match.
        FindNext,
        /// Go to the match before.
        FindPrevious,
        /// Hide the find bar.
        CloseFind,
        /// Scroll the scrollback up by a screen less one line.
        ScrollPageUp,
        /// Scroll the scrollback down by a screen less one line.
        ScrollPageDown,
    ]
);

/// The key context of a terminal's grid.
pub const KEY_CONTEXT: &str = "Terminal";
/// The key context of the terminal's find bar.
pub const FIND_CONTEXT: &str = "TerminalFind";

/// Binds the terminal's keys: copy, paste and find; the find bar's keys; the scrollback's
/// paging; and `ctrl-w`, `ctrl-b`, `ctrl-\`, `tab`, `shift-tab` and `escape` left to the shell inside
/// the terminal, where the app's own bindings (on Linux; Escape's end of a zoom anywhere) and
/// the toolkit's focus moves would take them. Called once at the app's start.
pub fn init(cx: &mut App) {
    let [copy, paste, find] = if cfg!(target_os = "macos") {
        ["cmd-c", "cmd-v", "cmd-f"]
    } else {
        ["ctrl-shift-c", "ctrl-shift-v", "ctrl-shift-f"]
    };
    cx.bind_keys([
        KeyBinding::new(copy, Copy, Some(KEY_CONTEXT)),
        KeyBinding::new(paste, Paste, Some(KEY_CONTEXT)),
        KeyBinding::new(find, Find, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-pageup", ScrollPageUp, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-pagedown", ScrollPageDown, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-w", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-b", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-\\", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", NoAction, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", FindNext, Some(FIND_CONTEXT)),
        KeyBinding::new("shift-enter", FindPrevious, Some(FIND_CONTEXT)),
        KeyBinding::new("escape", CloseFind, Some(FIND_CONTEXT)),
    ]);
}

/// Which Option key is held now, as the system tells it: GPUI says only that one is. `None`
/// when neither, or off macOS.
pub(crate) fn alt_side() -> Option<helmsmith_terminals_model::AltSide> {
    #[cfg(target_os = "macos")]
    {
        use helmsmith_terminals_model::AltSide;
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID};
        // The device's own bits of the flags: `NX_DEVICELALTKEYMASK` and `NX_DEVICERALTKEYMASK`.
        const LEFT_OPTION: u64 = 0x20;
        const RIGHT_OPTION: u64 = 0x40;
        let flags = CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0;
        match (flags & LEFT_OPTION != 0, flags & RIGHT_OPTION != 0) {
            (true, false) => Some(AltSide::Left),
            (false, true) => Some(AltSide::Right),
            _ => None,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}
