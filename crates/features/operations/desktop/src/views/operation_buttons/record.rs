//! The Record panel's prompt-based operations, through its
//! [`RECORD_PANE_ACTIONS`] slot: a row of its own under the plugin actions'
//! row, with the `row` operations of the record's plugin and resource
//! ([`resource_operations`]), offered as every place offers them
//! ([`crate::views::operation_buttons`]), each off while the panel's own
//! start waits. A press acts on what is there at the press: the record its
//! button was drawn for, still the one shown, and the operation, still
//! offered for it. It opens the call sheet on that record
//! ([`crate::views::call_sheet`]).
//!
//! The focus handles of the row's buttons are kept outside `render` by
//! [`RecordOperations`], which follows the plugins' state (the record shown
//! is part of it).

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::h_flex;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};
use helmsmith_protocol::plugin::RecordRef;
use helmsmith_protocol::prompt_operation::{OperationScope, PromptOperation};

use super::{
    focus_keys, open_call, operation_buttons, operations_offered, still_offered,
    sync_operation_focus, Place, Press, NO_LONGER_OFFERED,
};
use crate::operations_vm::{placed, records_target, resource_operations, CalledOn};
use crate::registry::{Registry, RECORD_PANE_ACTIONS};
use crate::shell_state::operations::OperationsIn;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::{PluginsState, SelectedRecord, ShellServices};
use crate::views::call_sheet::CallRequest;
use crate::views::record_pane::RECORD_OPERATIONS_ID;

/// Fills the Record panel's slot with the row of the record's operations.
/// The keeper of its buttons' focus handles is made here, before the panel,
/// so it follows the plugins' state first.
pub fn fill_record_slot(registry: &mut Registry, services: &ShellServices, cx: &mut App) {
    let kept = cx.new(|cx| RecordOperations::new(services.clone(), cx));
    let s = services.clone();
    registry.fill_slot(
        RECORD_PANE_ACTIONS,
        Box::new(move |context, _, cx| match &context.record {
            Some(record) => row(&s, &kept, context.busy, record, cx)
                .into_iter()
                .collect(),
            None => Vec::new(),
        }),
    );
}

/// A focus handle for each operation's button of the record shown, by the
/// operation's id, kept outside `render`.
pub(crate) struct RecordOperations {
    services: ShellServices,
    focus: HashMap<String, FocusHandle>,
    _subscription: Subscription,
}

impl RecordOperations {
    fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&services.plugins(), |this, _, cx| this.keep_focus(cx));
        let mut kept = Self {
            services,
            focus: HashMap::new(),
            _subscription: subscription,
        };
        kept.keep_focus(cx);
        kept
    }

    /// Keeps a handle for each button the row of the record shown can draw;
    /// none while no record is shown.
    fn keep_focus(&mut self, cx: &mut Context<Self>) {
        let ids = {
            let state = self.services.plugins().read(cx);
            state
                .selected_record()
                .map(|record| focus_keys(&placed(record_operations(state, record))))
        };
        match ids {
            Some(ids) => sync_operation_focus(&ids, &mut self.focus, cx),
            None => self.focus.clear(),
        }
    }
}

/// Whether `record` is the record `drawn` names.
fn is(record: &SelectedRecord, drawn: &RecordRef) -> bool {
    record.plugin_id == drawn.plugin_id
        && record.resource == drawn.resource
        && record.item.id == drawn.id
}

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

/// The row of the operations of the record `drawn`, the one shown; `None`
/// when none is offered. Each button is off while `busy`.
fn row(
    services: &ShellServices,
    kept: &Entity<RecordOperations>,
    busy: bool,
    drawn: &RecordRef,
    cx: &App,
) -> Option<AnyElement> {
    if !operations_offered(services, cx) {
        return None;
    }
    let state = services.plugins().read(cx);
    let record = state.selected_record().filter(|record| is(record, drawn))?;
    let pressed = (services.clone(), drawn.clone());
    let press: Press = Rc::new(move |id, focus, window, cx| {
        let (services, drawn) = &pressed;
        press_operation(services, id, drawn, focus, window, cx);
    });
    let placed = placed(record_operations(state, record));
    let focus = &kept.read(cx).focus;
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

/// The call of operation `id` on the record `drawn`, as the model holds
/// them now; `None` when that record is no longer the one shown or the
/// operation is no longer offered for it.
fn operation_request(
    services: &ShellServices,
    id: &str,
    drawn: &RecordRef,
    cx: &App,
) -> Option<CallRequest> {
    if !operations_offered(services, cx) {
        return None;
    }
    let state = services.plugins().read(cx);
    let record = state.selected_record().filter(|record| is(record, drawn))?;
    let resource = state
        .plugins()
        .resource(&record.plugin_id, &record.resource)?;
    let operation = still_offered(record_operations(state, record), id)?;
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

/// An operation's button, drawn for the record `drawn`, pressed: its button
/// takes the keyboard and the call sheet opens, or nothing.
fn press_operation(
    services: &ShellServices,
    id: &str,
    drawn: &RecordRef,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let request = operation_request(services, id, drawn, cx);
    open_call(services, request, NO_LONGER_OFFERED, focus, window, cx);
}
