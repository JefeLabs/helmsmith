//! What the app says of a prompt-based operation's call: the notice of an
//! automatic run's end, the count of a burst's rest, what the call was
//! given, and what the call sheet says of a preview and of Start. Derived
//! without GPUI so it can be unit-tested. The label, a record's id, a
//! resource's label, a repository's name and a reason are each shown as one
//! clean line ([`shown_text`]); the message is drawn line by line
//! ([`message_lines`]).

use std::time::Duration;

use helmsmith_protocol::agent::Repo;
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallStarter, CallState, OperationCall, OperationOutcome,
};
use helmsmith_protocol::text::{hidden, keep_lines};

use crate::plugins_model::PluginsModel;
use crate::record_actions_vm::{AGENT_STARTED_TEXT, INTENT_CREATED_TEXT};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{create_wait_placed, repo_title};

/// How many automatic runs one tell posts on their own; the rest are one count.
pub const MAX_RUN_NOTICES: usize = 3;
/// The title of the notice that counts a burst's rest.
pub const MORE_RUNS_TITLE: &str = "More automatic runs";
/// The text of a run that did not run or failed, when the daemon said nothing.
pub const NO_REASON_TEXT: &str = "The daemon gave no reason.";

/// How an automatic run ended, which sets its notice's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallNoticeKind {
    Started,
    NotRun,
    Failed,
}

/// The notice of an automatic run's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallNotice {
    pub kind: CallNoticeKind,
    pub title: String,
    pub text: String,
}

/// What an automatic run's end says: `Started by an alert: <label>` with where
/// its agent or intent is, `Not run: <label>` or `Failed: <label>` with the
/// reason, else [`NO_REASON_TEXT`]. `None` for a call still `starting`.
pub fn automatic_notice(call: &OperationCall) -> Option<CallNotice> {
    let label = shown_text(&call.label, MAX_SHOWN_LABEL_CHARS);
    let reason = || {
        call.reason
            .as_deref()
            .map(|reason| shown_text(reason, MAX_SHOWN_MESSAGE_CHARS))
            .filter(|reason| !reason.is_empty())
            .unwrap_or_else(|| NO_REASON_TEXT.to_owned())
    };
    let (kind, title, text) = match call.state {
        CallState::Starting => return None,
        CallState::Started => (
            CallNoticeKind::Started,
            format!("Started by an alert: {label}"),
            match call.outcome {
                OperationOutcome::Chat => AGENT_STARTED_TEXT,
                OperationOutcome::Intent => INTENT_CREATED_TEXT,
            }
            .to_owned(),
        ),
        CallState::NotRun => (
            CallNoticeKind::NotRun,
            format!("Not run: {label}"),
            reason(),
        ),
        CallState::Failed => (CallNoticeKind::Failed, format!("Failed: {label}"), reason()),
    };
    Some(CallNotice { kind, title, text })
}

/// `<n> more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts.`
/// (`1 more automatic run` for one).
pub fn more_runs_text(n: u64) -> String {
    let runs = if n == 1 { "run" } else { "runs" };
    format!(
        "{n} more automatic {runs} of monitors' operations ended. Look at the alerts' rows in Alerts."
    )
}

/// `No records`, `1 record` or `<n> records`.
fn count_text(count: u64) -> String {
    match count {
        0 => "No records".to_owned(),
        1 => "1 record".to_owned(),
        n => format!("{n} records"),
    }
}

/// What a call was given, as the agent's info says it: none is `No records`;
/// one record is `<resource> <id>`; more, all of one resource among the
/// records the call lists, `<n> records of <resource>`; else `<n> records`
/// (`1 record` when the one is not listed). A resource is named by its label
/// while `plugins` holds it, else by its kind.
pub fn records_text(call: &OperationCall, plugins: &PluginsModel) -> String {
    let resource_name = |plugin: &str, kind: &str| {
        let label = plugins
            .resource(plugin, kind)
            .map(|resource| shown_text(&resource.label, MAX_SHOWN_LABEL_CHARS))
            .filter(|label| !label.is_empty());
        label.unwrap_or_else(|| shown_text(kind, MAX_SHOWN_LABEL_CHARS))
    };
    let count = call.record_count;
    let Some(first) = call.records.first().filter(|_| count > 0) else {
        return count_text(count);
    };
    if count == 1 {
        let id = shown_text(&first.id, MAX_SHOWN_LABEL_CHARS);
        return format!("{} {id}", resource_name(&first.plugin_id, &first.resource));
    }
    let one_resource = call
        .records
        .iter()
        .all(|record| record.plugin_id == first.plugin_id && record.resource == first.resource);
    if one_resource {
        format!(
            "{count} records of {}",
            resource_name(&first.plugin_id, &first.resource)
        )
    } else {
        count_text(count)
    }
}

