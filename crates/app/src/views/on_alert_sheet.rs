//! The sheet that sets what a monitor runs when it alerts ([`open`]), from
//! `When it alerts…` on a monitor's row in the Alerts entry: a person's
//! monitor or a plugin's.
//!
//! - **It reads first.** It asks the daemon what the monitor runs when it
//!   opens, given up after the command timeout; `Loading…` is said while the
//!   read is out, and both menus and Save are off until it answers. A refusal
//!   or no answer says why with `Try again`, and nothing can be saved: what
//!   the monitor runs is never written over unread. The answer chooses what
//!   it read and goes to the model, so the monitor's row shows the count and
//!   the note as read now (the daemon publishes no event when they change).
//!   A read answered before the link dropped is no read of what the daemon
//!   holds after it: the drop makes it unread again, as a read that got no
//!   answer, and nothing is read by itself on the reconnect.
//! - **What it lists.** `Operation`: `None`, the prompt-based operations that
//!   open a chat and apply to the monitor (one record for an `each` monitor,
//!   a view's records for a `count` one, over its target), then the one read
//!   when it is none of those: its label when the model holds it (one that
//!   makes an intent, set through the API, among them), else that the app
//!   does not list it. The one read stays checked, and offered, until the
//!   person picks another. `Run cap`, off while `None` is chosen. Under them:
//!   that the operation runs once for each alert with no call sheet first,
//!   that it runs by itself only while the runtime's new agents work in a
//!   container (or in a sandbox as worktree agents), the daemon's ceiling of
//!   automatic runs, and that an operation that makes an intent is not
//!   listed. Nothing in the sheet turns automatic intents on.
//! - **Nothing is offered while what applies is not known.** While the
//!   plugins or the operations are not known, both menus and Save are off
//!   and the sheet says the list loads, or why it could not be read; what is
//!   chosen is kept, still named as it was.
//! - **Save** is offered once read, while the link is connected with
//!   operation commands, what applies is known, the choices differ from what
//!   was read, and no save is out. An operation chosen sets it with its run
//!   cap; `None` over one read takes it off. The answer goes to the model,
//!   is said in the status bar and closes the sheet. A refusal stays in the
//!   sheet as the daemon gave it, the choices as they were. No answer says to
//!   look at the monitor's row, has the follow-ups read again (the operations
//!   stay current) and leaves Save on: either command may be sent again, and
//!   a second changes nothing more.
//! - **A save closes only this sheet.** The kit closes only the newest
//!   dialog, so while another dialog is over the sheet the answer closes
//!   nothing: the sheet stays, says it was saved, offers no Save, and
//!   `Cancel` reads `Close`.
//! - **Keys.** `Cancel` has the keyboard when the sheet opens, and only then.
//!   Enter saves nothing and an outside click closes nothing. Escape and
//!   `Cancel` close it, except while a save is out: then `Cancel` is off and
//!   Escape does nothing, so no answer is lost. When the control that has the
//!   keyboard is no longer drawn (the read's answer replaces `Try again`), the
//!   keyboard goes to the sheet itself, so Escape and Tab never stop working.
//!
//! The log holds the monitor's id, whether it runs an operation, a saved
//! operation's id, and a refusal's status and code: never a label, a note or
//! the daemon's sentence.

use std::cell::Cell;
use std::rc::Rc;

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _, WindowExt as _};
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Context, ElementId, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};
use smithagents_core::monitor::Monitor;
use smithagents_core::prompt_operation::{CapSetting, MonitorFollowUp, OnAlert};

