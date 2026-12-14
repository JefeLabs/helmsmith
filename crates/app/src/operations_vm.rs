//! Which prompt-based operations a place offers, and the texts that name an
//! operation and what a call of one is made on. Derived without GPUI so it
//! can be unit-tested.
//!
//! An operation applies to a resource it is bound to, or to every resource
//! of its shape. A place offers those of its scope, in the daemon's order: a
//! table's toolbar its view's (`dataset`), the selection bar the selected
//! records' (`selection`), the Record panel one record's (`row`). An alert
//! offers what the daemon takes for it: an `each` monitor's alert the `row`
//! operations of the record that alerted, a `count` monitor's the `dataset`
//! operations of what the monitor watches (for a monitor over a shape, that
//! shape's alone). A resource the model does not hold offers nothing, as
//! the daemon takes nothing for a resource it does not read.
//!
//! Every label, name and id a plugin, a person or a record gave is shown as
//! one clean line ([`shown_text`]).

use serde_json::{Map, Value};
use smithagents_core::monitor::{Alert, Monitor, MonitorKind, MonitorTarget};
use smithagents_core::plugin::{ResourceStatus, SortInfo};
use smithagents_core::prompt_operation::{
    CallTarget, OperationOutcome, OperationScope, OperationTarget, PromptOperation,
};

use crate::plugins_model::PluginsModel;
use crate::table_vm::sort_param;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS};

/// How many operations a place shows as buttons; the rest are in the menu.
pub const MAX_BUTTONS: usize = 3;
/// The menu that holds a place's operations past [`MAX_BUTTONS`].
pub const MORE_OPERATIONS_LABEL: &str = "More operations";
/// The toolbar's button that opens the editor.
pub const NEW_OPERATION_LABEL: &str = "New prompt-based operation…";
/// Before the reason the operations could not be read, wherever the list is waited on.
pub const OPERATIONS_UNREAD_TEXT: &str = "Prompt-based operations could not be read: ";

/// The operations of a place, split as drawn, in the daemon's order.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed<'a> {
    pub buttons: Vec<&'a PromptOperation>,
    pub menu: Vec<&'a PromptOperation>,
}

/// The first [`MAX_BUTTONS`] of `operations` as buttons, the rest in the menu.
pub fn placed(mut operations: Vec<&PromptOperation>) -> Placed<'_> {
    let menu = operations.split_off(operations.len().min(MAX_BUTTONS));
    Placed {
        buttons: operations,
        menu,
    }
}

/// What a call is made on, as the call sheet says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalledOn {
    Record {
        resource: String,
        id: String,
    },
    Selection {
        resource: String,
        count: usize,
    },
    View {
        resource: String,
    },
    /// The monitor's label; `None` when the model does not hold the monitor.
    Alert {
        monitor: Option<String>,
    },
}

/// `On <resource> <id>`, `On <n> selected records of <resource>` (`On 1
/// selected record of <resource>`), `On the records of this view of
/// <resource>`, `On this alert of <monitor>`, `On this alert`; each name as
/// one clean line.
pub fn on_text(on: &CalledOn) -> String {
    let shown = |text: &str| shown_text(text, MAX_SHOWN_LABEL_CHARS);
    match on {
        CalledOn::Record { resource, id } => format!("On {} {}", shown(resource), shown(id)),
        CalledOn::Selection { resource, count: 1 } => {
            format!("On 1 selected record of {}", shown(resource))
        }
        CalledOn::Selection { resource, count } => {
            format!("On {count} selected records of {}", shown(resource))
        }
        CalledOn::View { resource } => {
            format!("On the records of this view of {}", shown(resource))
        }
        CalledOn::Alert {
            monitor: Some(monitor),
        } => format!("On this alert of {}", shown(monitor)),
        CalledOn::Alert { monitor: None } => "On this alert".to_owned(),
    }
}

/// Whether `operation` applies to `resource` of `plugin`: bound to it, or to its shape.
pub fn applies(operation: &PromptOperation, plugin: &str, resource: &ResourceStatus) -> bool {
    match &operation.applies_to.target {
        OperationTarget::Resource {
            plugin_id,
            resource: kind,
        } => plugin_id == plugin && *kind == resource.kind,
        OperationTarget::Shape { shape } => resource.shape.as_deref() == Some(shape.as_str()),
    }
}

/// The operations of `scope` that apply to `resource` of `plugin`, in the daemon's order.
pub fn resource_operations<'a>(
    operations: &'a [PromptOperation],
    plugin: &str,
    resource: &ResourceStatus,
    scope: OperationScope,
) -> Vec<&'a PromptOperation> {
    operations
        .iter()
        .filter(|op| op.applies_to.scope == scope && applies(op, plugin, resource))
        .collect()
}