/// The call sheet's heading over the message.
pub const MESSAGE_LABEL: &str = "Message";
pub const START_LABEL: &str = "Start";
/// Said for every target: each Start gathers its records again.
pub const READ_AGAIN_TEXT: &str = "The records are read again when you press Start.";
/// Said when the records go in a file rather than in the message.
pub const FILE_TEXT: &str = "The records go in a file the agent reads; the message says where.";
/// Said, and Start withheld, for a message [`message_hidden`] finds.
pub const HIDDEN_MESSAGE_TEXT: &str =
    "This message holds a character that cannot be shown, so it cannot be started from here.";
/// Said while the operation the model holds differs from the one previewed.
pub const OPERATION_CHANGED_TEXT: &str = "The operation changed after this message was composed. Press Try again to read the new message.";
/// Said once the model no longer holds the operation.
pub const OPERATION_GONE_TEXT: &str =
    "This operation is no longer listed, so it cannot be started.";

/// `The message could not be composed: <reason>`.
pub fn preview_failed_text(reason: &str) -> String {
    format!("The message could not be composed: {reason}")
}

/// `Runs in <repository>.`, the repository named by its folder as one clean
/// line, or `Runs in a repository the daemon chose.` for one `repos` does
/// not hold.
pub fn repository_line(repository: RepoId, repos: &[Repo]) -> String {
    let named = repos
        .iter()
        .find(|repo| repo.id == repository)
        .map(|repo| shown_text(&repo_title(&repo.path), MAX_SHOWN_LABEL_CHARS))
        .filter(|name| !name.is_empty());
    match named {
        Some(name) => format!("Runs in {name}."),
        None => "Runs in a repository the daemon chose.".to_owned(),
    }
}

/// `1 record goes to the agent.`, `<n> records go to the agent.`, `No record goes to the agent.`
pub fn records_line(preview: &CallPreview) -> String {
    match preview.records {
        0 => "No record goes to the agent.".to_owned(),
        1 => "1 record goes to the agent.".to_owned(),
        n => format!("{n} records go to the agent."),
    }
}

/// `<n> more are left out; the message says why.` when `left_out` is more than 0.
pub fn left_out_line(preview: &CallPreview) -> Option<String> {
    (preview.left_out > 0).then(|| {
        format!(
            "{} more are left out; the message says why.",
            preview.left_out
        )
    })
}

/// What Start does, on `runtime`.
pub fn start_text(outcome: OperationOutcome, runtime: &str) -> String {
    match outcome {
        OperationOutcome::Chat => {
            format!("Start makes a new agent on {runtime} and sends it this message.")
        }
        OperationOutcome::Intent => {
            format!("Start makes a new intent on {runtime}, seeded with this message.")
        }
    }
}

/// The message as drawn, in this order: each tab becomes four spaces, then
/// [`keep_lines`], then one entry per line (`keep_lines` alone would turn a
/// tab into one space). Nothing is cut.
pub fn message_lines(message: &str) -> Vec<String> {
    keep_lines(&message.replace('\t', "    "))
        .split('\n')
        .map(str::to_owned)
        .collect()
}

/// Whether the message holds a hidden character other than `\n`, `\r` and
/// `\t`, the daemon's own rule for a prompt.
pub fn message_hidden(message: &str) -> bool {
    message
        .chars()
        .any(|c| hidden(c) && !matches!(c, '\n' | '\r' | '\t'))
}

/// How long Start is waited for: a create's wait for `chat`, its set of `copies` with it; the
/// command timeout for `intent`.
pub fn start_wait(
    outcome: OperationOutcome,
    copies: usize,
    defaults: Option<&AgentDefaults>,
    command_timeout: Duration,
) -> Duration {
    match outcome {
        OperationOutcome::Chat => {
            create_wait_placed(None, None, true, copies, defaults, command_timeout)
        }
        OperationOutcome::Intent => command_timeout,
    }
}

/// What a Start that got no answer says: what it was to make may have been
/// made, and where to look.
pub fn start_silent_text(outcome: OperationOutcome) -> &'static str {
    match outcome {
        OperationOutcome::Chat => "The daemon did not answer in time. The agent may still have been made: look in the Agents list before you start this again.",
        OperationOutcome::Intent => "The daemon did not answer in time. The intent may still have been made: look in the Intents list before you start this again.",
    }
}

/// `Could not start <label>`, the label as one clean line.
pub fn start_failed_title(label: &str) -> String {
    format!(
        "Could not start {}",
        shown_text(label, MAX_SHOWN_LABEL_CHARS)
    )
}

/// Whether `call` was started by an alert when it opened, not by a person.
pub(crate) fn started_automatically(call: &OperationCall) -> bool {
    matches!(
        call.started_by,
        CallStarter::Alert {
            automatic: true,
            ..
        }
    )
}
