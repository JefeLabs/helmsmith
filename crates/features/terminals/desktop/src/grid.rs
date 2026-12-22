//! Painting a terminal's [`Frame`]: each row's backgrounds, the selection and the search
//! matches, the text in segments that each start at their own column, then the cursor.

use std::ops::Range;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    fill, outline, point, px, size, App, BorderStyle, Bounds, FontStyle, FontWeight, Hsla, Pixels,
    Rgba, SharedString, StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window,
};
use helmsmith_terminals_model::{
    row_segments, CursorShape, Frame, FrameCell, Palette, Rgb, Segment,
};

use crate::metrics::CellMetrics;

/// How opaque a search match other than the current one is.
const OTHER_MATCH_ALPHA: f32 = 0.4;
/// A bar cursor's width and an underline cursor's height.
const CURSOR_LINE: Pixels = px(2.);

/// What one row paints.
pub(crate) struct RowPaint {
    /// Runs of cells whose background is not the default: columns and colour.
    pub backgrounds: Vec<(Range<u16>, Rgb)>,
    pub segments: Vec<Segment>,
}

/// The row's background runs, merged where neighbours share a colour, the default left out,
/// and its text segments.
pub(crate) fn row_paint(row: &[FrameCell], default_bg: Rgb) -> RowPaint {
    let mut backgrounds: Vec<(Range<u16>, Rgb)> = Vec::new();
    for (col, cell) in (0u16..).zip(row) {
        if cell.bg == default_bg {
            continue;
        }
        match backgrounds.last_mut() {
            Some((range, colour)) if range.end == col && *colour == cell.bg => range.end = col + 1,
            _ => backgrounds.push((col..col + 1, cell.bg)),
        }
    }
    RowPaint {
        backgrounds,
        segments: row_segments(row),
    }
}

/// How the cursor is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorPaint {
    Fill,
    Outline,
    Bar,
    Underline,
}

/// The cursor's paint: any shape is an outline while the view is not focused.
pub(crate) fn cursor_paint(shape: CursorShape, focused: bool) -> CursorPaint {
    if !focused {
        return CursorPaint::Outline;
    }
    match shape {
        CursorShape::Block => CursorPaint::Fill,
        CursorShape::HollowBlock => CursorPaint::Outline,
        CursorShape::Bar => CursorPaint::Bar,
        CursorShape::Underline => CursorPaint::Underline,
    }
}

/// `rgb` as the window paints it.
pub(crate) fn hsla(rgb: Rgb) -> Hsla {
    let channel = |value: u8| f32::from(value) / 255.0;
    Rgba {
        r: channel(rgb.0),
        g: channel(rgb.1),
        b: channel(rgb.2),
        a: 1.0,
    }
    .into()
}

/// The grid's cells, as the frame is painted.
struct Cells {
    origin: gpui_kit::Point<Pixels>,
    metrics: CellMetrics,
}

impl Cells {
    /// The bounds of `cols` on shown line `row`.
    fn span(&self, row: u16, cols: Range<u16>) -> Bounds<Pixels> {
        let width = self.metrics.width * f32::from(cols.end.saturating_sub(cols.start));
        Bounds::new(
            point(
                self.origin.x + self.metrics.width * f32::from(cols.start),
                self.origin.y + self.metrics.height * f32::from(row),
            ),
            size(width, self.metrics.height),
        )
    }
}

