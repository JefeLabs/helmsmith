//! The buttons of prompt-based operations, drawn in a table's toolbar, its
//! selection bar, the Record panel and an alert's row ([`Place`]).
//!
//! A place offers its operations only while the shell is connected, has
//! operation commands and knows the operations ([`operations_offered`]), and
//! the model holds the place's resource: never while the list is not known,
//! and never while the link is down (the list stays known through a drop).
//! The first [`MAX_BUTTONS`](crate::operations_vm::MAX_BUTTONS) are buttons
//! and the rest entries of a `More operations` menu, in the daemon's order
//! ([`placed`](crate::operations_vm::placed)); each is labelled
//! `<label>…`, since it opens the call sheet first.
//!
//! Each button tracks a focus handle its place keeps, made outside `render`
//! ([`sync_operation_focus`]). A press hands the operation's id and the
//! handle of the button pressed (the menu's button's for an entry) to the
//! place, which focuses it before the sheet opens, so the keyboard comes
//! back to it when the sheet closes.

pub mod alerts;
pub mod record;
pub mod tool;

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::{AnyElement, App, ElementId, FocusHandle, IntoElement as _, Window};
use helmsmith_protocol::ids::AlertId;
use helmsmith_protocol::prompt_operation::PromptOperation;

use crate::link::operations::OperationCommandsOf;
use crate::model::Connection;
use crate::operations_vm::{button_label, Placed, MORE_OPERATIONS_LABEL};
use crate::shell_state::operations::OperationsIn;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::ShellServices;
use crate::views::call_sheet::CallRequest;
use crate::views::input_form::menu_entry;

/// Where a button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Toolbar,
    Selection,
    Record,
    Alert(AlertId),
}

impl Place {
    /// The place's part of an element id: `toolbar`, `selection`, `record` or `alert-<id>`.
    fn name(self) -> String {
        match self {
            Self::Toolbar => "toolbar".to_owned(),
            Self::Selection => "selection".to_owned(),
            Self::Record => "record".to_owned(),
            Self::Alert(id) => format!("alert-{id}"),
        }
    }
}

/// An operation's button in `place`: `operation-<place>-<id>` (an alert's place names its id).
pub fn operation_button_id(place: Place, operation: &str) -> ElementId {
    ElementId::Name(format!("operation-{}-{operation}", place.name()).into())
}

/// The `More operations` menu's button in `place`.
pub fn more_operations_id(place: Place) -> ElementId {
    ElementId::Name(format!("more-operations-{}", place.name()).into())
}

/// The `More operations` menu's entry for `operation` in `place`.
pub fn more_operation_entry_id(place: Place, operation: &str) -> ElementId {
    ElementId::Name(format!("more-operation-{}-{operation}", place.name()).into())
}

/// The key of the `More operations` button's handle among a place's: no
/// operation's id is empty (a person's is a UUID, a plugin's
/// `<plugin>:<id>`).
pub(crate) const MENU_FOCUS: &str = "";

/// What a press hands its place: the operation's id and the handle of the
/// button pressed.
pub(crate) type Press = Rc<dyn Fn(&str, &FocusHandle, &mut Window, &mut App)>;

/// The shell is connected and has operation commands: a table offers
/// `New prompt-based operation…` then.
pub(crate) fn operation_commands_connected(services: &ShellServices, cx: &App) -> bool {
    let conn = services.connection.read(cx);
    conn.connection() == Connection::Connected && conn.operation_commands().is_some()
}

/// Whether a place may offer operations: the shell is connected, has
/// operation commands and knows the operations.
pub(crate) fn operations_offered(services: &ShellServices, cx: &App) -> bool {
    operation_commands_connected(services, cx) && services.plugins().read(cx).operations().known()
}

/// What a press logs when its operation is no longer offered where it was
/// drawn.
pub(crate) const NO_LONGER_OFFERED: &str =
    "an operation's button was pressed after it was no longer offered";

