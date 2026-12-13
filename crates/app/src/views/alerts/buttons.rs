//! The buttons of the Alerts entry's rows, the Mute menu, and the recovered
//! history under the open alerts.
//!
//! An alert's row has `Mute` (a menu of three spans) or `Unmute`, none at all
//! while its monitor is muted (that mute covers it, and the monitor's row has
//! the `Unmute` that ends it). After it, the alert's prompt-based operations
//! ([`alert_operations`]), offered as every place offers them
//! ([`crate::views::operation_buttons`]) and drawn even while its monitor is
//! muted: that mute covers telling, not acting. A press opens the call sheet
//! on the alert, or nothing when the operation is no longer offered for it.
//! A monitor's row has the same mute, `Turn on` or
//! `Turn off`, and `Delete…` for a person's monitor. A button is disabled
//! while its command is out. `Edit…` opens the monitor's sheet
//! ([`crate::views::monitor_sheet`]); a person's monitor has it, a plugin's
//! has not. `When it alerts…` opens the sheet of what the monitor runs when
//! it alerts ([`crate::views::on_alert_sheet`]): every monitor has it while
//! prompt-based operations are offered (connected, with operation commands,
//! the operations known), and a press opens nothing once the model no longer
//! holds the monitor.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{v_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    div, Anchor, AnyElement, App, Context, ElementId, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, WeakEntity, Window,
};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, MonitorTarget};
use smithagents_core::prompt_operation::{CallTarget, PromptOperation};

use super::commands::{Change, Recovered, Request, Row, RowKey};
use super::{
    alert_mute_choice_id, alert_mute_id, monitor_delete_id, monitor_edit_id, monitor_enable_id,
    monitor_mute_id, monitor_on_alert_id, recovered_row_id, AlertsView, Paint, ALERTS_RECOVERED_ID,
    ALERTS_RECOVERED_NOTE_ID,
};
use crate::alerts_vm::{
    AlertRowVm, MonitorRowVm, MuteFor, DELETE_LABEL, EDIT_LABEL, HIDE_RECOVERED_LABEL,
    MUTE_CHOICES, MUTE_LABEL, NO_RECOVERED_TEXT, RECOVERED_NOTE, SHOW_RECOVERED_LABEL,
    TURN_OFF_LABEL, TURN_ON_LABEL, UNMUTE_LABEL,
};
use crate::monitor_form_vm::draft_from_monitor;
use crate::on_alert_vm::WHEN_IT_ALERTS_LABEL;
use crate::operations_vm::{alert_operations, placed, CalledOn};
use crate::shell_state::PluginsState;
use crate::table_vm::LOADING_TEXT;
use crate::views::call_sheet::CallRequest;
use crate::views::changes::{cut, line};
use crate::views::operation_buttons::{
    focus_keys, open_call, operation_buttons, operations_offered, still_offered,
    sync_operation_focus, Place, Press, NO_LONGER_OFFERED,
};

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

impl AlertsView {
    /// An open alert's buttons: its mute, unless its monitor is muted, then
    /// its operations.
    pub(super) fn alert_buttons(
        &self,
        row: &AlertRowVm,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mute = (!row.monitor_muted)
            .then(|| self.mute_button(Row::Alert(row.id), alert_mute_id(row.id), row.muted, cx));
        let operations = self.alert_operation_buttons(row.id, cx);
        if mute.is_none() && operations.is_empty() {
            return None;
        }
        Some(
            h_flex()
                .flex_wrap()
                .gap_2()
                .children(mute)
                .children(operations)
                .into_any_element(),
        )
    }

