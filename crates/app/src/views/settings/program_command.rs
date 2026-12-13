//! What the Agent defaults groups that ask the daemon's programs share (the
//! Isolation group's Check and Build image, the Sandbox part's Check): the
//! sentence a failed program command leaves under its control, and the log
//! line of how one ended.

use std::fmt::Debug;

use crate::intent_vm::intent_error_text;
use crate::view_models::DAEMON_SILENT_TEXT;
use crate::views::command_slot::CommandOutcome;

/// Why a program command that ended in `outcome` failed, to show under its
/// control; `None` when the daemon answered.
pub(super) fn failure_text<T>(outcome: &CommandOutcome<T>) -> Option<String> {
    match outcome {
        CommandOutcome::Answered(_) => None,
        CommandOutcome::Error(e) => Some(intent_error_text(e)),
        CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
            Some(DAEMON_SILENT_TEXT.to_owned())
        }
    }
}

/// Logs how the program command pressed for `control` ended, by its kind
/// only.
pub(super) fn log_program_end<K: Debug + Copy, T>(control: K, outcome: &CommandOutcome<T>) {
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