use crate::link::{LinkError, OperationCommands};
use crate::model::{Action, Connection};
use crate::on_alert_vm::{
    change, operation_items, removed_text, saved_text, sheet_title, unread_text, OnAlertChange,
    CONTAINER_TEXT, NO_INTENT_TEXT, NO_OPERATION_LABEL, ON_ALERT_SILENT_TEXT, ON_ALERT_TEXT,
    OPERATION_LABEL, RUN_CAP_LABEL, SAVE_LABEL, UNLISTED_TEXT,
};
use crate::operation_form_vm::{cap_items, cap_text, ceiling_text, CANCEL_LABEL, RUN_CAP_CHOICES};
use crate::operations_vm::{follow_up_operations, operation_name, OPERATIONS_UNREAD_TEXT};
use crate::sheet_vm::CLOSE_LABEL;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{
    command_error_text, StatusMessage, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::input_form::menu_entry;
use crate::views::keys::without_enter;
use crate::views::run_sheet::SHEET_WIDTH;
use crate::views::{close_own_dialog, pane_heading};

/// The sheet's content, drawn while it is open.
pub const ON_ALERT_SHEET_ID: &str = "on-alert-sheet";
pub const ON_ALERT_TITLE_ID: &str = "on-alert-title";
/// `ON_ALERT_TEXT`, `CONTAINER_TEXT`, the ceiling's sentence and
/// `NO_INTENT_TEXT`, each a line of its own.
pub const ON_ALERT_TEXT_ID: &str = "on-alert-text";
pub const ON_ALERT_CONTAINER_ID: &str = "on-alert-container";
pub const ON_ALERT_CEILING_ID: &str = "on-alert-ceiling";
pub const ON_ALERT_NO_INTENT_ID: &str = "on-alert-no-intent";
/// The menus' buttons, each labelled by its choice.
pub const ON_ALERT_OPERATION_ID: &str = "on-alert-operation";
pub const ON_ALERT_RUN_CAP_ID: &str = "on-alert-run-cap";
/// Loading, the read's failure, a refusal's sentence, or what no answer says.
pub const ON_ALERT_SAID_ID: &str = "on-alert-said";
pub const ON_ALERT_TRY_AGAIN_ID: &str = "on-alert-try-again";
pub const ON_ALERT_SAVE_ID: &str = "on-alert-save";
pub const ON_ALERT_CANCEL_ID: &str = "on-alert-cancel";

/// Entry `index` of the menu `menu` (one of the two ids above).
pub fn on_alert_choice_id(menu: &str, index: usize) -> ElementId {
    ElementId::Name(format!("{menu}-{index}").into())
}

/// Opens the sheet of what monitor `monitor_id` runs when it alerts over the
/// window and reads it; nothing when the model does not hold the monitor.
pub fn open(services: ShellServices, monitor_id: String, window: &mut Window, cx: &mut App) {
    let held = services
        .plugins
        .read(cx)
        .monitors()
        .monitor(&monitor_id)
        .cloned();
    let Some(monitor) = held else {
        tracing::debug!(monitor = %monitor_id, "a monitor's operation sheet was asked for a monitor not held");
        return;
    };
    tracing::debug!(monitor = %monitor_id, "a monitor's operation sheet opens");
    let sheet = cx.new(|cx| OnAlertSheet::new(services, monitor, window, cx));
    sheet.update(cx, |sheet, cx| sheet.read_follow_up(cx));
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        // The builder runs again whenever the dialog layer rebuilds: Cancel
        // takes the keyboard on the first run only.
        if first_build.replace(false) {
            let cancel = sheet.read(cx).cancel_focus.clone();
            cancel.focus(window, cx);
        }
        let (cancelled, closed) = (sheet.downgrade(), sheet.downgrade());
        let content = sheet.clone();
        dialog
            .width(px(SHEET_WIDTH))
            .close_button(false)
            // A click outside closes nothing.
            .overlay_closable(false)
            // Enter (the dialog's `Confirm`) saves nothing.
            .on_ok(|_, _, _| false)
            // Escape closes it, but not while a save is out: its answer would be lost.
            .on_cancel(move |_, _, cx| {
                cancelled
                    .update(cx, |sheet, _| {
                        let closes = !sheet.saving.is_busy();
                        sheet.closed |= closes;
                        closes
                    })
                    .unwrap_or(true)
            })
            .on_close(move |_, _, cx| {
                let _ = closed.update(cx, |sheet, _| sheet.closed = true);
            })
            .content(move |body, _, _| body.child(content.clone()))
    });
}

/// What the read of what the monitor runs gave.
enum Read {
    /// Out: `Loading…`.
    Reading,
    /// Refused, or no answer: why, as a person reads it.
    Failed(String),
    /// Answered: what the monitor runs, if anything.
    Answered(Option<OnAlert>),
}

/// What the last save said.
enum Note {
    /// The daemon's sentence.
    Refused(String),
    /// No answer came: the monitor may have changed.
    Silent,
    /// Saved or taken off: what the status bar said.
    Saved(String),
}