    /// Keeps a focus handle for each operation's button an open alert's row
    /// can draw, outside `render`.
    pub(super) fn keep_operation_focus(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(AlertId, Vec<String>)> = {
            let state = self.services.plugins.read(cx);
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
        self.operation_focus
            .retain(|id, _| wanted.iter().any(|(kept, _)| kept == id));
        for (id, keys) in wanted {
            let focus = self.operation_focus.entry(id).or_default();
            sync_operation_focus(&keys, focus, cx);
        }
    }

    /// The operation buttons of the open alert `id`.
    fn alert_operation_buttons(&self, id: AlertId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(focus) = self.operation_focus.get(&id) else {
            return Vec::new();
        };
        if !operations_offered(&self.services, cx) {
            return Vec::new();
        }
        let view = cx.entity().downgrade();
        let press: Press = Rc::new(move |operation, focus, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.press_alert_operation(id, operation, focus, window, cx)
            });
        });
        let placed = placed(operations_of_id(self.services.plugins.read(cx), id));
        operation_buttons(Place::Alert(id), placed, false, focus, press)
    }

    /// The call of operation `id` on the open alert `alert`, as the model
    /// holds them now; `None` when it is no longer offered for it.
    fn alert_request(&self, alert: AlertId, id: &str, cx: &App) -> Option<CallRequest> {
        if !operations_offered(&self.services, cx) {
            return None;
        }
        let state = self.services.plugins.read(cx);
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

    /// An alert's operation button pressed: its button takes the keyboard
    /// and the call sheet opens, or nothing.
    fn press_alert_operation(
        &mut self,
        alert: AlertId,
        id: &str,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = self.alert_request(alert, id, cx);
        open_call(
            &self.services,
            request,
            NO_LONGER_OFFERED,
            focus,
            window,
            cx,
        );
    }

    /// A monitor's buttons.
    pub(super) fn monitor_buttons(&self, row: &MonitorRowVm, cx: &mut Context<Self>) -> AnyElement {
        let id = row.id.clone();
        let mute = self.mute_button(
            Row::Monitor(id.clone()),
            monitor_mute_id(&id),
            row.muted,
            cx,
        );
        let enable = self.enable_button(row, cx);
        let edit = row.editable.then(|| self.edit_button(&id, cx));
        let delete = row.editable.then(|| self.delete_button(&id, cx));
        let on_alert = operations_offered(&self.services, cx).then(|| on_alert_button(&id, cx));
        h_flex()
            .flex_wrap()
            .gap_2()
            .child(mute)
            .child(enable)
            .children(on_alert)
            .children(edit)
            .children(delete)
            .into_any_element()
    }

    /// `Edit…`, which opens the monitor's sheet.
    fn edit_button(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let target = id.to_owned();
        Button::new(monitor_edit_id(id))
            .label(EDIT_LABEL)
            .accessibility_label(EDIT_LABEL)
            .outline()
            .small()
            .on_click(
                cx.listener(move |this, _, window, cx| this.edit_monitor(&target, window, cx)),
            )
            .into_any_element()
    }

    /// Opens the sheet of monitor `id` with what the model holds of it and
    /// what the app knows of its target; nothing when the model no longer
    /// holds it.
    fn edit_monitor(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let draft = {
            let state = self.services.plugins.read(cx);
            let Some(monitor) = state.monitors().monitor(id) else {
                return;
            };
            let (plugin, resource, fields) = match &monitor.target {
                MonitorTarget::Resource {
                    plugin_id,
                    resource,
                } => {
                    let held = state.plugins().resource(plugin_id, resource);
                    (
                        state.plugins().plugin(plugin_id).map(|p| p.name.as_str()),
                        held.map(|r| r.label.as_str()),
                        held.map_or(&[][..], |r| r.fields.as_slice()),
                    )
                }
                MonitorTarget::Shape { .. } => (None, None, &[][..]),
            };
            draft_from_monitor(monitor, plugin, resource, fields)
        };
        crate::views::monitor_sheet::open(self.services.clone(), draft, window, cx);
    }

    /// `Mute`, which opens the menu of spans, or `Unmute` while `muted`.
    fn mute_button(
        &self,
        row: Row,
        id: ElementId,
        muted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.busy(&RowKey::new(row.clone(), Change::Mute));
        let label = if muted { UNMUTE_LABEL } else { MUTE_LABEL };
        let button = Button::new(id)
            .label(label)
            .accessibility_label(label)
            .outline()
            .small()
            .disabled(busy);
        if muted {
            return button
                .on_click(
                    cx.listener(move |this, _, window, cx| this.unmute(row.clone(), window, cx)),
                )
                .into_any_element();
        }
        let view = cx.entity().downgrade();
        crate::views::overlay::dropdown_menu_with_anchor(
            button,
            Anchor::TopLeft,
            move |menu, _, _| mute_menu(menu, &view, &row),
        )
        .into_any_element()
    }

    /// `Turn off` for a monitor that is on, `Turn on` for one that is off.
    fn enable_button(&self, row: &MonitorRowVm, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy(&RowKey::new(Row::Monitor(row.id.clone()), Change::Enable));
        let label = if row.enabled {
            TURN_OFF_LABEL
        } else {
            TURN_ON_LABEL
        };
        let (id, enable) = (row.id.clone(), !row.enabled);
        Button::new(monitor_enable_id(&row.id))
            .label(label)
            .accessibility_label(label)
            .outline()
            .small()
            .disabled(busy)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.request(Request::Enable(id.clone(), enable), window, cx)
            }))
            .into_any_element()
    }

    /// `Delete…`, which asks first.
    fn delete_button(&self, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.busy(&RowKey::new(Row::Monitor(id.to_owned()), Change::Delete));
        let target = id.to_owned();
        Button::new(monitor_delete_id(id))
            .label(DELETE_LABEL)
            .accessibility_label(DELETE_LABEL)
            .outline()
            .small()
            .disabled(busy)
            .on_click(
                cx.listener(move |this, _, window, cx| this.ask_delete(target.clone(), window, cx)),
            )
            .into_any_element()
    }

    /// `Show recovered` or `Hide recovered`, and under it the note and the
    /// recovered alerts when they are asked for. `rows` are the alerts read,
    /// as rows.
    pub(super) fn recovered_section(
        &self,
        rows: &[AlertRowVm],
        paint: Paint,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hidden = self.recovered == Recovered::Hidden;
        let label = if hidden {
            SHOW_RECOVERED_LABEL
        } else {
            HIDE_RECOVERED_LABEL
        };
        let toggle = Button::new(ALERTS_RECOVERED_ID)
            .label(label)
            .accessibility_label(label)
            .ghost()
            .small()
            .on_click(cx.listener(|this, _, window, cx| this.toggle_recovered(window, cx)));
        let note = self.recovered_note(paint);
        v_flex()
            .w_full()
            .child(div().w_full().px_3().py_1().child(toggle))
            .children(note)
            .children(rows.iter().map(|row| self.recovered_row(row, paint, cx)))
            .into_any_element()
    }

    /// The one line under the toggle: what the history is, that it is empty,
    /// that it loads, or why it could not be read.
    fn recovered_note(&self, paint: Paint) -> Option<AnyElement> {
        let (text, color): (String, Hsla) = match &self.recovered {
            Recovered::Hidden => return None,
            Recovered::Loading => (LOADING_TEXT.to_owned(), paint.muted),
            Recovered::Shown(alerts) if alerts.is_empty() => {
                (NO_RECOVERED_TEXT.to_owned(), paint.muted)
            }
            Recovered::Shown(_) => (RECOVERED_NOTE.to_owned(), paint.muted),
            Recovered::Failed(reason) => (reason.clone(), paint.destructive),
        };
        Some(line(ALERTS_RECOVERED_NOTE_ID, text, color).into_any_element())
    }

    /// A recovered alert's row: the cells of an open row, without its age and
    /// without buttons.
    fn recovered_row(&self, row: &AlertRowVm, paint: Paint, cx: &App) -> impl IntoElement {
        let native = self.services.appearance.read(cx).native_theme();
        let label = SharedString::from(row.accessible_label());
        v_flex()
            .id(recovered_row_id(row.id))
            .role(Role::Group)
            .test_support()
            .aria_label(label)
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(paint.border)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .child(super::chip(
                        super::alert_level_dot_id(row.id),
                        &row.level,
                        native,
                        cx,
                    ))
                    .child(cut(row.message.clone(), paint.foreground).flex_1()),
            )
            .child(cut(row.monitor.clone(), paint.muted).w_full())
            .children(
                (!row.record.is_empty()).then(|| cut(row.record.clone(), paint.muted).w_full()),
            )
    }
}

