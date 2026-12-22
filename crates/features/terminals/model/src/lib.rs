//! The terminal as the desktop draws it, with no window and no process: `alacritty_terminal`'s
//! grid and parser behind [`Screen`], the [`Frame`] the desktop paints, and the pure functions
//! that turn keys, mouse reports and pastes into the bytes a terminal sends.
//!
//! The daemon owns the PTY: this crate never uses `alacritty_terminal`'s `tty` or `event_loop`.

mod frame;
mod links;
mod palette;
mod screen;
mod segments;

pub use alacritty_terminal::term::TermMode;
pub use frame::{CellStyle, CursorShape, Frame, FrameCell, FrameCursor, Rgb};
pub use palette::Palette;
pub use screen::{
    grid_size_for, Copied, GridPoint, GridSize, Screen, SelectKind, SCROLLBACK_LINES,
};
pub use segments::{row_segments, Segment};
