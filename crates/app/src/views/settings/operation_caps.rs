//! The caps' defaults of prompt-based operations, a group of the Agent
//! defaults section right under "Agents working at once": `Record cap` and
//! `Run cap`, each a menu of `No limit` and fixed numbers (a cap read off the
//! list is an entry of its own, checked) with its help line, then the
//! ceiling the daemon holds every automatic run to.
//!
//! - The caps are the shell's model's, as the operations watch reads them.
//!   While they are not read both buttons say `Unavailable` and are off, and
//!   a line says why: not connected (or no commands to read them with), the
//!   read's failure with `Try again`, or that they load. Never a default for
//!   what was not read. Read caps stay shown when the link drops, the
//!   buttons off with the line that it is not connected (no `Try again`:
//!   the reconnect reads them again by itself).
//! - A change sends both caps: the one chosen, and the other as it was read.
//!   It is offered only while connected and while no read is out or wanted
//!   (the watch's, or the group's own on coming into view), so caps read
//!   before a drop are read again before a change is sent over them, and a
//!   change never goes out over caps the group has asked to read again. One
//!   change at a time; its answer becomes the model's caps (and when a read
//!   of the lists began while it was out, the lists are read once more, as
//!   that read may bring the caps from before the change); a refusal says
//!   the daemon's sentence; no answer says so and marks the caps and
//!   follow-ups to be read again (the operations stay current, so a call
//!   sheet's `Start` is not held off).
//! - The daemon tells no one when the caps change: each time Agent defaults
//!   comes into view while connected, the group reads them once more (not
//!   while a change is out). A refusal or no answer changes nothing shown.
//!
//! The log holds the caps set (numbers; none for no limit) and a refusal's
//! status and code: never the daemon's sentence.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    div, AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Subscription, TestSupportExt as _,
    WeakEntity, Window,
};
use helmsmith_protocol::prompt_operation::OperationCaps;

use super::kit::{menu_entry, UNAVAILABLE_LABEL};
use super::radio_group::Paint;
use crate::link::operations::OperationCommandsOf;
use crate::model::{Action, Connection};
use crate::on_alert_vm::RUN_CAP_LABEL;
use crate::operation_form_vm::{
    caps_unread_text, ceiling_text, default_cap_items, default_cap_text, RECORD_CAP_CHOICES,
    RECORD_CAP_DEFAULT_HELP, RECORD_CAP_LABEL, RUN_CAP_CHOICES, RUN_CAP_DEFAULT_HELP,
};
use crate::operations::OperationsAction;
use crate::shell_state::operations::OperationsIn;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::{ChromeState, ConnectionEvent, RightView, ShellDispatcher, ShellServices};
use crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{
    command_error_text, SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::operations_watch::OperationsWatch;
use crate::views::rail::RailEntry;

/// The group, for its bounds.
pub const OPERATION_CAPS_GROUP_ID: &str = "operation-caps-group";
pub const RECORD_CAP_DEFAULT_ID: &str = "operation-record-cap-default";
pub const RUN_CAP_DEFAULT_ID: &str = "operation-run-cap-default";
pub const RECORD_CAP_DEFAULT_HELP_ID: &str = "operation-record-cap-default-help";
pub const RUN_CAP_DEFAULT_HELP_ID: &str = "operation-run-cap-default-help";
pub const CAPS_CEILING_ID: &str = "operation-caps-ceiling";
/// Not connected, loading, or the caps' failure (with Try again).
pub const CAPS_NOTE_ID: &str = "operation-caps-note";
pub const CAPS_TRY_AGAIN_ID: &str = "operation-caps-try-again";
/// A change's refusal, or what no answer says.
pub const CAPS_ERROR_ID: &str = "operation-caps-error";

/// Entry `cap` of menu `menu` (one of the two button ids): "<menu>-none" or "<menu>-<n>".
pub fn cap_default_item_id(menu: &str, cap: Option<u32>) -> ElementId {
    ElementId::Name(match cap {
        None => format!("{menu}-none").into(),
        Some(n) => format!("{menu}-{n}").into(),
    })
}

/// One of the two caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cap {
    Record,
    Run,
}