/// Paints `frame` in `bounds`, row by row: backgrounds, selection and matches, text, then the
/// cursor.
pub(crate) fn paint_frame(
    frame: &Frame,
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    palette: &Palette,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let font_family = cx.theme().mono_font_family.clone();
    let cells = Cells {
        origin: bounds.origin,
        metrics,
    };
    let rows: Vec<RowPaint> = frame
        .rows
        .iter()
        .map(|row| row_paint(row, palette.background))
        .collect();
    for (line, row) in (0u16..).zip(&rows) {
        for (cols, colour) in &row.backgrounds {
            window.paint_quad(fill(cells.span(line, cols.clone()), hsla(*colour)));
        }
    }
    let selection = hsla(palette.selection);
    for (line, cols) in &frame.selection {
        window.paint_quad(fill(cells.span(*line, cols.clone()), selection));
    }
    for (line, cols) in &frame.matches {
        let other = selection.opacity(OTHER_MATCH_ALPHA);
        window.paint_quad(fill(cells.span(*line, cols.clone()), other));
    }
    if let Some((line, cols)) = &frame.current_match {
        window.paint_quad(fill(cells.span(*line, cols.clone()), selection));
    }
    for (line, row) in (0u16..).zip(&rows) {
        for segment in &row.segments {
            paint_segment(segment, &cells, line, &font_family, None, window, cx);
        }
    }
    paint_cursor(frame, &cells, palette, &font_family, focused, window, cx);
}

/// Paints `segment` at its column on shown line `line`, each cell `metrics.width` wide; its
/// text in `colour` when one is given.
fn paint_segment(
    segment: &Segment,
    cells: &Cells,
    line: u16,
    font_family: &SharedString,
    colour: Option<Hsla>,
    window: &mut Window,
    cx: &mut App,
) {
    let runs: Vec<TextRun> = segment
        .runs
        .iter()
        .map(|(len, style, fg)| {
            let colour = colour.unwrap_or_else(|| hsla(*fg));
            let mut font = crate::metrics::terminal_font(font_family.clone());
            if style.bold {
                font.weight = FontWeight::BOLD;
            }
            if style.italic {
                font.style = FontStyle::Italic;
            }
            TextRun {
                len: *len,
                font,
                color: colour,
                background_color: None,
                underline: (style.underline || style.link).then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(colour),
                    wavy: false,
                }),
                strikethrough: style.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(colour),
                }),
            }
        })
        .collect();
    let shaped = window.text_system().shape_line(
        segment.text.clone().into(),
        cells.metrics.font_size,
        &runs,
        Some(cells.metrics.width),
    );
    let origin = cells.span(line, segment.col..segment.col).origin;
    if shaped
        .paint(
            origin,
            cells.metrics.height,
            TextAlign::Left,
            None,
            window,
            cx,
        )
        .is_err()
    {
        tracing::debug!("a terminal row could not be painted");
    }
}

/// Paints the frame's cursor, if it is shown.
fn paint_cursor(
    frame: &Frame,
    cells: &Cells,
    palette: &Palette,
    font_family: &SharedString,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(cursor) = frame.cursor else {
        return;
    };
    let cell = frame
        .rows
        .get(usize::from(cursor.line))
        .and_then(|row| row.get(usize::from(cursor.col)));
    let wide = cell.is_some_and(|cell| cell.style.wide);
    let end = cursor.col + if wide { 2 } else { 1 };
    let bounds = cells.span(cursor.line, cursor.col..end);
    let colour = hsla(palette.cursor);
    match cursor_paint(cursor.shape, focused) {
        CursorPaint::Fill => {
            window.paint_quad(fill(bounds, colour));
            if let Some(cell) = cell.filter(|cell| !cell.style.spacer) {
                let segment = Segment {
                    col: cursor.col,
                    text: cell.ch.to_string() + cell.extra.as_deref().unwrap_or_default(),
                    runs: vec![(
                        cell.ch.len_utf8() + cell.extra.as_ref().map_or(0, String::len),
                        cell.style,
                        cell.bg,
                    )],
                };
                let behind = Some(hsla(cell.bg));
                paint_segment(
                    &segment,
                    cells,
                    cursor.line,
                    font_family,
                    behind,
                    window,
                    cx,
                );
            }
        }
        CursorPaint::Outline => window.paint_quad(outline(bounds, colour, BorderStyle::Solid)),
        CursorPaint::Bar => {
            let bar = Bounds::new(bounds.origin, size(CURSOR_LINE, bounds.size.height));
            window.paint_quad(fill(bar, colour));
        }
        CursorPaint::Underline => {
            let y = bounds.origin.y + bounds.size.height - CURSOR_LINE;
            let line = Bounds::new(
                point(bounds.origin.x, y),
                size(bounds.size.width, CURSOR_LINE),
            );
            window.paint_quad(fill(line, colour));
        }
    }
}

