//! A tool view's prompt-based operations.
//!
//! **Its part of the view** ([`fill_tool_view`]). While the shell is
//! connected, has operation commands and knows the operations, and the model
//! holds the view's resource, the toolbar offers the `dataset` operations
//! that apply to it after the plugin's actions, and the selection bar the
//! `selection` ones after its actions ([`operation_buttons`]). The marks are
//! offered while the resource has a `selection` operation too; while the
//! operations are not known (a read refused), what the part said of the
//! marks stays as it was last known, so a refused read never clears a
//! person's selection. A press acts on what is there at the press: the
//! toolbar's calls the table's own query (its sort and filter); the
//! selection bar's calls the records marked, in the table's order, and only
//! while exactly the records drawn are still marked. Either opens the call
//! sheet ([`crate::views::call_sheet`]) and nothing when the operation no
//! longer applies there. A call made clears the marks; a Start refused or
//! unanswered, or a sheet cancelled, keeps them.
//!
//! **`New prompt-based operation…`**, through the view's [`TOOL_ACTIONS`]
//! slot: the last button of the toolbar, offered while the shell is
//! connected, has operation commands and holds the view's resource. A press
//! reads the same conditions at once and opens the editor of a new
//! operation over that resource ([`crate::views::operation_sheet`]), or
//! nothing when they no longer hold.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::Sizable as _;
use gpui_kit::{AnyElement, App, FocusHandle, IntoElement as _, Window};
use helmsmith_protocol::plugin::ResourceStatus;
use helmsmith_protocol::prompt_operation::{OperationScope, PromptOperation};

use super::{
    focus_keys, open_call, operation_buttons, operation_commands_connected, operations_offered,
    still_offered, sync_operation_focus, Place, Press, NO_LONGER_OFFERED,
};
use crate::operation_form_vm::draft_from_table;
use crate::operations_vm::{
    dataset_target, placed, records_target, resource_operations, CalledOn, NEW_OPERATION_LABEL,
};
use crate::registry::{Registry, TOOL_ACTIONS};
use crate::shell_state::operations::OperationsIn;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::ShellServices;
use crate::views::call_sheet::CallRequest;
use crate::views::tool_view::parts::{ToolTableHandle, ToolViewPart, ToolViewParts};
use crate::views::tool_view::NEW_OPERATION_ID;

/// Fills the end of a tool view's toolbar with `New prompt-based
/// operation…` for the view's resource.
pub fn fill_tool_slot(registry: &mut Registry, services: &ShellServices) {
    let s = services.clone();
    registry.fill_slot(
        TOOL_ACTIONS,
        Box::new(move |context, _, cx| match &context.resource {
            Some((plugin, resource)) => new_operation_button(&s, plugin, resource, cx)
                .into_iter()
                .collect(),
            None => Vec::new(),
        }),
    );
}

/// The model's resource `resource` of `plugin` the editor opens for: `Some`
/// only while the shell is connected, has operation commands and holds the
/// resource (so the plugins, which a connect reads after its snapshot, are
/// known). The offer and the press read it.
fn new_operation_resource<'a>(
    services: &ShellServices,
    plugin: &str,
    resource: &str,
    cx: &'a App,
) -> Option<&'a ResourceStatus> {
    if !operation_commands_connected(services, cx) {
        return None;
    }
    services
        .plugins()
        .read(cx)
        .plugins()
        .resource(plugin, resource)
}

/// The button, while it is offered.
fn new_operation_button(
    services: &ShellServices,
    plugin: &str,
    resource: &str,
    cx: &App,
) -> Option<AnyElement> {
    new_operation_resource(services, plugin, resource, cx)?;
    let pressed = (services.clone(), plugin.to_owned(), resource.to_owned());
    Some(
        Button::new(NEW_OPERATION_ID)
            .label(NEW_OPERATION_LABEL)
            .accessibility_label(NEW_OPERATION_LABEL)
            .outline()
            .small()
            .on_click(move |_, window, cx| {
                let (services, plugin, resource) = &pressed;
                new_operation(services, plugin, resource, window, cx);
            })
            .into_any_element(),
    )
}