impl Cap {
    /// Its menu's button.
    fn id(self) -> &'static str {
        match self {
            Cap::Record => RECORD_CAP_DEFAULT_ID,
            Cap::Run => RUN_CAP_DEFAULT_ID,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Cap::Record => RECORD_CAP_LABEL,
            Cap::Run => RUN_CAP_LABEL,
        }
    }

    fn help(self) -> (&'static str, &'static str) {
        match self {
            Cap::Record => (RECORD_CAP_DEFAULT_HELP_ID, RECORD_CAP_DEFAULT_HELP),
            Cap::Run => (RUN_CAP_DEFAULT_HELP_ID, RUN_CAP_DEFAULT_HELP),
        }
    }

    fn choices(self) -> &'static [u32] {
        match self {
            Cap::Record => &RECORD_CAP_CHOICES,
            Cap::Run => &RUN_CAP_CHOICES,
        }
    }

    /// This cap of `caps`; `None` is no limit.
    fn of(self, caps: OperationCaps) -> Option<u32> {
        match self {
            Cap::Record => caps.record_cap,
            Cap::Run => caps.run_cap,
        }
    }
}

/// The one command out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Out {
    /// The read sent when Agent defaults came into view.
    Read,
    Change(Cap),
}

/// Agent defaults is in view: Settings open on the right, that section expanded.
fn is_in_view(chrome: &ChromeState, cx: &App) -> bool {
    chrome.right_dock_open()
        && chrome.right_view(cx) == RightView::Entry(RailEntry::Settings)
        && chrome.settings_section_expanded(SettingsSection::AgentDefaults)
}

