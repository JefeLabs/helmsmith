//! What the Agent defaults groups that ask the daemon's programs share (the
//! Isolation group's Check and Build image, the Sandbox part's Check, the
//! Agent programs group's Check again, Try again and Install): the sentence a
//! failed program command leaves under its control, and the log line of how
//! one ended.

use std::fmt::Debug;

use crate::intent_vm::intent_error_text;
use crate::view_models::DAEMON_SILENT_TEXT;
use crate::views::command_slot::CommandOutcome;

/// The names a person reads in lower case wherever they are written, at the
/// start of a sentence too.
const LOWER_CASE_NAMES: [&str; 2] = ["agy", "mise"];

/// Why a program command that ended in `outcome` failed, to show under its
/// control; `None` when the daemon answered. A refusal reads as
/// [`intent_error_text`] says it, except that a sentence that begins with
/// agy or mise keeps the name in lower case.
pub(super) fn failure_text<T>(outcome: &CommandOutcome<T>) -> Option<String> {
    match outcome {
        CommandOutcome::Answered(_) => None,
        CommandOutcome::Error(e) => Some(lower_case_name_kept(intent_error_text(e))),
        CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
            Some(DAEMON_SILENT_TEXT.to_owned())
        }
    }
}

/// `text` with its first letter lower case again when its first word is
/// one of [`LOWER_CASE_NAMES`], which [`intent_error_text`] capitalized.
fn lower_case_name_kept(text: String) -> String {
    let Some(first) = text.chars().next() else {
        return text;
    };
    let lowered = format!(
        "{}{}",
        first.to_ascii_lowercase(),
        &text[first.len_utf8()..]
    );
    let begins_with_a_name = LOWER_CASE_NAMES.iter().any(|name| {
        lowered
            .strip_prefix(name)
            .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    });
    if begins_with_a_name {
        lowered
    } else {
        text
    }
}

/// Logs how the program command pressed for `control` ended, by its kind
/// only.
pub(super) fn log_program_end<K: Debug, T>(control: K, outcome: &CommandOutcome<T>) {
    let silent = match outcome {
        CommandOutcome::Answered(_) => {
            tracing::debug!(?control, "program command answered");
            return;
        }
        CommandOutcome::Error(e) => {
            tracing::warn!(?control, error = %e.logged(), "a program command failed");
            return;
        }
        CommandOutcome::TimedOut => "the daemon did not answer a program command",
        CommandOutcome::Disconnected => "the connection dropped during a program command",
    };
    tracing::warn!(?control, "{silent}");
}

#[cfg(test)]
mod tests {
    use super::lower_case_name_kept;

    #[test]
    fn only_a_first_word_that_is_a_lower_case_name_turns_back() {
        let kept = |text: &str| lower_case_name_kept(text.to_owned());
        assert_eq!(kept("Agy is not held."), "agy is not held.");
        assert_eq!(
            kept("Agy's sign-in is refused."),
            "agy's sign-in is refused."
        );
        assert_eq!(
            kept("Mise failed with exit status 1"),
            "mise failed with exit status 1"
        );
        assert_eq!(kept("Mise"), "mise");
        assert_eq!(kept("Miserable."), "Miserable.");
        assert_eq!(kept("Agyle."), "Agyle.");
        assert_eq!(kept("Git could not push."), "Git could not push.");
        assert_eq!(kept("The agy sign-in."), "The agy sign-in.");
    }
}