/// Operation `id` among `offered`, what a place offers now; `None` when it
/// is no longer one of them.
pub(crate) fn still_offered<'a>(
    offered: Vec<&'a PromptOperation>,
    id: &str,
) -> Option<&'a PromptOperation> {
    offered.into_iter().find(|operation| operation.id == id)
}

/// A press's end: the button pressed (`focus`) takes the keyboard, so it
/// comes back there when the sheet closes, and the call sheet opens on
/// `request`; without one, nothing opens and `stale`, a fixed sentence, goes
/// to the log.
pub(crate) fn open_call(
    services: &ShellServices,
    request: Option<CallRequest>,
    stale: &'static str,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(request) = request else {
        tracing::debug!("{stale}");
        return;
    };
    focus.focus(window, cx);
    crate::views::call_sheet::open(services.clone(), request, window, cx);
}

/// The keys of the handles a place keeps for `placed`: each button's
/// operation id, and [`MENU_FOCUS`] while the menu has an entry.
pub(crate) fn focus_keys(placed: &Placed<'_>) -> Vec<String> {
    let mut keys: Vec<String> = placed.buttons.iter().map(|op| op.id.clone()).collect();
    if !placed.menu.is_empty() {
        keys.push(MENU_FOCUS.to_owned());
    }
    keys
}

/// Keeps one `FocusHandle` per operation button drawn in a place, as
/// `record_pane/plugin_actions.rs`' `sync_action_focus` keeps a plugin
/// action's: made outside `render`, pruned to the ids drawn.
pub(crate) fn sync_operation_focus(
    ids: &[String],
    focus: &mut HashMap<String, FocusHandle>,
    cx: &mut App,
) {
    for id in ids {
        focus.entry(id.clone()).or_insert_with(|| cx.focus_handle());
    }
    focus.retain(|id, _| ids.iter().any(|candidate| candidate == id));
}

/// The buttons of `placed.buttons` (each tracking its kept handle), then the
/// menu of `placed.menu` when it has any, each press handing its
/// operation's id and the handle of the button pressed (the menu's button's
/// for an entry) to `press`; all disabled while `disabled`. A button whose
/// handle is not kept yet is not drawn.
pub(crate) fn operation_buttons(
    place: Place,
    placed: Placed<'_>,
    disabled: bool,
    focus: &HashMap<String, FocusHandle>,
    press: Press,
) -> Vec<AnyElement> {
    let mut drawn: Vec<AnyElement> = placed
        .buttons
        .iter()
        .filter_map(|operation| {
            let handle = focus.get(&operation.id)?.clone();
            let (id, press) = (operation.id.clone(), press.clone());
            let label = button_label(operation);
            Some(
                Button::new(operation_button_id(place, &operation.id))
                    .label(label.clone())
                    .accessibility_label(label)
                    .outline()
                    .small()
                    .track_focus(&handle)
                    .disabled(disabled)
                    .on_click(move |_, window, cx| press(&id, &handle, window, cx))
                    .into_any_element(),
            )
        })
        .collect();
    let handle = focus.get(MENU_FOCUS).cloned();
    if let (false, Some(handle)) = (placed.menu.is_empty(), handle) {
        let entries: Vec<(String, String)> = placed
            .menu
            .iter()
            .map(|operation| (operation.id.clone(), button_label(operation)))
            .collect();
        let button = Button::new(more_operations_id(place))
            .label(MORE_OPERATIONS_LABEL)
            .accessibility_label(MORE_OPERATIONS_LABEL)
            .outline()
            .small()
            .track_focus(&handle)
            .disabled(disabled);
        let menu = crate::views::overlay::dropdown_menu(button, move |mut menu, _, _| {
            for (id, label) in &entries {
                let (id, press, handle) = (id.clone(), press.clone(), handle.clone());
                let entry = menu_entry(more_operation_entry_id(place, &id), label.clone());
                menu =
                    menu.item(entry.on_click(move |_, window, cx| press(&id, &handle, window, cx)));
            }
            menu
        });
        drawn.push(menu.into_any_element());
    }
    drawn
}
