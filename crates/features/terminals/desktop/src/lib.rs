//! The terminals feature's desktop part: an agent's terminal tab, drawn natively over the
//! terminal the daemon of the agent's runtime runs. The emulator is
//! `helmsmith-terminals-model`'s; the socket is the client's.

mod grid;
pub mod keys;
pub mod link;
pub mod metrics;
pub mod panel;
pub mod search;
pub mod view;

pub use keys::{init, KEY_CONTEXT};
pub use link::{PipeError, TerminalCommands, TerminalCommandsOf, TerminalEvents, TerminalPipe};
pub use metrics::{cell_metrics, terminal_font, CellMetrics};
pub use panel::{terminal_panel_id, terminal_saved_in, terminal_tabs_info, TerminalPanel};
pub use view::{refusal_text, TerminalState, TerminalView};
