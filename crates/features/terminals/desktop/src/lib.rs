//! The terminals feature's desktop part: an agent's terminal tab, drawn natively over the
//! terminal the daemon of the agent's runtime runs. The emulator is
//! `helmsmith-terminals-model`'s; the socket is the client's.

mod grid;
pub mod keys;
pub mod link;
pub mod metrics;

/// The views that draw, where the other features keep theirs: the tab's panel, the terminal's
/// view and its find bar.
pub mod views {
    pub mod panel;
    pub mod search;
    pub mod view;
}

pub use views::{panel, search, view};

pub use keys::{init, KEY_CONTEXT};
pub use link::{PipeError, TerminalCommands, TerminalCommandsOf, TerminalEvents, TerminalPipe};
pub use metrics::{cell_metrics, terminal_font, CellMetrics};
pub use panel::{terminal_panel_id, terminal_saved_in, terminal_tabs_info, TerminalPanel};
pub use view::{refusal_text, TerminalState, TerminalView};
