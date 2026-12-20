//! What prompt-based operations add to the Alerts entry's rows, through its
//! slots.
//!
//! - An open alert's row: the line of what the newest call started from it
//!   did ([`ALERT_LINES`]), and its operations ([`alert_operations`]) after
//!   its Mute ([`ALERT_ACTIONS`]), offered as every place offers them and
//!   drawn even while its monitor is muted: that mute covers telling, not
//!   acting. A press opens the call sheet on the alert, or nothing when the
//!   operation is no longer offered for it.
//! - A monitor's row: what it runs when it alerts, its run cap and its
//!   automatic runs in the last 24 hours, and the daemon's note, once the
//!   follow-ups and the operations are known ([`MONITOR_LINES`]); and
//!   `When it alerts…` ([`MONITOR_ACTIONS`]), which opens the sheet of what
//!   it runs when it alerts ([`crate::views::on_alert_sheet`]). Every
//!   monitor has it while prompt-based operations are offered, and a press
//!   opens nothing once they no longer are.
//!
//! The focus handles of the alerts' operation buttons are kept outside
//! `render` by [`AlertOperations`], which follows the plugins' state.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::Sizable as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Hsla, IntoElement as _,
    Subscription, Window,
};
use helmsmith_protocol::ids::AlertId;
use helmsmith_protocol::monitor::Alert;
use helmsmith_protocol::prompt_operation::{CallTarget, PromptOperation};

use super::{
    focus_keys, open_call, operation_buttons, operations_offered, still_offered,
    sync_operation_focus, Place, Press, NO_LONGER_OFFERED,
};
use crate::on_alert_vm::{alert_line, follow_up_lines, WHEN_IT_ALERTS_LABEL};
use crate::operations::OperationsModel;
use crate::operations_vm::{alert_operations, placed, CalledOn};
use crate::registry::{Registry, ALERT_ACTIONS, ALERT_LINES, MONITOR_ACTIONS, MONITOR_LINES};
use crate::shell_state::monitors::MonitorsIn;
use crate::shell_state::operations::OperationsIn;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::{PluginsState, ShellServices};
use crate::theme_adapter::{region_token_paint, Region};
use crate::views::alerts::{
    alert_operation_line_id, monitor_follow_up_line_id, monitor_on_alert_id, named_line,
};
use crate::views::call_sheet::CallRequest;

/// Fills the Alerts entry's four slots with what operations add to its rows,
/// in their order on screen: an alert's line and buttons, a monitor's lines
/// and button. The keeper of the alerts' buttons' focus handles is made
/// here, before the view, so it follows the plugins' state first.
pub fn fill_alert_slots(registry: &mut Registry, services: &ShellServices, cx: &mut App) {
    let kept = cx.new(|cx| AlertOperations::new(services.clone(), cx));
    let s = services.clone();
    registry.fill_slot(
        ALERT_LINES,
        Box::new(move |context, _, cx| {
            context
                .alert
                .and_then(|id| operation_line(&s, id, cx))
                .into_iter()
                .collect()
        }),
    );
    let s = services.clone();
    registry.fill_slot(
        ALERT_ACTIONS,
        Box::new(move |context, _, cx| match context.alert {
            Some(id) => alert_buttons(&s, &kept, id, cx),
            None => Vec::new(),
        }),
    );
    let s = services.clone();
    registry.fill_slot(
        MONITOR_LINES,
        Box::new(move |context, _, cx| match context.monitor.as_deref() {
            Some(id) => follow_up_lines_of(&s, id, cx),
            None => Vec::new(),
        }),
    );
    let s = services.clone();
    registry.fill_slot(
        MONITOR_ACTIONS,
        Box::new(move |context, _, cx| {
            context
                .monitor
                .as_deref()
                .filter(|_| operations_offered(&s, cx))
                .map(|id| on_alert_button(&s, id))
                .into_iter()
                .collect()
        }),
    );
}

/// A focus handle for each operation's button of an open alert's row, by
/// the alert and the operation's id, kept outside `render`.
pub(crate) struct AlertOperations {
    services: ShellServices,
    focus: HashMap<AlertId, HashMap<String, FocusHandle>>,
    _subscription: Subscription,
}

impl AlertOperations {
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

    /// Keeps a handle for each operation's button an open alert's row can
    /// draw.
    fn keep_focus(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(AlertId, Vec<String>)> = {
            let state = self.services.plugins().read(cx);
            state
                .monitors()
                .alerts()
                .iter()
                .map(|alert| {
                    let operations = operations_of(state, alert)
                        .map(|(_, operations)| operations)
                        .unwrap_or_default();
                    (alert.id, focus_keys(&placed(operations)))
                })
                .collect()
        };
        self.focus
            .retain(|id, _| wanted.iter().any(|(kept, _)| kept == id));
        for (id, keys) in wanted {
            let focus = self.focus.entry(id).or_default();
            sync_operation_focus(&keys, focus, cx);
        }
    }
}

/// The open alert `id` as the model holds it.
fn open_alert(state: &PluginsState, id: AlertId) -> Option<&Alert> {
    state.monitors().alerts().iter().find(|held| held.id == id)
}

