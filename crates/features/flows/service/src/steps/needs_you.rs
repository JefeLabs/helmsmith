//! The line a step agent ends its message with when it needs the person.

/// The words that begin a step agent's line when it needs the person.
/// Confirmed by the recording.
pub const NEEDS_YOU: &str = "NEEDS YOU:";

/// The most characters of the question kept.
const QUESTION_MAX: usize = 2_000;

/// The question of `reply`'s last non-empty line when that line begins
/// with [`NEEDS_YOU`] (trimmed, at most 2,000 characters, cut between
/// characters); `Some("")` for the words alone; `None` otherwise.
pub fn needs_you_line(reply: &str) -> Option<String> {
    let last = reply.lines().rev().find(|line| !line.trim().is_empty())?;
    let question = last.trim_start().strip_prefix(NEEDS_YOU)?;
    Some(question.trim().chars().take(QUESTION_MAX).collect())
}
