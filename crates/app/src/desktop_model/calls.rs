//! What the app says of a prompt-based operation's call wherever it shows
//! one: what the call was given, and whether an alert started it.

use helmsmith_protocol::prompt_operation::{CallStarter, OperationCall};

use super::words::{shown_text, MAX_SHOWN_LABEL_CHARS};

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
/// (`1 record` when the one is not listed). A resource is named by the label
/// `resource_label` gives for its plugin and kind, while that label is not
/// blank as shown, else by its kind.
pub fn records_text(
    call: &OperationCall,
    resource_label: impl Fn(&str, &str) -> Option<String>,
) -> String {
    let resource_name = |plugin: &str, kind: &str| {
        let label = resource_label(plugin, kind)
            .map(|label| shown_text(&label, MAX_SHOWN_LABEL_CHARS))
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