/// Opens the editor of a new operation over the view's resource, as the
/// model holds it at the press; nothing when the button is no longer
/// offered.
fn new_operation(
    services: &ShellServices,
    plugin: &str,
    resource: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let draft = {
        let Some(status) = new_operation_resource(services, plugin, resource, cx) else {
            tracing::debug!("the editor's button was pressed after it was no longer offered");
            return;
        };
        draft_from_table(plugin, status)
    };
    crate::views::operation_sheet::open(services.clone(), draft, window, cx);
}

/// Adds the operations' part to every tool view: its toolbar's and its
/// selection bar's operations, and the marks a `selection` operation
/// offers.
pub fn fill_tool_view(services: &ShellServices) {
    let Some(parts) = services.expect_part::<Rc<ToolViewParts>>() else {
        return;
    };
    parts.add(Box::new(|services, _, _| {
        Box::new(OperationsPart {
            services: services.clone(),
            toolbar_focus: HashMap::new(),
            selection_focus: HashMap::new(),
            marks: false,
        })
    }));
}

/// The operations' part of one tool view.
struct OperationsPart {
    services: ShellServices,
    /// A focus handle for each operation's button of the toolbar, and of the
    /// selection bar, by the operation's id.
    toolbar_focus: HashMap<String, FocusHandle>,
    selection_focus: HashMap<String, FocusHandle>,
    /// Whether a `selection` operation offered the marks when the
    /// operations were last known.
    marks: bool,
}

impl ToolViewPart for OperationsPart {
    /// Keeps a focus handle for each operation's button the toolbar and the
    /// selection bar can draw; the marks are offered while the view's
    /// resource has a `selection` operation, as last known.
    fn follow(&mut self, table: &ToolTableHandle, cx: &mut App) -> bool {
        let known = self.services.plugins().read(cx).operations().known();
        if known {
            self.marks =
                !view_operations(&self.services, table, OperationScope::Selection, cx).is_empty();
        }
        let toolbar = focus_keys(&placed(view_operations(
            &self.services,
            table,
            OperationScope::Dataset,
            cx,
        )));
        let selection = focus_keys(&placed(view_operations(
            &self.services,
            table,
            OperationScope::Selection,
            cx,
        )));
        sync_operation_focus(&toolbar, &mut self.toolbar_focus, cx);
        sync_operation_focus(&selection, &mut self.selection_focus, cx);
        self.marks
    }

    /// The view's `dataset` operations.
    fn toolbar(
        &self,
        table: &ToolTableHandle,
        busy: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        if operations_resource(&self.services, table, cx).is_none() {
            return Vec::new();
        }
        let (services, pressed) = (self.services.clone(), table.downgrade());
        let press: Press = Rc::new(move |id, focus, window, cx| {
            let Some(table) = pressed.upgrade() else {
                return;
            };
            let request = toolbar_request(&services, &table, id, cx);
            open_call(&services, request, NO_LONGER_OFFERED, focus, window, cx);
        });
        operation_buttons(
            Place::Toolbar,
            placed(view_operations(
                &self.services,
                table,
                OperationScope::Dataset,
                cx,
            )),
            busy,
            &self.toolbar_focus,
            press,
        )
    }

    /// The view's `selection` operations, drawn for the records `marked`.
    fn selection(
        &self,
        table: &ToolTableHandle,
        marked: &[String],
        busy: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        if operations_resource(&self.services, table, cx).is_none() {
            return Vec::new();
        }
        let (services, pressed) = (self.services.clone(), table.downgrade());
        let drawn = marked.to_vec();
        let press: Press = Rc::new(move |id, focus, window, cx| {
            let Some(table) = pressed.upgrade() else {
                return;
            };
            let request = selection_request(&services, &table, id, &drawn, cx);
            let stale =
                "the marks or the operations changed since the button was drawn; nothing started";
            open_call(&services, request, stale, focus, window, cx);
        });
        operation_buttons(
            Place::Selection,
            placed(view_operations(
                &self.services,
                table,
                OperationScope::Selection,
                cx,
            )),
            busy,
            &self.selection_focus,
            press,
        )
    }
}

