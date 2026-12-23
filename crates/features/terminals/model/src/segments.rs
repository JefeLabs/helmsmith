//! A row as the desktop shapes it: in segments that each start at their own column, so a
//! character two columns wide, and every cell after it, sits where the grid puts it.

use crate::frame::{CellStyle, FrameCell, Rgb};

/// A stretch of a row shaped as one line of text and painted at its column.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// The column the segment starts at.
    pub col: u16,
    /// Its text.
    pub text: String,
    /// Its runs, in order: the byte length of each, its style and its colour.
    pub runs: Vec<(usize, CellStyle, Rgb)>,
}

/// The row in segments: a new segment starts at each wide cell and after it, and spacer cells
/// are skipped, so each segment can be painted at its own column.
#[must_use]
pub fn row_segments(row: &[FrameCell]) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut current: Option<Segment> = None;
    for (col, cell) in (0u16..).zip(row) {
        if cell.style.spacer {
            continue;
        }
        if cell.style.wide {
            segments.extend(current.take());
            let mut wide = Segment {
                col,
                text: String::new(),
                runs: Vec::new(),
            };
            push_cell(&mut wide, cell);
            segments.push(wide);
            continue;
        }
        let segment = current.get_or_insert_with(|| Segment {
            col,
            text: String::new(),
            runs: Vec::new(),
        });
        push_cell(segment, cell);
    }
    segments.extend(current);
    segments
}

/// Adds a cell's text to the segment, joining the last run when its style and colour match.
fn push_cell(segment: &mut Segment, cell: &FrameCell) {
    let before = segment.text.len();
    segment.text.push(cell.ch);
    if let Some(extra) = &cell.extra {
        segment.text.push_str(extra);
    }
    let len = segment.text.len() - before;
    match segment.runs.last_mut() {
        Some((run_len, style, fg)) if *style == cell.style && *fg == cell.fg => *run_len += len,
        _ => segment.runs.push((len, cell.style, cell.fg)),
    }
}
