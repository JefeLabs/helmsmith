//! A tool view's "Save this filter as a monitor…" ([`fill_tool_view`]): the
//! monitors' part of every tool view, after the toolbar's other parts. It is
//! offered while the shell has monitor commands and is connected, and the
//! model holds the view's resource; a plugin that is not ready still offers
//! it, since the daemon judges the monitor. A press opens the monitor sheet
//! ([`super::open`]) for the filter the table holds then, read with the
//! model at the press: nothing is sent, and nothing opens when the shell can
//! no longer save (not connected, no commands, the resource gone).

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::Sizable as _;
use gpui_kit::{AnyElement, App, IntoElement as _, Window};
use helmsmith_protocol::plugin::ResourceStatus;

use crate::link::monitors::MonitorCommandsOf;
use crate::model::Connection;
use crate::monitor_form_vm::draft_from_filter;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::ShellServices;
use crate::tools_vm::plugin_name;
use crate::views::tool_view::parts::{ToolTableHandle, ToolViewPart, ToolViewParts};
use crate::views::tool_view::SAVE_AS_MONITOR_ID;

/// The button's label.
const SAVE_AS_MONITOR_LABEL: &str = "Save this filter as a monitor…";

/// Adds the monitors' part to every tool view: "Save this filter as a
/// monitor…" among the actions on the table's filter.
pub fn fill_tool_view(services: &ShellServices) {
    let Some(parts) = services.expect_part::<Rc<ToolViewParts>>() else {
        return;
    };
    parts.add(Box::new(|services, _, _| {
        Box::new(SaveAsMonitor {
            services: services.clone(),
        })
    }));
}

/// The monitors' part of one tool view.
struct SaveAsMonitor {
    services: ShellServices,
}

impl ToolViewPart for SaveAsMonitor {
    /// The button, while it is offered.
    fn filter_actions(
        &self,
        table: &ToolTableHandle,
        _: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        if save_resource(&self.services, table, cx).is_none() {
            return Vec::new();
        }
        let (services, pressed) = (self.services.clone(), table.downgrade());
        vec![Button::new(SAVE_AS_MONITOR_ID)
            .label(SAVE_AS_MONITOR_LABEL)
            .outline()
            .small()
            .on_click(move |_, window, cx| {
                if let Some(table) = pressed.upgrade() {
                    save_as_monitor(&services, &table, window, cx);
                }
            })
            .into_any_element()]
    }
}

/// The model's resource the button saves a monitor over: `Some` only while
/// the button is offered. The offer and the press read it once.
fn save_resource<'a>(
    services: &ShellServices,
    table: &ToolTableHandle,
    cx: &'a App,
) -> Option<&'a ResourceStatus> {
    let conn = services.connection.read(cx);
    if conn.connection() != Connection::Connected || conn.monitor_commands().is_none() {
        return None;
    }
    let table = table.read(cx).delegate();
    services
        .plugins()
        .read(cx)
        .plugins()
        .resource(table.plugin(), &table.view().resource)
}

/// Opens the monitor sheet for the filter `table` holds now, read with the
/// model at the press; nothing opens when the button is no longer offered.
fn save_as_monitor(
    services: &ShellServices,
    table: &ToolTableHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let draft = {
        let Some(resource) = save_resource(services, table, cx) else {
            tracing::debug!("the monitor button was pressed after it was no longer offered");
            return;
        };
        let table = table.read(cx).delegate();
        let plugins = services.plugins().read(cx).plugins();
        draft_from_filter(
            table.plugin(),
            &plugin_name(plugins, table.plugin()),
            table.view(),
            &resource.label,
            &resource.fields,
            table.filter(),
        )
    };
    super::open(services.clone(), draft, window, cx);
}
