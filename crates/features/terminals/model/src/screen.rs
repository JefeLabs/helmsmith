//! The terminal's screen: `alacritty_terminal`'s grid and `vte`'s parser, fed the shell's bytes.

use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::{ClipboardType, Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, Color, NamedColor, Processor};

use crate::frame::{CellStyle, CursorShape, Frame, FrameCell, FrameCursor, Rgb};
use crate::links;
use crate::osc::OscGuard;
use crate::palette::Palette;

/// The lines of scrollback the app keeps for each terminal.
pub const SCROLLBACK_LINES: usize = 10_000;

/// The most columns or rows a grid has: the daemon refuses a larger size.
const MAX_SIDE: u16 = 1000;

/// What a dim colour keeps of its value.
const DIM_FACTOR: f32 = 0.66;

/// A grid's size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
}

impl GridSize {
    /// The size raised to at least 2 x 1 and cut to at most 1000 x 1000.
    fn bounded(self) -> Self {
        Self {
            cols: self.cols.clamp(2, MAX_SIDE),
            rows: self.rows.clamp(1, MAX_SIDE),
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

/// The grid that fits `width` x `height` pixels of cells `cell_w` x `cell_h`; at least 2 x 1,
/// and at most 1000 x 1000.
#[must_use]
pub fn grid_size_for(width: f32, height: f32, cell_w: f32, cell_h: f32) -> GridSize {
    fn cells(length: f32, cell: f32) -> u16 {
        if !(cell > 0.0 && length > 0.0) {
            return 0;
        }
        let count = (length / cell).floor();
        if count >= f32::from(MAX_SIDE) {
            MAX_SIDE
        } else {
            // In 0..1000 here, so the conversion is exact.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let whole = count as u16;
            whole
        }
    }
    GridSize {
        cols: cells(width, cell_w),
        rows: cells(height, cell_h),
    }
    .bounded()
}

/// A place in the grid. `line` 0 is the top line of the screen when it is not scrolled; a
/// negative line is in the scrollback. So a shown row `r` is the line `r - display_offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridPoint {
    pub line: i32,
    pub col: u16,
}

/// How much a selection takes from where it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectKind {
    /// Cell by cell.
    Simple,
    /// Whole words.
    Word,
    /// Whole lines.
    Line,
}

/// An OSC 52 copy: `primary` when it named the selection (`ClipboardType::Selection`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub text: String,
    pub primary: bool,
}

type ColorFormat = Arc<dyn Fn(ansi::Rgb) -> String + Send + Sync>;
type SizeFormat = Arc<dyn Fn(WindowSize) -> String + Send + Sync>;

/// An answer the terminal asked to send, in the order it was asked.
enum Reply {
    Text(String),
    Color(usize, ColorFormat),
    Size(SizeFormat),
}

/// What the terminal asked for since the last take.
#[derive(Default)]
struct Pending {
    /// While set, every event is dropped: replayed output is drawn, never answered.
    muted: bool,
    replies: Vec<Reply>,
    copied: Option<Copied>,
}

/// The terminal's events, kept for the screen to take.
#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Pending>>);

impl Listener {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let mut pending = self.lock();
        if pending.muted {
            return;
        }
        match event {
            Event::PtyWrite(text) => pending.replies.push(Reply::Text(text)),
            Event::ColorRequest(index, format) => pending.replies.push(Reply::Color(index, format)),
            Event::TextAreaSizeRequest(format) => pending.replies.push(Reply::Size(format)),
            Event::ClipboardStore(kind, text) => {
                pending.copied = Some(Copied {
                    text,
                    primary: kind == ClipboardType::Selection,
                });
            }
            _ => {}
        }
    }
}

/// The search the person is running.
struct SearchState {
    regex: RegexSearch,
    matches: Vec<Match>,
    current: Option<usize>,
}

/// One terminal's screen: its grid, its scrollback and its parser.
pub struct Screen {
    term: Term<Listener>,
    processor: Processor,
    listener: Listener,
    palette: Palette,
    size: GridSize,
    cell_px: (u16, u16),
    search: Option<SearchState>,
    /// Output came since the search's matches were found.
    search_stale: bool,
    osc: OscGuard,
}