pub struct OperationCapsGroup {
    services: ShellServices,
    watch: Entity<OperationsWatch>,
    slot: CommandSlot<Out>,
    /// Agent defaults was in view when last looked at.
    in_view: bool,
    /// What the last change's refusal or silence says.
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl OperationCapsGroup {
    /// Made with Agent defaults when the app registers Settings' sections
    /// ([`Features::all`](crate::app_root::Features::all)), with the watch
    /// of the operations and its window.
    pub fn new(
        services: &ShellServices,
        watch: Entity<OperationsWatch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let in_view = is_in_view(services.chrome.read(cx), cx);
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&services.plugins(), |_, _, cx| cx.notify()),
            cx.observe(&watch, |_, _, cx| cx.notify()),
            cx.observe_in(&services.chrome, window, |this, _, window, cx| {
                this.notice_in_view(window, cx);
            }),
            // A drop ends the wait of what is out: a change may or may not
            // have been made.
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, _| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        this.slot.give_up();
                    }
                },
            ),
        ];
        Self {
            services: services.clone(),
            watch,
            slot: CommandSlot::new(),
            in_view,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Connected, with commands to read and change the caps with.
    fn linked(&self, cx: &App) -> bool {
        let conn = self.services.connection.read(cx);
        conn.connection() == Connection::Connected && conn.operation_commands().is_some()
    }

    /// The caps a change is sent over: read, linked, and no read out or
    /// wanted that may bring others.
    fn offered(&self, cx: &App) -> Option<OperationCaps> {
        if !self.linked(cx) {
            return None;
        }
        let operations = self.services.plugins().read(cx).operations();
        if operations.reading() || operations.reread_wanted() {
            return None;
        }
        operations.caps()
    }

    /// Why the caps are not shown or not offered, and whether `Try again`
    /// goes with it: not connected (or no commands), read or not (the
    /// reconnect reads them again by itself); else, while not read, the
    /// read's failure, or that they load. `None` once read while linked.
    fn unread_note(&self, cx: &App) -> Option<(String, bool)> {
        if !self.linked(cx) {
            return Some((NOT_CONNECTED_TEXT.to_owned(), false));
        }
        if self
            .services
            .plugins()
            .read(cx)
            .operations()
            .caps()
            .is_some()
        {
            return None;
        }
        Some(match self.watch.read(cx).caps_failure() {
            Some(reason) => (caps_unread_text(reason), true),
            None => (LOADING_TEXT.to_owned(), false),
        })
    }

    /// Reads the caps once more when Agent defaults has just come into view
    /// while linked, unless a command is out.
    fn notice_in_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_view = is_in_view(self.services.chrome.read(cx), cx);
        let came_into_view = in_view && !self.in_view;
        self.in_view = in_view;
        if came_into_view && self.linked(cx) && !self.slot.is_busy() {
            self.read(window, cx);
        }
    }

    /// Reads the caps; the answer becomes the model's, and a refusal or no
    /// answer changes nothing shown.
    fn read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.operation_commands()
                    .map(|commands| commands.operation_caps()),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        self.slot.spawn_in(
            |this| &mut this.slot,
            Out::Read,
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| match outcome {
                CommandOutcome::Answered(caps) => {
                    ShellDispatcher::dispatch(
                        &this.services,
                        Action::feature(OperationsAction::CapsSet(caps)),
                        cx,
                    );
                }
                CommandOutcome::Error(error) => {
                    tracing::warn!(error = %error.logged(), "cannot read the caps' defaults again");
                }
                CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                    tracing::warn!(
                        error = "no answer in time",
                        "cannot read the caps' defaults again"
                    );
                }
            },
        );
    }

    /// Sends `cap` as `value` with the other cap as read: only while a
    /// change is offered, and while nothing is out (a change, or the read on
    /// coming into view, whose caps it would be sent over).
    fn change(
        &mut self,
        cap: Cap,
        value: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slot.is_busy() {
            return;
        }
        let Some(read) = self.offered(cx) else {
            return;
        };
        let caps = match cap {
            Cap::Record => OperationCaps {
                record_cap: value,
                ..read
            },
            Cap::Run => OperationCaps {
                run_cap: value,
                ..read
            },
        };
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.operation_commands()
                    .map(|commands| commands.set_operation_caps(caps)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        self.error = None;
        self.slot.spawn_in(
            |this| &mut this.slot,
            Out::Change(cap),
            timeout,
            command,
            window,
            cx,
            |this, _, outcome, _, cx| this.changed(outcome, cx),
        );
    }

    fn changed(&mut self, outcome: CommandOutcome<OperationCaps>, cx: &mut Context<Self>) {
        match outcome {
            CommandOutcome::Answered(caps) => self.set(caps, cx),
            CommandOutcome::Error(error) => {
                tracing::warn!(error = %error.logged(), "a change of the caps' defaults was refused");
                self.error = Some(shown_text(
                    &command_error_text(&error),
                    MAX_SHOWN_MESSAGE_CHARS,
                ));
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(
                    error = "no answer in time",
                    "a change of the caps' defaults got no answer"
                );
                self.error = Some(DAEMON_SILENT_TEXT.to_owned());
                // Whether it was made shows once the caps are read again; the
                // operations it cannot have changed stay current.
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::feature(OperationsAction::FollowUpsStale),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// A change's answer: the model's caps. A read begun while the change
    /// was out may bring the caps from before it, so then the lists are read
    /// once more (the operations stay current), and no change is offered
    /// until that read answers.
    fn set(&self, caps: OperationCaps, cx: &mut Context<Self>) {
        tracing::debug!(
            record_cap = caps.record_cap,
            run_cap = caps.run_cap,
            "the caps' defaults set"
        );
        ShellDispatcher::dispatch(
            &self.services,
            Action::feature(OperationsAction::CapsSet(caps)),
            cx,
        );
        if self.services.plugins().read(cx).operations().reading() {
            tracing::debug!("a read is out over the caps just set; they are read again");
            ShellDispatcher::dispatch(
                &self.services,
                Action::feature(OperationsAction::FollowUpsStale),
                cx,
            );
        }
    }

    /// The line in the caps' place, with `Try again` when `retry`.
    fn note(&self, text: String, retry: bool, paint: &Paint, cx: &mut Context<Self>) -> AnyElement {
        let color = if retry {
            paint.destructive()
        } else {
            paint.muted_foreground()
        };
        let button = retry.then(|| {
            Button::new(CAPS_TRY_AGAIN_ID)
                .label(TRY_AGAIN_LABEL)
                .outline()
                .small()
                .flex_none()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.watch.update(cx, |watch, cx| watch.read_again(cx))
                }))
        });
        h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(text)
                        .id(CAPS_NOTE_ID)
                        .text_xs()
                        .text_color(color),
                ),
            )
            .children(button)
            .into_any_element()
    }
}