/// `When it alerts…`, which opens the sheet of what monitor `id` runs when it
/// alerts: a person's monitor or a plugin's, on or off, muted or not.
fn on_alert_button(id: &str, cx: &mut Context<AlertsView>) -> AnyElement {
    let target = id.to_owned();
    Button::new(monitor_on_alert_id(id))
        .label(WHEN_IT_ALERTS_LABEL)
        .accessibility_label(WHEN_IT_ALERTS_LABEL)
        .outline()
        .small()
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_on_alert(&target, window, cx);
        }))
        .into_any_element()
}

impl AlertsView {
    /// Opens the sheet of what monitor `id` runs when it alerts; nothing when
    /// it is no longer offered or the model no longer holds the monitor.
    fn open_on_alert(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let held = self
            .services
            .plugins
            .read(cx)
            .monitors()
            .monitor(id)
            .is_some();
        if !held || !operations_offered(&self.services, cx) {
            tracing::debug!(
                monitor = %id,
                "a monitor's When it alerts was pressed after it was no longer offered"
            );
            return;
        }
        crate::views::on_alert_sheet::open(self.services.clone(), id.to_owned(), window, cx);
    }
}

/// The Mute menu: the three spans; choosing one mutes `row` for it.
fn mute_menu(mut menu: PopupMenu, view: &WeakEntity<AlertsView>, row: &Row) -> PopupMenu {
    for choice in MUTE_CHOICES {
        let (view, row) = (view.clone(), row.clone());
        menu = menu.item(choice_item(choice).on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| this.mute(row.clone(), choice, window, cx));
        }));
    }
    menu
}

/// One span of the menu, one line, named by its words.
fn choice_item(choice: MuteFor) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .id(alert_mute_choice_id(choice))
            .role(Role::Group)
            .test_support()
            .aria_label(choice.label())
            .min_w_0()
            .text_sm()
            .truncate()
            .child(choice.label())
    })
}