/// The colours the sheet paints with.
#[derive(Clone, Copy)]
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    destructive: Hsla,
    warn: Hsla,
}

/// One line of the sheet under `id`, in `color`.
fn line(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    Label::new(text.into())
        .id(id)
        .text_sm()
        .text_color(color)
        .into_any_element()
}

/// A caption above its control.
fn captioned(caption: &'static str, control: impl IntoElement, muted: Hsla) -> AnyElement {
    v_flex()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(caption),
        )
        .child(div().child(control))
        .into_any_element()
}

/// What the dialog draws.
struct OnAlertSheet {
    services: ShellServices,
    /// The monitor as the model held it last: what applies follows its kind
    /// and target, and the texts name it.
    monitor: Monitor,
    read: Read,
    reading: CommandSlot,
    /// The operation chosen, if any, and its run cap.
    chosen: Option<String>,
    run_cap: CapSetting,
    /// The `Operation` menu's entries as last built while the operations
    /// were known: what the menu reads while they are not.
    named: Vec<(Option<String>, String)>,
    saving: CommandSlot,
    note: Option<Note>,
    /// A save was answered: Save is gone for good.
    saved: bool,
    /// The dialog is gone or going.
    closed: bool,
    /// The sheet's own, not a tab stop: where the keyboard goes when the
    /// control that has it is no longer drawn.
    sheet_focus: FocusHandle,
    cancel_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl OnAlertSheet {
    fn new(
        services: ShellServices,
        monitor: Monitor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            // The runtime's name.
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            // The monitor, the operations, the caps and the plugins.
            cx.observe(&services.plugins, |this, _, cx| {
                this.follow_monitor(cx);
                cx.notify();
            }),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            // A control that had the keyboard is no longer drawn: the keyboard goes back to the
            // sheet, so Escape and Tab still work. It is given once the frame is done, so it
            // wins over a listener that moves it at once.
            cx.on_focus_lost(window, |this, window, cx| {
                let Some(target) = window.focus_lost_restore_target(cx) else {
                    return;
                };
                if target != this.sheet_focus {
                    return;
                }
                cx.defer_in(window, move |_, window, cx| {
                    tracing::debug!("a monitor's operation sheet's focused control is gone; keeping the keyboard in the sheet");
                    target.focus(window, cx);
                });
            }),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        this.on_dropped();
                    }
                    cx.notify();
                },
            ),
        ];
        Self {
            services,
            monitor,
            read: Read::Reading,
            reading: CommandSlot::new(),
            chosen: None,
            run_cap: CapSetting::Default,
            named: Vec::new(),
            saving: CommandSlot::new(),
            note: None,
            saved: false,
            closed: false,
            sheet_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Keeps the monitor as the model holds it; the last copy while the model lacks it.
    fn follow_monitor(&mut self, cx: &App) {
        if let Some(held) = self
            .services
            .plugins
            .read(cx)
            .monitors()
            .monitor(&self.monitor.id)
        {
            if *held != self.monitor {
                self.monitor = held.clone();
            }
        }
    }

    /// A dropped connection ends the waits that are out, and a read answered
    /// before it is no read of what the daemon holds after it: unless saved,
    /// the sheet goes back to unread, as a read that got no answer, until
    /// `Try again` answers. Nothing is read by itself on the reconnect.
    fn on_dropped(&mut self) {
        self.reading.give_up();
        self.saving.give_up();
        if !self.saved && matches!(self.read, Read::Answered(_)) {
            tracing::debug!(monitor = %self.monitor.id, "the link dropped; a monitor's operation is unread");
            self.read = Read::Failed(DAEMON_SILENT_TEXT.to_owned());
        }
    }

    /// Whether the link is connected and can call operations.
    fn linked(&self, cx: &App) -> bool {
        let conn = self.services.connection.read(cx);
        conn.connection() == Connection::Connected && conn.operation_commands().is_some()
    }

    /// Whether what applies to the monitor is known: the plugins and the operations.
    fn applies_known(&self, cx: &App) -> bool {
        let state = self.services.plugins.read(cx);
        state.plugins().known() && state.operations().known()
    }

    /// What the read answered, once it did.
    fn answered(&self) -> Option<Option<&OnAlert>> {
        match &self.read {
            Read::Answered(read) => Some(read.as_ref()),
            Read::Reading | Read::Failed(_) => None,
        }
    }

    /// Reads what the monitor runs; one read at a time.
    fn read_follow_up(&mut self, cx: &mut Context<Self>) {
        self.read = Read::Reading;
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            let future = conn
                .operation_commands()
                .filter(|_| connected)
                .map(|commands| commands.monitor_on_alert(self.monitor.id.clone()));
            (future, conn.command_timeout())
        };
        let Some(future) = future else {
            self.read = Read::Failed(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        self.reading.spawn(
            |this| &mut this.reading,
            (),
            timeout,
            future,
            cx,
            |this, (), outcome, cx| this.was_read(outcome, cx),
        );
        cx.notify();
    }

    /// The read's answer: what it read is chosen and goes to the model.
    fn was_read(
        &mut self,
        outcome: CommandOutcome<Option<MonitorFollowUp>>,
        cx: &mut Context<Self>,
    ) {
        let monitor = self.monitor.id.clone();
        self.read = match outcome {
            CommandOutcome::Answered(follow_up) => {
                tracing::debug!(%monitor, set = follow_up.is_some(), "a monitor's operation read");
                // What was said of an earlier save is answered by this read.
                if !matches!(self.note, Some(Note::Saved(_))) {
                    self.note = None;
                }
                let on_alert = follow_up.as_ref().map(|f| f.on_alert.clone());
                self.chosen = on_alert.as_ref().map(|read| read.operation_id.clone());
                self.run_cap = on_alert
                    .as_ref()
                    .map_or(CapSetting::Default, |read| read.run_cap.clone());
                let action = match follow_up {
                    Some(follow_up) => Action::FollowUpSet(follow_up),
                    None => Action::FollowUpRemoved(monitor),
                };
                ShellDispatcher::dispatch(&self.services, action, cx);
                Read::Answered(on_alert)
            }
            CommandOutcome::Error(error) => {
                tracing::warn!(error = %error.logged(), "a monitor's operation could not be read");
                Read::Failed(shown_text(
                    &command_error_text(&error),
                    MAX_SHOWN_MESSAGE_CHARS,
                ))
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(
                    "the daemon did not answer the read of a monitor's operation in time"
                );
                Read::Failed(DAEMON_SILENT_TEXT.to_owned())
            }
        };
        cx.notify();
    }

    /// What Save would send now.
    fn change(&self) -> OnAlertChange {
        match self.answered() {
            Some(read) => change(read, self.chosen.as_deref(), self.run_cap.clone()),
            None => OnAlertChange::Nothing,
        }
    }

    /// Whether Save may be pressed now.
    fn save_offered(&self, cx: &App) -> bool {
        !self.saving.is_busy()
            && !self.saved
            && !self.closed
            && self.linked(cx)
            && self.applies_known(cx)
            && self.change() != OnAlertChange::Nothing
    }

    /// Sends what changed, when Save may be pressed now.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.save_offered(cx) {
            return;
        }
        let id = self.monitor.id.clone();
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            let future = conn
                .operation_commands()
                .and_then(|commands| save_command(commands, id, self.change()));
            (future, conn.command_timeout())
        };
        let Some(future) = future else {
            return;
        };
        tracing::debug!(monitor = %self.monitor.id, "a monitor's operation is sent");
        self.note = None;
        self.saving.spawn_in(
            |this| &mut this.saving,
            (),
            timeout,
            future,
            window,
            cx,
            |this, (), outcome, window, cx| this.finished(outcome, window, cx),
        );
    }

    /// A save's outcome: answered, refused, or no answer.
    fn finished(
        &mut self,
        outcome: CommandOutcome<Option<MonitorFollowUp>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            CommandOutcome::Answered(answer) => self.answered_save(answer, window, cx),
            CommandOutcome::Error(error) => {
                tracing::warn!(error = %error.logged(), "a monitor's operation was refused");
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                self.note = Some(Note::Refused(text));
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a monitor's operation in time");
                self.note = Some(Note::Silent);
                // A person sees whether it changed: the watch reads the follow-ups again.
                ShellDispatcher::dispatch(&self.services, Action::FollowUpsStale, cx);
            }
        }
        cx.notify();
    }

    /// A save's answer: `Some` what the monitor runs now, `None` taken off.
    /// It goes to the model and is said.
    fn answered_save(
        &mut self,
        answer: Option<MonitorFollowUp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let monitor = self.monitor.id.clone();
        let (said, action) = match answer {
            Some(follow_up) => {
                let operation = &follow_up.on_alert.operation_id;
                tracing::debug!(%monitor, %operation, "a monitor's operation saved");
                (
                    saved_text(&self.monitor.label),
                    Action::FollowUpSet(follow_up),
                )
            }
            None => {
                tracing::debug!(%monitor, "a monitor's operation taken off");
                (
                    removed_text(&self.monitor.label),
                    Action::FollowUpRemoved(monitor),
                )
            }
        };
        ShellDispatcher::dispatch(&self.services, action, cx);
        self.on_saved(said, window, cx);
    }

    /// Saved: said in the status bar, Save gone for good, and the sheet
    /// closed when it is the newest dialog. Under another dialog it stays,
    /// saved, until the person closes it: the kit would close the other one.
    fn on_saved(&mut self, said: String, window: &mut Window, cx: &mut Context<Self>) {
        self.saved = true;
        self.note = Some(Note::Saved(said.clone()));
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.set_status(StatusMessage::info(said), false, cx);
        });
        if self.closed {
            return;
        }
        if close_own_dialog(&self.sheet_focus, window, cx) {
            self.closed = true;
        } else {
            tracing::debug!(
                "a monitor's operation was saved under another dialog; the sheet stays"
            );
        }
    }
}