/// The operations of `scope` that apply to the resource of `table`'s view,
/// in the daemon's order; none while the model does not hold the resource.
fn view_operations<'a>(
    services: &ShellServices,
    table: &ToolTableHandle,
    scope: OperationScope,
    cx: &'a App,
) -> Vec<&'a PromptOperation> {
    let table = table.read(cx).delegate();
    let state = services.plugins().read(cx);
    match state
        .plugins()
        .resource(table.plugin(), &table.view().resource)
    {
        Some(resource) => resource_operations(
            state.operations().operations(),
            table.plugin(),
            resource,
            scope,
        ),
        None => Vec::new(),
    }
}

/// The model's resource the view's operations are offered for: `Some` only
/// while the shell is connected, has operation commands, knows the
/// operations and holds the resource. The offer and the press read it.
fn operations_resource<'a>(
    services: &ShellServices,
    table: &ToolTableHandle,
    cx: &'a App,
) -> Option<&'a ResourceStatus> {
    if !operations_offered(services, cx) {
        return None;
    }
    let table = table.read(cx).delegate();
    services
        .plugins()
        .read(cx)
        .plugins()
        .resource(table.plugin(), &table.view().resource)
}

/// The call of the toolbar's operation `id` on the table's own query, as
/// the model and the table hold them now; `None` when it is no longer
/// offered there.
fn toolbar_request(
    services: &ShellServices,
    table: &ToolTableHandle,
    id: &str,
    cx: &App,
) -> Option<CallRequest> {
    let resource = operations_resource(services, table, cx)?;
    let operation = still_offered(
        view_operations(services, table, OperationScope::Dataset, cx),
        id,
    )?;
    let table = table.read(cx).delegate();
    Some(CallRequest {
        operation: operation.clone(),
        target: dataset_target(
            table.plugin(),
            &table.view().resource,
            table.query_sort(),
            table.filter(),
        ),
        on: CalledOn::View {
            resource: resource.label.clone(),
        },
        on_started: None,
    })
}

/// The call of the selection bar's operation `id` on the records marked,
/// in the table's order; `None` unless exactly the records `drawn` are
/// still marked and the operation is still offered there. A call made
/// clears the marks while they are still the records it was made on:
/// marks changed while its Start waited, the sheet closed, stay.
fn selection_request(
    services: &ShellServices,
    table: &ToolTableHandle,
    id: &str,
    drawn: &[String],
    cx: &App,
) -> Option<CallRequest> {
    let resource = operations_resource(services, table, cx)?;
    let marks = table.downgrade();
    let delegate = table.read(cx).delegate();
    let ids: Vec<String> = delegate
        .marked()
        .into_iter()
        .map(|target| target.id)
        .collect();
    if ids.is_empty() || ids.as_slice() != drawn {
        return None;
    }
    let operation = still_offered(
        view_operations(services, table, OperationScope::Selection, cx),
        id,
    )?;
    let called = sorted(ids.clone());
    Some(CallRequest {
        operation: operation.clone(),
        on: CalledOn::Selection {
            resource: resource.label.clone(),
            count: ids.len(),
        },
        target: records_target(delegate.plugin(), &delegate.view().resource, ids),
        on_started: Some(Rc::new(move |cx: &mut App| {
            let _ = marks.update(cx, |table, cx| {
                let table = table.delegate_mut();
                let marked = table.marked().into_iter().map(|target| target.id);
                if sorted(marked.collect()) == called {
                    table.clear_marks(cx);
                } else {
                    tracing::debug!("the marks changed while a call's Start waited; they stay");
                }
            });
        })),
    })
}

/// `ids` in order, so two sets of marks compare whatever the table's order.
fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort_unstable();
    ids
}