/// An alert's: an `each` monitor's alert takes `row` operations that apply
/// to the record that alerted (by its plugin's resource, or that resource's
/// shape); a `count` monitor's takes `dataset` operations that apply to what
/// the monitor watches (its resource or that resource's shape; for a shape
/// monitor, that shape's operations alone). Both outcomes. Nothing for an
/// `each` alert without its record, or a resource the model does not hold.
pub fn alert_operations<'a>(
    operations: &'a [PromptOperation],
    monitor: &Monitor,
    alert: &Alert,
    plugins: &PluginsModel,
) -> Vec<&'a PromptOperation> {
    match monitor.kind {
        MonitorKind::Each => {
            let Some(record) = &alert.record else {
                return Vec::new();
            };
            match plugins.resource(&record.plugin_id, &record.resource) {
                Some(resource) => resource_operations(
                    operations,
                    &record.plugin_id,
                    resource,
                    OperationScope::Row,
                ),
                None => Vec::new(),
            }
        }
        MonitorKind::Count => watched_operations(
            operations,
            &monitor.target,
            OperationScope::Dataset,
            plugins,
        ),
    }
}

/// A monitor's, for when it alerts: the `chat` operations of its kind's scope
/// that take what it watches. Over a resource, and for a `count` monitor,
/// that is what an alert of it offers ([`alert_operations`]), `chat` ones
/// only. An `each` monitor over a shape differs: its alert offers the row
/// operations of the record's own resource, while the monitor takes the
/// shape's alone, as the daemon does.
pub fn follow_up_operations<'a>(
    operations: &'a [PromptOperation],
    monitor: &Monitor,
    plugins: &PluginsModel,
) -> Vec<&'a PromptOperation> {
    let scope = match monitor.kind {
        MonitorKind::Each => OperationScope::Row,
        MonitorKind::Count => OperationScope::Dataset,
    };
    watched_operations(operations, &monitor.target, scope, plugins)
        .into_iter()
        .filter(|op| op.outcome == OperationOutcome::Chat)
        .collect()
}

/// The operations of `scope` that take what a monitor over `target` watches:
/// its resource's (bound to it or to its shape), or, over a shape, that
/// shape's alone.
fn watched_operations<'a>(
    operations: &'a [PromptOperation],
    target: &MonitorTarget,
    scope: OperationScope,
    plugins: &PluginsModel,
) -> Vec<&'a PromptOperation> {
    match target {
        MonitorTarget::Resource {
            plugin_id,
            resource,
        } => match plugins.resource(plugin_id, resource) {
            Some(status) => resource_operations(operations, plugin_id, status, scope),
            None => Vec::new(),
        },
        MonitorTarget::Shape { shape } => operations
            .iter()
            .filter(|op| {
                let same_shape = matches!(
                    &op.applies_to.target,
                    OperationTarget::Shape { shape: own } if own == shape
                );
                op.applies_to.scope == scope && same_shape
            })
            .collect(),
    }
}

/// `<label>…`.
pub fn button_label(operation: &PromptOperation) -> String {
    format!("{}…", operation_name(operation))
}

/// The label as shown, or its id when nothing is left of it.
pub fn operation_name(operation: &PromptOperation) -> String {
    let label = shown_text(&operation.label, MAX_SHOWN_LABEL_CHARS);
    if label.is_empty() {
        shown_text(&operation.id, MAX_SHOWN_LABEL_CHARS)
    } else {
        label
    }
}

/// `<resource> in <plugin>`, or `Every <shape>`. The resource is named by its
/// label and the plugin by its name while the model holds them, else by
/// their kind and id.
pub fn applies_to_text(target: &OperationTarget, plugins: &PluginsModel) -> String {
    let shown = |text: &str| shown_text(text, MAX_SHOWN_LABEL_CHARS);
    let named = |name: Option<String>, fallback: &str| {
        name.filter(|name| !name.is_empty())
            .unwrap_or_else(|| shown(fallback))
    };
    match target {
        OperationTarget::Resource {
            plugin_id,
            resource,
        } => {
            let resource_name = named(
                plugins
                    .resource(plugin_id, resource)
                    .map(|status| shown(&status.label)),
                resource,
            );
            let plugin_name = named(
                plugins.plugin(plugin_id).map(|status| shown(&status.name)),
                plugin_id,
            );
            format!("{resource_name} in {plugin_name}")
        }
        OperationTarget::Shape { shape } => format!("Every {}", shown(shape)),
    }
}

/// `One record`, `Selected records` or `The records of the view`.
pub fn scope_text(scope: OperationScope) -> &'static str {
    match scope {
        OperationScope::Row => "One record",
        OperationScope::Selection => "Selected records",
        OperationScope::Dataset => "The records of the view",
    }
}

/// `Open a chat` or `Make an intent`.
pub fn outcome_text(outcome: OperationOutcome) -> &'static str {
    match outcome {
        OperationOutcome::Chat => "Open a chat",
        OperationOutcome::Intent => "Make an intent",
    }
}

/// A table's `dataset` call: the table's own query, as `TableModel::rows_fetch` sends it.
pub fn dataset_target(
    plugin: &str,
    resource: &str,
    sort: &SortInfo,
    filter: &Map<String, Value>,
) -> CallTarget {
    CallTarget::View {
        plugin_id: plugin.to_owned(),
        resource: resource.to_owned(),
        q: None,
        sort: Some(sort_param(sort)),
        filter: (!filter.is_empty()).then(|| Value::Object(filter.clone())),
        parent: None,
    }
}

/// A record's or a selection's call: the ids in the table's order.
pub fn records_target(plugin: &str, resource: &str, ids: Vec<String>) -> CallTarget {
    CallTarget::Records {
        plugin_id: plugin.to_owned(),
        resource: resource.to_owned(),
        ids,
    }
}