/// The command that sends `change` for monitor `id`, its answer `Some` what
/// the monitor runs now or `None` when it was taken off; `None` when nothing
/// changed.
fn save_command(
    commands: &dyn OperationCommands,
    id: String,
    change: OnAlertChange,
) -> Option<LocalBoxFuture<'static, Result<Option<MonitorFollowUp>, LinkError>>> {
    match change {
        OnAlertChange::Set(on_alert) => Some(
            commands
                .set_monitor_on_alert(id, on_alert)
                .map(|answer| answer.map(Some))
                .boxed_local(),
        ),
        OnAlertChange::Remove => Some(
            commands
                .remove_monitor_on_alert(id)
                .map(|answer| answer.map(|()| None))
                .boxed_local(),
        ),
        OnAlertChange::Nothing => None,
    }
}

/// What a pick of a menu's entry does to the sheet.
type Pick<T> = fn(&mut OnAlertSheet, T, &mut Context<OnAlertSheet>);

/// One of the sheet's menus: each entry's value and text, the value checked,
/// the button's text, and what a pick does.
struct Menu<T> {
    id: &'static str,
    items: Vec<(T, String)>,
    chosen: T,
    shown: String,
    pick: Pick<T>,
}

impl<T: Clone + PartialEq + 'static> Menu<T> {
    /// The button reads the entry of `chosen`, which is checked; one not
    /// among the items is added, named by `name`.
    fn new(
        id: &'static str,
        mut items: Vec<(T, String)>,
        chosen: T,
        name: impl FnOnce(&T) -> String,
        pick: Pick<T>,
    ) -> Self {
        let held = items
            .iter()
            .find(|(value, _)| *value == chosen)
            .map(|(_, text)| text.clone());
        let shown = held.unwrap_or_else(|| {
            let text = name(&chosen);
            items.push((chosen.clone(), text.clone()));
            text
        });
        Self {
            id,
            items,
            chosen,
            shown,
            pick,
        }
    }

    /// The button that opens the entries; each one's text is shown on one
    /// line, cut as a label is.
    fn button(self, off: bool, sheet: WeakEntity<OnAlertSheet>) -> impl IntoElement {
        let Menu {
            id,
            items,
            chosen,
            shown,
            pick,
        } = self;
        let trigger = Button::new(id)
            .label(shown_text(&shown, MAX_SHOWN_LABEL_CHARS))
            .outline()
            .small()
            .dropdown_caret(true)
            .disabled(off);
        crate::views::overlay::dropdown_menu(trigger, move |mut menu, _, _| {
            for (index, (value, text)) in items.iter().enumerate() {
                let (sheet, value) = (sheet.clone(), value.clone());
                menu = menu.item(
                    menu_entry(
                        on_alert_choice_id(id, index),
                        shown_text(text, MAX_SHOWN_LABEL_CHARS),
                    )
                    .checked(chosen == value)
                    .on_click(move |_, _, cx| {
                        let value = value.clone();
                        let _ = sheet.update(cx, |sheet, cx| pick(sheet, value, cx));
                    }),
                );
            }
            menu
        })
    }
}