/// Paints `marked`, the text an input method composes, over the cursor's cell, underlined.
pub(crate) fn paint_marked(
    frame: &Frame,
    marked: &str,
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    palette: &Palette,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(cursor) = frame.cursor else {
        return;
    };
    let font_family = cx.theme().mono_font_family.clone();
    let cells = Cells {
        origin: bounds.origin,
        metrics,
    };
    let style = helmsmith_terminals_model::CellStyle {
        underline: true,
        ..Default::default()
    };
    let segment = Segment {
        col: cursor.col,
        text: marked.to_owned(),
        runs: vec![(marked.len(), style, palette.foreground)],
    };
    let width = u16::try_from(marked.chars().count()).unwrap_or(u16::MAX);
    let behind = cells.span(cursor.line, cursor.col..cursor.col.saturating_add(width));
    window.paint_quad(fill(behind, hsla(palette.background)));
    paint_segment(
        &segment,
        &cells,
        cursor.line,
        &font_family,
        None,
        window,
        cx,
    );
}

/// Underlines the link under the pointer: columns `cols` of shown line `line`.
pub(crate) fn paint_link(
    line: u16,
    cols: Range<u16>,
    bounds: Bounds<Pixels>,
    metrics: CellMetrics,
    palette: &Palette,
    window: &mut Window,
) {
    let cells = Cells {
        origin: bounds.origin,
        metrics,
    };
    let span = cells.span(line, cols);
    let y = span.origin.y + span.size.height - px(1.);
    let under = Bounds::new(point(span.origin.x, y), size(span.size.width, px(1.)));
    window.paint_quad(fill(under, hsla(palette.foreground)));
}

#[cfg(test)]
mod tests {
    use helmsmith_terminals_model::{
        CellStyle, CursorShape, FrameCell, GridSize, Palette, Rgb, Screen,
    };

    use super::{cursor_paint, row_paint, CursorPaint};

    const DEFAULT: Rgb = Rgb(0, 0, 0);
    const RED: Rgb = Rgb(200, 0, 0);
    const BLUE: Rgb = Rgb(0, 0, 200);

    fn cell(bg: Rgb) -> FrameCell {
        FrameCell {
            ch: ' ',
            extra: None,
            fg: Rgb(255, 255, 255),
            bg,
            style: CellStyle::default(),
        }
    }

    #[test]
    fn backgrounds_merge_runs_of_one_colour_and_skip_the_default() {
        let row = [
            cell(DEFAULT),
            cell(RED),
            cell(RED),
            cell(DEFAULT),
            cell(BLUE),
        ];
        let painted = row_paint(&row, DEFAULT);
        assert_eq!(painted.backgrounds, vec![(1..3, RED), (4..5, BLUE)]);
    }

    #[test]
    fn a_wide_character_row_places_each_segment_at_its_column() {
        let white = Rgb(255, 255, 255);
        let palette = Palette::for_theme(true, white, DEFAULT, white, BLUE);
        let mut screen = Screen::new(GridSize { cols: 10, rows: 2 }, palette);
        screen.feed("日本x".as_bytes());
        let frame = screen.frame();
        let painted = row_paint(&frame.rows[0], DEFAULT);
        let cols: Vec<u16> = painted.segments.iter().map(|segment| segment.col).collect();
        assert_eq!(cols, vec![0, 2, 4]);
        assert!(painted.segments[2].text.starts_with('x'));
    }

    #[test]
    fn the_cursor_is_an_outline_when_unfocused() {
        assert_eq!(cursor_paint(CursorShape::Block, true), CursorPaint::Fill);
        assert_eq!(cursor_paint(CursorShape::Bar, true), CursorPaint::Bar);
        assert_eq!(
            cursor_paint(CursorShape::Underline, true),
            CursorPaint::Underline
        );
        assert_eq!(cursor_paint(CursorShape::Bar, false), CursorPaint::Outline);
        assert_eq!(
            cursor_paint(CursorShape::Block, false),
            CursorPaint::Outline
        );
    }
}