fn config() -> Config {
    Config {
        scrolling_history: SCROLLBACK_LINES,
        osc52: Osc52::OnlyCopy,
        kitty_keyboard: false,
        ..Config::default()
    }
}

fn point_of(at: GridPoint) -> Point {
    Point::new(Line(at.line), Column(usize::from(at.col)))
}

fn rgb_of(rgb: ansi::Rgb) -> Rgb {
    Rgb(rgb.r, rgb.g, rgb.b)
}

fn ansi_rgb(rgb: Rgb) -> ansi::Rgb {
    ansi::Rgb {
        r: rgb.0,
        g: rgb.1,
        b: rgb.2,
    }
}

fn dim(rgb: Rgb) -> Rgb {
    // A channel times 0.66 stays in 0..=255.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let channel = |value: u8| (f32::from(value) * DIM_FACTOR).round() as u8;
    Rgb(channel(rgb.0), channel(rgb.1), channel(rgb.2))
}

/// A column count as the frame's `u16`; a grid never has more than 1000 columns.
fn col16(col: usize) -> u16 {
    u16::try_from(col).unwrap_or(u16::MAX)
}

impl Screen {
    /// An empty screen of `size` (at least 2 x 1) drawn with `palette`.
    #[must_use]
    pub fn new(size: GridSize, palette: Palette) -> Self {
        let size = size.bounded();
        let listener = Listener::default();
        Self {
            term: Term::new(config(), &size, listener.clone()),
            processor: Processor::new(),
            listener,
            palette,
            size,
            cell_px: (0, 0),
            search: None,
            search_stale: false,
            osc: OscGuard::default(),
        }
    }