impl OnAlertSheet {
    /// `None`, the operations that apply, and the one read; while the
    /// operations are not known, the entries as last built.
    fn operation_menu(&mut self, cx: &App) -> Menu<Option<String>> {
        let state = self.services.plugins.read(cx);
        let operations = state.operations();
        let known = operations.known();
        if known {
            let offered =
                follow_up_operations(operations.operations(), &self.monitor, state.plugins());
            let read = self
                .answered()
                .flatten()
                .map(|read| read.operation_id.as_str());
            let held = read.and_then(|id| operations.operation(id));
            self.named = operation_items(read, &offered, held);
        }
        let name = |chosen: &Option<String>| match chosen {
            None => NO_OPERATION_LABEL.to_owned(),
            Some(id) if known => operations
                .operation(id)
                .map_or_else(|| UNLISTED_TEXT.to_owned(), operation_name),
            Some(_) => LOADING_TEXT.to_owned(),
        };
        Menu::new(
            ON_ALERT_OPERATION_ID,
            self.named.clone(),
            self.chosen.clone(),
            name,
            |sheet, chosen, cx| {
                sheet.chosen = chosen;
                cx.notify();
            },
        )
    }

    /// The daemon's default, `No limit`, the choices, and the run cap read.
    fn run_cap_menu(&self, cx: &App) -> Menu<CapSetting> {
        let default = self
            .services
            .plugins
            .read(cx)
            .operations()
            .caps()
            .map(|caps| caps.run_cap);
        let read = self
            .answered()
            .flatten()
            .map_or(CapSetting::Default, |read| read.run_cap.clone());
        Menu::new(
            ON_ALERT_RUN_CAP_ID,
            cap_items(read, &RUN_CAP_CHOICES, default),
            self.run_cap.clone(),
            |cap| cap_text(cap.clone(), default),
            |sheet, cap, cx| {
                sheet.run_cap = cap;
                cx.notify();
            },
        )
    }

