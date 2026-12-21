//! What a run stores, measured: a step's output preview, and the lengths
//! the running size is kept with.

use serde::Serialize;

use crate::rows::runs::StepRow;

/// The characters of a step's output a preview keeps.
pub(crate) const PREVIEW_CHARS: usize = 2_000;

/// The sentence of a run whose stored data would pass its cap.
pub(crate) const TOO_LARGE: &str = "The run's data grew past 8 MB, so the run stopped.";

/// The first 2,000 characters of `text`, cut between characters.
pub fn preview(text: &str) -> &str {
    match text.char_indices().nth(PREVIEW_CHARS) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

/// Counts the bytes written to it.
struct Counter(usize);

impl std::io::Write for Counter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The length of `value` written as JSON, as the state is stored.
pub(crate) fn json_len<T: Serialize + ?Sized>(value: &T) -> usize {
    let mut counter = Counter(0);
    // Writing to a counter fails only for a value JSON cannot hold (a
    // map with keys that are not strings), which no state value is; such a
    // value would count as nothing here and fail the state's own write.
    match serde_json::to_writer(&mut counter, value) {
        Ok(()) => counter.0,
        Err(_) => 0,
    }
}

/// The texts of a step row, in bytes.
pub(crate) fn row_texts(row: &StepRow) -> usize {
    [
        &row.input_text,
        &row.output_text,
        &row.output_json,
        &row.error_message,
        &row.note,
    ]
    .iter()
    .map(|text| text.as_ref().map_or(0, String::len))
    .sum::<usize>()
        + row.needs_you.as_ref().map_or(0, |n| n.message.len())
}

/// Everything stored for a run: its state's JSON, its rows' texts, and the
/// flow's output once it is kept.
pub(crate) fn stored_size(state_json: &str, rows: &[StepRow], run_output: Option<&str>) -> usize {
    state_json.len() + rows.iter().map(row_texts).sum::<usize>() + run_output.map_or(0, str::len)
}