impl Render for OperationCapsGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.services.appearance.read(cx).native_theme(), cx);
        let runtime = self.services.meta.read(cx).runtime_name().to_owned();
        let read = self.services.plugins().read(cx).operations().caps();
        let changing = match self.slot.key() {
            Some(Out::Change(cap)) => Some(*cap),
            _ => None,
        };
        let off = self.slot.is_busy() || self.offered(cx).is_none();
        let note = self
            .unread_note(cx)
            .map(|(text, retry)| self.note(text, retry, &paint, cx));
        let error = self.error.clone().map(|text| {
            Label::new(text)
                .id(CAPS_ERROR_ID)
                .text_xs()
                .text_color(paint.destructive())
        });
        let group = cx.entity().downgrade();
        let controls = [Cap::Record, Cap::Run]
            .map(|cap| cap_control(cap, read, changing, off, &paint, &group));
        v_flex()
            .id(OPERATION_CAPS_GROUP_ID)
            .test_support()
            .w_full()
            .gap_1p5()
            .mt_2()
            .children(controls)
            .child(
                Label::new(ceiling_text(&runtime))
                    .id(CAPS_CEILING_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .children(error)
            .children(note)
    }
}

/// `cap`'s caption, its menu's button (what was read, or `Unavailable`) and
/// its help line.
fn cap_control(
    cap: Cap,
    read: Option<OperationCaps>,
    changing: Option<Cap>,
    off: bool,
    paint: &Paint,
    group: &WeakEntity<OperationCapsGroup>,
) -> impl IntoElement {
    let value = read.map(|caps| cap.of(caps));
    let label = value.map_or_else(|| UNAVAILABLE_LABEL.to_owned(), default_cap_text);
    let (help_id, help) = cap.help();
    let group = group.clone();
    v_flex()
        .w_full()
        .gap_1()
        .child(
            Label::new(cap.label())
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(paint.muted_foreground()),
        )
        .child(
            div().child(crate::views::overlay::dropdown_menu(
                Button::new(cap.id())
                    .label(label)
                    .outline()
                    .small()
                    .dropdown_caret(true)
                    .loading(changing == Some(cap))
                    .disabled(off),
                move |menu, _, _| cap_menu(menu, cap, value, &group),
            )),
        )
        .child(
            Label::new(help)
                .id(help_id)
                .text_xs()
                .text_color(paint.muted_foreground()),
        )
}

/// `cap`'s menu: `No limit`, the numbers, and the cap read when it is none
/// of them, the cap read checked. Empty while the cap is not read.
fn cap_menu(
    mut menu: PopupMenu,
    cap: Cap,
    read: Option<Option<u32>>,
    group: &WeakEntity<OperationCapsGroup>,
) -> PopupMenu {
    let Some(read) = read else {
        return menu;
    };
    for (choice, text) in default_cap_items(read, cap.choices()) {
        let group = group.clone();
        menu = menu.item(
            menu_entry(cap_default_item_id(cap.id(), choice), text)
                .checked(choice == read)
                .on_click(move |_, window, cx| {
                    let _ = group.update(cx, |group, cx| group.change(cap, choice, window, cx));
                }),
        );
    }
    menu
}
