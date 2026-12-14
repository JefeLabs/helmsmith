//! What a monitor's prompt-based operation says: the sheet that sets what a
//! monitor runs when it alerts, the lines of a monitor's row in the Alerts
//! entry, and an alert's line from the newest call started from it. Derived
//! without GPUI so it can be unit-tested.
//!
//! A monitor runs only an operation that opens a chat: the daemon makes no
//! intent by itself, so the sheet lists none and says why. What a service or
//! a person typed (a monitor's label, an operation's label, a follow-up's
//! note, a call's reason) is shown as one clean line ([`shown_text`]).

use smithagents_core::prompt_operation::{
    CallState, CapSetting, MonitorFollowUp, OnAlert, OperationCall, PromptOperation,
};

use crate::operation_form_vm::cap_text;
use crate::operations::OperationsModel;
use crate::operations_vm::operation_name;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

/// The button on a monitor's row that opens the sheet.
pub const WHEN_IT_ALERTS_LABEL: &str = "When it alerts…";
pub const OPERATION_LABEL: &str = "Operation";
pub const RUN_CAP_LABEL: &str = "Run cap";
/// The `Operation` choice that runs nothing.
pub const NO_OPERATION_LABEL: &str = "None";
pub const SAVE_LABEL: &str = "Save";
pub const ON_ALERT_TEXT: &str = "The operation runs once for each alert this monitor raises, with no call sheet first, and you are told what it started.";
pub const CONTAINER_TEXT: &str = "An operation that opens a chat runs by itself only while the runtime's new agents work in a container, or in a sandbox as worktree agents.";
pub const NO_INTENT_TEXT: &str =
    "An operation that makes an intent is not listed: a monitor never makes an intent by itself.";
/// The `Operation` choice of an operation set that the app does not hold.
pub const UNLISTED_TEXT: &str = "A prompt-based operation this app does not list";
/// What the sheet says while the plugins could not be read at connect.
pub const PLUGINS_UNREAD_TEXT: &str =
    "The plugins could not be read, so the operations this monitor can run are not known.";
/// What a save that got no answer says.
pub const ON_ALERT_SILENT_TEXT: &str = "The daemon did not answer in time. Look at the monitor's row in Alerts to see whether it changed.";

/// [`UNLISTED_TEXT`] inside a row's line.
const UNLISTED_IN_LINE: &str = "a prompt-based operation this app does not list";

fn shown_label(text: &str) -> String {
    shown_text(text, MAX_SHOWN_LABEL_CHARS)
}

/// `When <monitor> alerts`.
pub fn sheet_title(monitor: &str) -> String {
    format!("When {} alerts", shown_label(monitor))
}

/// `What this monitor runs could not be read: <reason>`.
pub fn unread_text(reason: &str) -> String {
    format!(
        "What this monitor runs could not be read: {}",
        shown_text(reason, MAX_SHOWN_MESSAGE_CHARS)
    )
}

/// `Saved what <monitor> runs when it alerts.`
pub fn saved_text(monitor: &str) -> String {
    format!("Saved what {} runs when it alerts.", shown_label(monitor))
}

/// `<monitor> runs no operation when it alerts now.`
pub fn removed_text(monitor: &str) -> String {
    format!(
        "{} runs no operation when it alerts now.",
        shown_label(monitor)
    )
}

/// A monitor row's lines: `When it alerts: <label>` (or `When it alerts: a
/// prompt-based operation this app does not list`), `Run cap: <cap>.
/// Automatic runs in the last 24 hours: <k>.`, then the note when there is
/// one. The run cap's default is named only once the caps are read.
pub fn follow_up_lines(follow_up: &MonitorFollowUp, operations: &OperationsModel) -> Vec<String> {
    let name = operations
        .operation(&follow_up.on_alert.operation_id)
        .map_or_else(|| UNLISTED_IN_LINE.to_owned(), operation_name);
    let default = operations.caps().map(|caps| caps.run_cap);
    let mut lines = vec![
        format!("When it alerts: {name}"),
        format!(
            "Run cap: {}. Automatic runs in the last 24 hours: {}.",
            cap_text(follow_up.on_alert.run_cap.clone(), default),
            follow_up.runs_last_day
        ),
    ];
    lines.extend(
        follow_up
            .note
            .as_deref()
            .map(|note| shown_text(note, MAX_SHOWN_MESSAGE_CHARS))
            .filter(|note| !note.is_empty()),
    );
    lines
}

/// An alert's line from the newest call started from it: `Operation
/// <label>: starting.`, `…: started an agent.`, `…: made an intent.`,
/// `…: <reason>`, or with no reason `…: not run.` / `…: failed.`
pub fn alert_line(call: &OperationCall) -> String {
    let label = Some(shown_label(&call.label))
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| shown_label(&call.operation_id));
    let reason = || {
        call.reason
            .as_deref()
            .map(|reason| shown_text(reason, MAX_SHOWN_MESSAGE_CHARS))
            .filter(|reason| !reason.is_empty())
    };
    let what = match call.state {
        CallState::Starting => "starting.".to_owned(),
        CallState::Started if call.intent_id.is_some() => "made an intent.".to_owned(),
        CallState::Started => "started an agent.".to_owned(),
        CallState::NotRun => reason().unwrap_or_else(|| "not run.".to_owned()),
        CallState::Failed => reason().unwrap_or_else(|| "failed.".to_owned()),
    };
    format!("Operation {label}: {what}")
}

/// The `Operation` menu: `None`, the operations offered, then the one
/// `chosen` when it is none of them: its label when the model holds it
/// (`held`, an `intent` one set through the API among them), checked and
/// offered only as it is; [`UNLISTED_TEXT`] when the model does not hold it.
pub fn operation_items(
    chosen: Option<&str>,
    offered: &[&PromptOperation],
    held: Option<&PromptOperation>,
) -> Vec<(Option<String>, String)> {
    let mut items = vec![(None, NO_OPERATION_LABEL.to_owned())];
    items.extend(
        offered
            .iter()
            .map(|operation| (Some(operation.id.clone()), operation_name(operation))),
    );
    if let Some(id) = chosen.filter(|id| !offered.iter().any(|operation| operation.id == *id)) {
        let text = held
            .filter(|operation| operation.id == id)
            .map_or_else(|| UNLISTED_TEXT.to_owned(), operation_name);
        items.push((Some(id.to_owned()), text));
    }
    items
}

/// What Save sends, from what the sheet read and what is chosen now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnAlertChange {
    /// The operation chosen, with the run cap chosen.
    Set(OnAlert),
    /// The operation read is taken off.
    Remove,
    /// What is chosen is what was read.
    Nothing,
}

/// [`OnAlertChange::Set`] when an operation is chosen and it or its run cap
/// differs from what was read, [`OnAlertChange::Remove`] when `None` is
/// chosen over an operation read, else [`OnAlertChange::Nothing`].
pub fn change(read: Option<&OnAlert>, chosen: Option<&str>, run_cap: CapSetting) -> OnAlertChange {
    match (read, chosen) {
        (None, None) => OnAlertChange::Nothing,
        (Some(_), None) => OnAlertChange::Remove,
        (Some(read), Some(id)) if read.operation_id == id && read.run_cap == run_cap => {
            OnAlertChange::Nothing
        }
        (_, Some(id)) => OnAlertChange::Set(OnAlert {
            operation_id: id.to_owned(),
            run_cap,
        }),
    }
}
