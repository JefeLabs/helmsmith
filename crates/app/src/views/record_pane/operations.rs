//! The Record panel's prompt-based operations: a row of its own under the
//! plugin actions' row, with the `row` operations of the record's plugin
//! and resource ([`resource_operations`]), offered as every place offers
//! them ([`crate::views::operation_buttons`]). A press acts on what is
//! there at the press: the record its button was drawn for, still the one
//! shown, and the operation, still offered for it. It opens the call sheet
//! on that record ([`crate::views::call_sheet`]).

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::h_flex;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, TestSupportExt as _, Window,
};
use smithagents_core::prompt_operation::{OperationScope, PromptOperation};

use super::{RecordKey, RecordPanel, RECORD_OPERATIONS_ID};
use crate::operations_vm::{applies, placed, records_target, resource_operations, CalledOn};
use crate::shell_state::{PluginsState, SelectedRecord, ShellServices};
use crate::views::call_sheet::CallRequest;
use crate::views::operation_buttons::{
    focus_keys, operation_buttons, operations_offered, Place, Press,
};

/// The `row` operations that apply to `record`'s resource, in the daemon's
/// order; none while the model does not hold the resource.
fn record_operations<'a>(
    state: &'a PluginsState,
    record: &SelectedRecord,
) -> Vec<&'a PromptOperation> {
    match state
        .plugins()
        .resource(&record.plugin_id, &record.resource)
    {
        Some(resource) => resource_operations(
            state.operations().operations(),
            &record.plugin_id,
            resource,
            OperationScope::Row,
        ),
        None => Vec::new(),
    }
}

/// The keys of the focus handles the row of `record` draws.
pub(super) fn focus_ids(state: &PluginsState, record: &SelectedRecord) -> Vec<String> {
    focus_keys(&placed(record_operations(state, record)))
}

/// The row of `record`'s operations; `None` when none is offered. Each
/// button is off while `busy`. Pure read over pre-populated `focus` handles.
pub(super) fn row(
    services: &ShellServices,
    busy: bool,
    focus: &HashMap<String, FocusHandle>,
    record: &SelectedRecord,
    cx: &Context<RecordPanel>,
) -> Option<AnyElement> {
    if !operations_offered(services, cx) {
        return None;
    }
    let panel = cx.entity().downgrade();
    let drawn = RecordKey::of(record);
    let press: Press = Rc::new(move |id, focus, window, cx| {
        let _ = panel.update(cx, |this, cx| {
            this.press_operation(id, &drawn, focus, window, cx)
        });
    });
    let placed = placed(record_operations(services.plugins.read(cx), record));
    let buttons = operation_buttons(Place::Record, placed, busy, focus, press);
    if buttons.is_empty() {
        return None;
    }
    Some(
        h_flex()
            .id(RECORD_OPERATIONS_ID)
            .test_support()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_2()
            .children(buttons)
            .into_any_element(),
    )
}

impl RecordPanel {
    /// The call of operation `id` on the record `drawn`, as the model holds
    /// them now; `None` when that record is no longer the one shown or the
    /// operation is no longer offered for it.
    fn operation_request(&self, id: &str, drawn: &RecordKey, cx: &App) -> Option<CallRequest> {
        if !operations_offered(&self.services, cx) {
            return None;
        }
        let state = self.services.plugins.read(cx);
        let record = state
            .selected_record()
            .filter(|record| RecordKey::of(record) == *drawn)?;
        let resource = state
            .plugins()
            .resource(&record.plugin_id, &record.resource)?;
        let operation = state.operations().operation(id).filter(|op| {
            op.applies_to.scope == OperationScope::Row && applies(op, &record.plugin_id, resource)
        })?;
        Some(CallRequest {
            operation: operation.clone(),
            target: records_target(
                &record.plugin_id,
                &record.resource,
                vec![record.item.id.clone()],
            ),
            on: CalledOn::Record {
                resource: resource.label.clone(),
                id: record.item.id.clone(),
            },
            on_started: None,
        })
    }

    /// An operation's button, drawn for the record `drawn`, pressed: its
    /// button takes the keyboard and the call sheet opens, or nothing.
    fn press_operation(
        &mut self,
        id: &str,
        drawn: &RecordKey,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.operation_request(id, drawn, cx) else {
            tracing::debug!("an operation's button was pressed after it was no longer offered");
            return;
        };
        focus.focus(window, cx);
        crate::views::call_sheet::open(self.services.clone(), request, window, cx);
    }
}
