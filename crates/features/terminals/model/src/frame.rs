//! What the desktop draws, with no `alacritty_terminal` type in it.

use std::ops::Range;

use crate::screen::GridSize;

/// A colour, red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// The screen as it is shown, scrolled where the person scrolled it.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The grid's size.
    pub size: GridSize,
    /// The shown lines, top to bottom; each holds `size.cols` cells.
    pub rows: Vec<Vec<FrameCell>>,
    /// The cursor; `None` when it is hidden or scrolled away.
    pub cursor: Option<FrameCursor>,
    /// The selected columns, per shown line.
    pub selection: Vec<(u16, Range<u16>)>,
    /// Every search match on the shown lines, per line.
    pub matches: Vec<(u16, Range<u16>)>,
    /// The current search match, when it is on a shown line.
    pub current_match: Option<(u16, Range<u16>)>,
    /// How many lines the view is scrolled up into the scrollback.
    pub display_offset: usize,
}

/// One cell, its colours already resolved: inverse swapped, dim and bold-as-bright applied.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameCell {
    /// The cell's character.
    pub ch: char,
    /// The zero-width characters that join it, if any.
    pub extra: Option<String>,
    /// The colour its text is drawn in.
    pub fg: Rgb,
    /// The colour behind it.
    pub bg: Rgb,
    /// How its text is drawn.
    pub style: CellStyle,
}

/// How a cell's text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
#[allow(clippy::struct_excessive_bools)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub dim: bool,
    /// The cell holds a character two columns wide.
    pub wide: bool,
    /// The cell is the second column of a wide character, or the space left for one at a line's end.
    pub spacer: bool,
    /// The cell is part of an OSC 8 hyperlink.
    pub link: bool,
}

/// Where the cursor is drawn, on a shown line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameCursor {
    pub line: u16,
    pub col: u16,
    pub shape: CursorShape,
}

/// The cursor's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Bar,
    HollowBlock,
}