    /// `Operation` and `Run cap`: off until read, while what applies is not
    /// known, while a save is out and once saved; `Run cap` also while `None`
    /// is chosen.
    fn menus(&mut self, muted: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let off = self.answered().is_none()
            || !self.applies_known(cx)
            || self.saving.is_busy()
            || self.saved;
        let sheet = cx.entity().downgrade();
        let operation = self.operation_menu(cx).button(off, sheet.clone());
        let run_cap = self
            .run_cap_menu(cx)
            .button(off || self.chosen.is_none(), sheet);
        h_flex()
            .w_full()
            .gap_4()
            .items_start()
            .child(captioned(OPERATION_LABEL, operation, muted))
            .child(captioned(RUN_CAP_LABEL, run_cap, muted))
            .into_any_element()
    }

    fn paint(&self, cx: &App) -> Paint {
        let native = self.services.appearance.read(cx).native_theme();
        Paint {
            foreground: token_paint(native, "popover-foreground", cx),
            muted: token_paint(native, "muted-foreground", cx),
            destructive: token_paint(native, "destructive", cx),
            warn: token_paint(native, "status-warn", cx),
        }
    }

    /// What the sheet says, its colour, and whether `Try again` goes beside
    /// it: a save's answer or silence; the link's absence; the read or its
    /// failure; what applies not known; a refusal. The first that holds.
    fn said(&self, paint: &Paint, cx: &App) -> Option<(String, Hsla, bool)> {
        match &self.note {
            Some(Note::Saved(text)) => return Some((text.clone(), paint.foreground, false)),
            // A drop during the save also left the read unread: `Try again` reads it.
            Some(Note::Silent) => {
                let retry = self.linked(cx) && matches!(self.read, Read::Failed(_));
                return Some((ON_ALERT_SILENT_TEXT.to_owned(), paint.destructive, retry));
            }
            Some(Note::Refused(_)) | None => {}
        }
        if !self.linked(cx) {
            return Some((NOT_CONNECTED_TEXT.to_owned(), paint.warn, false));
        }
        match &self.read {
            Read::Reading => return Some((LOADING_TEXT.to_owned(), paint.muted, false)),
            Read::Failed(reason) => return Some((unread_text(reason), paint.destructive, true)),
            Read::Answered(_) => {}
        }
        if !self.applies_known(cx) {
            let operations = self.services.plugins.read(cx).operations();
            let failure = operations
                .failure()
                .filter(|_| !operations.known() && !operations.reading());
            return Some(match failure {
                Some(reason) => (
                    format!(
                        "{OPERATIONS_UNREAD_TEXT}{}",
                        shown_text(reason, MAX_SHOWN_MESSAGE_CHARS)
                    ),
                    paint.destructive,
                    false,
                ),
                None => (LOADING_TEXT.to_owned(), paint.muted, false),
            });
        }
        match &self.note {
            Some(Note::Refused(text)) => Some((text.clone(), paint.destructive, false)),
            _ => None,
        }
    }

