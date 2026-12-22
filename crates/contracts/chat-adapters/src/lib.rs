//! Encoders of Helmsmith's chat frames for standard chat clients: the AI SDK
//! UI message stream ([`ai_sdk`]) and AG-UI 1.0 ([`ag_ui`]). An encoder is a
//! small state machine: frames go in, SSE events come out, ready to send.
//!
//! Pure: no clock, no randomness, no I/O and no log. Ids come in from the
//! caller, so a golden stream is exact. An encoder reads a borrowed view of a
//! frame ([`FrameView`]) whose ids are text, so a golden script can name its
//! own short ids where the wire's are UUIDs.

pub mod ag_ui;
pub mod ai_sdk;
mod view;

pub use view::{FrameView, RowView};

/// The sentence a stream ends with when its reader fell behind the turn.
pub const LAGGED: &str =
    "The stream fell behind; the full reply will appear when the agent finishes.";

/// The sentence a stream ends with when the daemon closed it.
pub const CLOSED: &str = "The event stream closed.";

/// Whether an encoder's stream goes on after a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    /// The stream is over: nothing follows what the frame gave.
    Done,
}

/// Turns one turn's frames into SSE events.
pub trait ChatEncoder {
    /// What the stream begins with, when the route has attached and before
    /// any frame.
    fn open(&mut self, out: &mut Vec<String>);

    /// The events of `frame`, appended to `out`.
    fn frame(&mut self, frame: &FrameView<'_>, out: &mut Vec<String>) -> Flow;
}