    /// Draws with `palette` from now on.
    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
    }

    /// Feeds the shell's bytes. A sequence cut between two calls is kept until its end comes.
    pub fn feed(&mut self, bytes: &[u8]) {
        let bytes = self.osc.pass(bytes);
        self.processor.advance(&mut self.term, &bytes);
        self.search_stale = true;
    }

    /// Feeds replayed bytes: drawn as `feed` draws them, with replies and copies switched off,
    /// so nothing is queued for `take_replies` or `take_copied`.
    pub fn feed_replay(&mut self, bytes: &[u8]) {
        self.listener.lock().muted = true;
        self.feed(bytes);
    }

    /// The replay is over: flushes a synchronized update it left open, still muted, then
    /// switches replies and copies back on.
    pub fn end_replay(&mut self) {
        self.listener.lock().muted = true;
        self.flush_sync();
        self.listener.lock().muted = false;
    }

    /// When a synchronized update (`ESC[?2026h`) left open must be drawn anyway: the parser's
    /// own deadline, 150 ms after its start. It may already have passed.
    #[must_use]
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.processor.sync_timeout().sync_timeout()
    }

    /// Draws the open synchronized update now.
    pub fn flush_sync(&mut self) {
        if self.sync_deadline().is_some() {
            self.processor.stop_sync(&mut self.term);
            self.search_stale = true;
        }
    }

    /// What the terminal asked to answer, to send as input, in the order it asked.
    pub fn take_replies(&mut self) -> Vec<u8> {
        let replies = std::mem::take(&mut self.listener.lock().replies);
        let mut bytes = Vec::new();
        for reply in replies {
            let text = match reply {
                Reply::Text(text) => text,
                Reply::Color(index, format) => format(ansi_rgb(self.color_at(index))),
                Reply::Size(format) => format(self.window_size()),
            };
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes
    }

    /// What a program asked to copy (OSC 52), the last copy since the last take. A request to
    /// read the clipboard is never answered.
    pub fn take_copied(&mut self) -> Option<Copied> {
        self.listener.lock().copied.take()
    }

    /// Resizes the grid (to at least 2 x 1) whose cells are `cell_px` pixels wide and high.
    pub fn resize(&mut self, size: GridSize, cell_px: (u16, u16)) {
        let size = size.bounded();
        self.cell_px = cell_px;
        if size != self.size {
            self.size = size;
            self.term.resize(size);
            self.search_stale = true;
        }
    }

    /// A fresh terminal of the same size, and a fresh parser, so a sequence half-parsed before a
    /// replay is not carried into it; replies and copies switched off until `end_replay`.
    pub fn reset(&mut self) {
        self.listener.lock().muted = true;
        self.term = Term::new(config(), &self.size, self.listener.clone());
        self.processor = Processor::new();
        self.osc = OscGuard::default();
        self.search = None;
    }

    /// The modes the program running in the terminal set.
    #[must_use]
    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    /// The grid's size, without a frame.
    #[must_use]
    pub fn size(&self) -> GridSize {
        self.size
    }

    /// How many lines the view is scrolled up into the scrollback, without a frame.
    #[must_use]
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Where the cursor is drawn on a shown line, without a frame; `None` when it is hidden or
    /// scrolled away.
    #[must_use]
    pub fn cursor(&self) -> Option<FrameCursor> {
        self.frame_cursor(self.display_offset())
    }

    /// Scrolls the view by `delta` lines: negative goes up into the scrollback.
    pub fn scroll_lines(&mut self, delta: i32) {
        self.term
            .scroll_display(Scroll::Delta(delta.saturating_neg()));
    }

    /// Scrolls the view back to the live screen.
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// Starts a selection at `at`.
    pub fn select(&mut self, at: GridPoint, kind: SelectKind) {
        let kind = match kind {
            SelectKind::Simple => SelectionType::Simple,
            SelectKind::Word => SelectionType::Semantic,
            SelectKind::Line => SelectionType::Lines,
        };
        let point = self.clamped(at);
        self.term.selection = Some(Selection::new(kind, point, Side::Left));
    }

    /// Moves the selection's end to `to`, that cell included.
    pub fn extend_selection(&mut self, to: GridPoint) {
        let point = self.clamped(to);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, Side::Right);
        }
    }

    /// Drops the selection.
    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    /// The selected text, if anything is selected.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        self.term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Sets the text searched for (plain text, case-insensitive); the number of matches.
    pub fn search(&mut self, text: &str) -> usize {
        self.search = None;
        if text.is_empty() {
            return 0;
        }
        let Ok(regex) = RegexSearch::new(&format!("(?i){}", regex::escape(text))) else {
            return 0;
        };
        self.search = Some(SearchState {
            regex,
            matches: Vec::new(),
            current: None,
        });
        self.rescan_search();
        self.search
            .as_ref()
            .map_or(0, |search| search.matches.len())
    }

    /// Moves to the next or the previous match, scrolling it into view; its index and the count.
    pub fn next_match(&mut self, forward: bool) -> Option<(usize, usize)> {
        self.update_search();
        let search = self.search.as_mut()?;
        let count = search.matches.len();
        if count == 0 {
            return None;
        }
        let index = match (search.current, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(at), true) => (at + 1) % count,
            (Some(at), false) => (at + count - 1) % count,
        };
        search.current = Some(index);
        let start = *search.matches[index].start();
        self.term.scroll_to_point(start);
        Some((index, count))
    }

    /// Drops the search and its matches.
    pub fn clear_search(&mut self) {
        self.search = None;
    }

    /// The http or https link under `at`: an OSC 8 hyperlink, else a URL in the line's text.
    #[must_use]
    pub fn link_at(&self, at: GridPoint) -> Option<String> {
        self.link_span(at).map(|(link, _)| link)
    }

    /// [`Self::link_at`], with the columns of `at`'s line the link covers.
    #[must_use]
    pub fn link_span(&self, at: GridPoint) -> Option<(String, Range<u16>)> {
        if !self.in_grid(at) {
            return None;
        }
        let point = point_of(at);
        let row = &self.term.grid()[point.line];
        if let Some(link) = row[point.column].hyperlink() {
            if !links::is_web(link.uri()) {
                return None;
            }
            let same = |col: usize| row[Column(col)].hyperlink().as_ref() == Some(&link);
            let first = (0..point.column.0)
                .rev()
                .take_while(|col| same(*col))
                .last()
                .unwrap_or(point.column.0);
            let end = (point.column.0..self.term.columns())
                .take_while(|col| same(*col))
                .last()
                .map_or(point.column.0 + 1, |last| last + 1);
            return Some((link.uri().to_owned(), col16(first)..col16(end)));
        }
        let mut text = String::new();
        let mut cols = Vec::new();
        for col in 0..self.term.columns() {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            for _ in 0..cell.c.len_utf8() {
                cols.push(col);
            }
            text.push(cell.c);
        }
        let col = usize::from(at.col);
        links::web_links(&text).into_iter().find_map(|range| {
            let first = *cols.get(range.start)?;
            let last = *cols.get(range.end.checked_sub(1)?)?;
            (first..=last)
                .contains(&col)
                .then(|| (text[range].to_owned(), col16(first)..col16(last + 1)))
        })
    }

    /// The screen as it is shown.
    #[must_use]
    pub fn frame(&self) -> Frame {
        let offset = self.term.grid().display_offset();
        let rows = (0..self.size.rows)
            .map(|row| self.frame_row(self.line_of(row, offset)))
            .collect();
        Frame {
            size: self.size,
            rows,
            cursor: self.frame_cursor(offset),
            selection: self.frame_selection(offset),
            matches: self.frame_matches(offset, false),
            current_match: self.frame_matches(offset, true).into_iter().next(),
            display_offset: offset,
        }
    }

    /// The grid line a shown row holds.
    fn line_of(&self, row: u16, offset: usize) -> Line {
        let offset = i32::try_from(offset).unwrap_or(i32::MAX);
        Line(i32::from(row) - offset)
    }

    /// The shown row a grid line is on, if it is shown.
    fn row_of(&self, line: Line, offset: usize) -> Option<u16> {
        let offset = i32::try_from(offset).ok()?;
        let row = u16::try_from(line.0.checked_add(offset)?).ok()?;
        (row < self.size.rows).then_some(row)
    }

    fn in_grid(&self, at: GridPoint) -> bool {
        let line = Line(at.line);
        line >= self.term.topmost_line()
            && line <= self.term.bottommost_line()
            && usize::from(at.col) < self.term.columns()
    }

    fn clamped(&self, at: GridPoint) -> Point {
        point_of(at).grid_clamp(&self.term, Boundary::Grid)
    }

    fn frame_row(&self, line: Line) -> Vec<FrameCell> {
        let row = &self.term.grid()[line];
        (0..self.term.columns())
            .map(|col| self.frame_cell(&row[Column(col)]))
            .collect()
    }

    fn frame_cell(&self, cell: &Cell) -> FrameCell {
        let flags = cell.flags;
        let bold = flags.contains(Flags::BOLD);
        let dimmed = flags.contains(Flags::DIM);
        let mut fg = self.resolve(cell.fg, bold, dimmed);
        let mut bg = self.resolve(cell.bg, false, false);
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        let extra = cell
            .zerowidth()
            .filter(|chars| !chars.is_empty())
            .map(|chars| chars.iter().collect::<String>());
        FrameCell {
            ch: cell.c,
            extra,
            fg,
            bg,
            style: CellStyle {
                bold,
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                strike: flags.contains(Flags::STRIKEOUT),
                dim: dimmed,
                wide: flags.contains(Flags::WIDE_CHAR),
                spacer: flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER),
                link: cell.hyperlink().is_some(),
            },
        }
    }

    /// A cell's colour: a bold normal colour draws as its bright twin, a dim one darker.
    fn resolve(&self, color: Color, bold: bool, dimmed: bool) -> Rgb {
        let rgb = match color {
            Color::Spec(rgb) => rgb_of(rgb),
            Color::Indexed(index) => {
                let index = if bold && index < 8 { index + 8 } else { index };
                self.color_at(usize::from(index))
            }
            Color::Named(name) => {
                let name = if bold && !dimmed {
                    name.to_bright()
                } else {
                    name
                };
                self.color_at(name as usize)
            }
        };
        if dimmed {
            dim(rgb)
        } else {
            rgb
        }
    }

    /// The colour at an index of the terminal's table: a program's own first, then the palette.
    fn color_at(&self, index: usize) -> Rgb {
        if let Some(Some(rgb)) =
            (index < alacritty_terminal::term::color::COUNT).then(|| self.term.colors()[index])
        {
            return rgb_of(rgb);
        }
        let palette = &self.palette;
        match index {
            0..=255 => palette.indexed(u8::try_from(index).unwrap_or(0)),
            i if i == NamedColor::Background as usize => palette.background,
            i if i == NamedColor::Cursor as usize => palette.cursor,
            i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
                dim(palette.ansi[i - NamedColor::DimBlack as usize])
            }
            i if i == NamedColor::DimForeground as usize => dim(palette.foreground),
            _ => palette.foreground,
        }
    }

    fn window_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.size.rows,
            num_cols: self.size.cols,
            cell_width: self.cell_px.0,
            cell_height: self.cell_px.1,
        }
    }

    fn frame_cursor(&self, offset: usize) -> Option<FrameCursor> {
        let cursor = self.term.renderable_content().cursor;
        let shape = match cursor.shape {
            ansi::CursorShape::Hidden => return None,
            ansi::CursorShape::Block => CursorShape::Block,
            ansi::CursorShape::Underline => CursorShape::Underline,
            ansi::CursorShape::Beam => CursorShape::Bar,
            ansi::CursorShape::HollowBlock => CursorShape::HollowBlock,
        };
        Some(FrameCursor {
            line: self.row_of(cursor.point.line, offset)?,
            col: col16(cursor.point.column.0),
            shape,
        })
    }

    fn frame_selection(&self, offset: usize) -> Vec<(u16, Range<u16>)> {
        let Some(range) = self
            .term
            .selection
            .as_ref()
            .and_then(|s| s.to_range(&self.term))
        else {
            return Vec::new();
        };
        self.spans(range.start, range.end, range.is_block, offset)
    }

    /// The search's matches on the shown lines; only the current one when `current`.
    fn frame_matches(&self, offset: usize, current: bool) -> Vec<(u16, Range<u16>)> {
        let Some(search) = &self.search else {
            return Vec::new();
        };
        let chosen: Vec<&Match> = if current {
            search
                .current
                .and_then(|index| search.matches.get(index))
                .into_iter()
                .collect()
        } else {
            search.matches.iter().collect()
        };
        chosen
            .into_iter()
            .flat_map(|found| self.spans(*found.start(), *found.end(), false, offset))
            .collect()
    }

    /// The columns from `start` to `end`, both included, on each shown line they cross.
    fn spans(
        &self,
        start: Point,
        end: Point,
        block: bool,
        offset: usize,
    ) -> Vec<(u16, Range<u16>)> {
        let last_col = self.term.columns().saturating_sub(1);
        (start.line.0..=end.line.0)
            .filter_map(|line| {
                let row = self.row_of(Line(line), offset)?;
                let (from, to) = if block {
                    (
                        start.column.0.min(end.column.0),
                        start.column.0.max(end.column.0),
                    )
                } else {
                    (
                        if line == start.line.0 {
                            start.column.0
                        } else {
                            0
                        },
                        if line == end.line.0 {
                            end.column.0
                        } else {
                            last_col
                        },
                    )
                };
                Some((row, col16(from)..col16(to + 1)))
            })
            .collect()
    }

    /// Finds the search's matches again when output came since they were found: once for any
    /// number of feeds, so a caller feeding many chunks finds them once, after the last.
    /// Nothing while no search runs.
    pub fn update_search(&mut self) {
        if self.search_stale {
            self.rescan_search();
        }
    }

    /// Finds the search's matches again, in the whole grid.
    fn rescan_search(&mut self) {
        self.search_stale = false;
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let start = Point::new(self.term.topmost_line(), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        search.matches =
            RegexIter::new(start, end, Direction::Right, &self.term, &mut search.regex).collect();
        search.current = search.current.filter(|index| *index < search.matches.len());
    }
}