    /// What the sheet says, with `Try again` when the read failed.
    fn said_row(&self, paint: &Paint, cx: &Context<Self>) -> Option<AnyElement> {
        let (text, color, retry) = self.said(paint, cx)?;
        let retry = retry.then(|| {
            Button::new(ON_ALERT_TRY_AGAIN_ID)
                .label(TRY_AGAIN_LABEL)
                .outline()
                .small()
                .on_click(cx.listener(|this, _, _, cx| this.read_follow_up(cx)))
        });
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(text)
                            .id(ON_ALERT_SAID_ID)
                            .text_sm()
                            .text_color(color),
                    ),
                )
                .children(retry)
                .into_any_element(),
        )
    }

    /// `Cancel`, off while a save is out, and Save, which Enter never presses.
    fn buttons(&self, cx: &Context<Self>) -> impl IntoElement {
        // Once saved, Save is gone and Cancel reads Close.
        let save = (!self.saved).then(|| {
            without_enter(
                Button::new(ON_ALERT_SAVE_ID)
                    .label(SAVE_LABEL)
                    .primary()
                    .disabled(!self.save_offered(cx))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
        });
        let cancel_label = if self.saved {
            CLOSE_LABEL
        } else {
            CANCEL_LABEL
        };
        let cancel = Button::new(ON_ALERT_CANCEL_ID)
            .label(cancel_label)
            .outline()
            .track_focus(&self.cancel_focus)
            .disabled(self.saving.is_busy())
            .on_click(cx.listener(|this, _, window, cx| {
                this.closed = true;
                window.close_dialog(cx);
            }));
        h_flex()
            .w_full()
            .gap_2()
            .justify_end()
            .child(cancel)
            .children(save)
    }
}

impl Render for OnAlertSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = self.paint(cx);
        let title = SharedString::from(sheet_title(&self.monitor.label));
        let runtime = self.services.meta.read(cx).runtime_name().to_owned();
        v_flex()
            .id(ON_ALERT_SHEET_ID)
            .test_support()
            .track_focus(&self.sheet_focus)
            // The keyboard can land here when a focused control goes: named, so
            // assistive tools say the sheet rather than an unnamed group.
            .role(Role::Group)
            .aria_label(title.clone())
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                pane_heading(ON_ALERT_TITLE_ID, title, paint.foreground)
                    .w_full()
                    .min_w_0(),
            )
            .child(self.menus(paint.muted, cx))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(line(ON_ALERT_TEXT_ID, ON_ALERT_TEXT, paint.muted))
                    .child(line(ON_ALERT_CONTAINER_ID, CONTAINER_TEXT, paint.muted))
                    .child(line(
                        ON_ALERT_CEILING_ID,
                        ceiling_text(&runtime),
                        paint.muted,
                    ))
                    .child(line(ON_ALERT_NO_INTENT_ID, NO_INTENT_TEXT, paint.muted)),
            )
            .children(self.said_row(&paint, cx))
            .child(self.buttons(cx))
    }
}
