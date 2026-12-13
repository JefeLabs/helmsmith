//! What the app says of a prompt-based operation's call: the notice of an
//! automatic run's end, the count of a burst's rest, and what the call was
//! given. Derived without GPUI so it can be unit-tested. The label, a record's
//! id, a resource's label and a reason are each shown as one clean line
//! ([`shown_text`]).

use smithagents_core::prompt_operation::{CallStarter, CallState, OperationCall, OperationOutcome};

use crate::plugins_model::PluginsModel;
use crate::record_actions_vm::{AGENT_STARTED_TEXT, INTENT_CREATED_TEXT};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};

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