/// The operations the open `alert` offers, with its monitor's label, as the
/// model holds them; `None` while the model lacks the monitor.
fn operations_of<'a>(
    state: &'a PluginsState,
    alert: &Alert,
) -> Option<(&'a str, Vec<&'a PromptOperation>)> {
    let monitor = state.monitors().monitor(&alert.monitor_id)?;
    let operations = alert_operations(
        state.operations().operations(),
        monitor,
        alert,
        state.plugins(),
    );
    Some((monitor.label.as_str(), operations))
}

/// The operations the open alert `id` offers; none while the model lacks
/// the alert or its monitor.
fn operations_of_id(state: &PluginsState, id: AlertId) -> Vec<&PromptOperation> {
    open_alert(state, id)
        .and_then(|alert| operations_of(state, alert))
        .map(|(_, operations)| operations)
        .unwrap_or_default()
}

/// The colour of a row's secondary lines.
fn muted_paint(services: &ShellServices, cx: &App) -> Hsla {
    let native = services.appearance.read(cx).native_theme();
    region_token_paint(native, Region::RightPane, "muted-foreground", cx)
}

/// What the newest call started from the open alert `id` did.
fn operation_line(services: &ShellServices, id: AlertId, cx: &App) -> Option<AnyElement> {
    let text = services
        .plugins()
        .read(cx)
        .operations()
        .newest_call_of_alert(id)
        .map(alert_line)?;
    let muted = muted_paint(services, cx);
    Some(named_line(alert_operation_line_id(id), text, muted).into_any_element())
}

/// The operation buttons of the open alert `id`.
fn alert_buttons(
    services: &ShellServices,
    kept: &Entity<AlertOperations>,
    id: AlertId,
    cx: &App,
) -> Vec<AnyElement> {
    let Some(focus) = kept.read(cx).focus.get(&id) else {
        return Vec::new();
    };
    if !operations_offered(services, cx) {
        return Vec::new();
    }
    let pressed = services.clone();
    let press: Press = Rc::new(move |operation, focus, window, cx| {
        press_alert_operation(&pressed, id, operation, focus, window, cx);
    });
    let placed = placed(operations_of_id(services.plugins().read(cx), id));
    operation_buttons(Place::Alert(id), placed, false, focus, press)
}

/// The call of operation `id` on the open alert `alert`, as the model holds
/// them now; `None` when it is no longer offered for it.
fn alert_request(
    services: &ShellServices,
    alert: AlertId,
    id: &str,
    cx: &App,
) -> Option<CallRequest> {
    if !operations_offered(services, cx) {
        return None;
    }
    let state = services.plugins().read(cx);
    let (monitor, operations) = operations_of(state, open_alert(state, alert)?)?;
    let operation = still_offered(operations, id)?;
    Some(CallRequest {
        operation: operation.clone(),
        target: CallTarget::Alert { alert_id: alert },
        on: CalledOn::Alert {
            monitor: Some(monitor.to_owned()),
        },
        on_started: None,
    })
}

/// An alert's operation button pressed: its button takes the keyboard and
/// the call sheet opens, or nothing.
fn press_alert_operation(
    services: &ShellServices,
    alert: AlertId,
    id: &str,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let request = alert_request(services, alert, id, cx);
    open_call(services, request, NO_LONGER_OFFERED, focus, window, cx);
}

/// The lines of what monitor `id` runs when it alerts.
fn follow_up_lines_of(services: &ShellServices, id: &str, cx: &App) -> Vec<AnyElement> {
    let lines = follow_up_of(services.plugins().read(cx).operations(), id);
    let muted = muted_paint(services, cx);
    lines
        .into_iter()
        .enumerate()
        .map(|(n, text)| {
            named_line(monitor_follow_up_line_id(id, n), text, muted).into_any_element()
        })
        .collect()
}

/// The lines of what monitor `id` runs when it alerts; none while the
/// follow-ups or the operations are not known (the line would name the
/// operation from a list that is not known), and none when it runs nothing.
fn follow_up_of(operations: &OperationsModel, id: &str) -> Vec<String> {
    if !operations.follow_ups_known() || !operations.known() {
        return Vec::new();
    }
    operations
        .follow_up(id)
        .map(|follow_up| follow_up_lines(follow_up, operations))
        .unwrap_or_default()
}

/// `When it alerts…`, which opens the sheet of what monitor `id` runs when
/// it alerts: a person's monitor or a plugin's, on or off, muted or not.
fn on_alert_button(services: &ShellServices, id: &str) -> AnyElement {
    let (services, target) = (services.clone(), id.to_owned());
    Button::new(monitor_on_alert_id(id))
        .label(WHEN_IT_ALERTS_LABEL)
        .accessibility_label(WHEN_IT_ALERTS_LABEL)
        .outline()
        .small()
        .on_click(move |_, window, cx| open_on_alert(&services, &target, window, cx))
        .into_any_element()
}

/// Opens the sheet of what monitor `id` runs when it alerts; nothing when it
/// is no longer offered (the sheet opens nothing for a monitor the model no
/// longer holds).
fn open_on_alert(services: &ShellServices, id: &str, window: &mut Window, cx: &mut App) {
    if !operations_offered(services, cx) {
        tracing::debug!(
            monitor = %id,
            "a monitor's When it alerts was pressed after it was no longer offered"
        );
        return;
    }
    crate::views::on_alert_sheet::open(services.clone(), id.to_owned(), window, cx);
}
