//! A tool view's `New prompt-based operation…`, through its [`TOOL_ACTIONS`]
//! slot: the last button of the toolbar, offered while the shell is
//! connected, has operation commands and holds the view's resource. A press
//! reads the same conditions at once and opens the editor of a new
//! operation over that resource ([`crate::views::operation_sheet`]), or
//! nothing when they no longer hold.

use gpui_kit::component::button::Button;
use gpui_kit::component::Sizable as _;
use gpui_kit::{AnyElement, App, IntoElement as _, Window};
use helmsmith_protocol::plugin::ResourceStatus;

use super::operation_commands_connected;
use crate::operation_form_vm::draft_from_table;
use crate::operations_vm::NEW_OPERATION_LABEL;
use crate::registry::{Registry, TOOL_ACTIONS};
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::ShellServices;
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
