//! What the Settings sections share.
//!
//! [`DefaultsCoordinator`] sends every change of the single `AgentDefaults`
//! record, from any section, and keeps why the last one failed under the
//! [`DefaultsControl`] it came from. [`menu_button`] and [`menu_entry`] draw
//! the sections' menus, and [`UNAVAILABLE_LABEL`] is what a button says with
//! nothing to show.
//!
//! What the Agent defaults groups that ask the daemon's programs share (the
//! Isolation group's Check and Build image, the Sandbox part's Check, the
//! Agent programs group's Check again, Try again and Install): the sentence a
//! failed program command leaves under its control, and the log line of how
//! one ended.

use std::fmt::Debug;
use std::rc::Rc;

use futures::future::LocalBoxFuture;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _};
use gpui_kit::{
    div, App, Context, ElementId, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use helmsmith_protocol::intent::AgentDefaults;

use super::radio_group::Paint;
use crate::desktop_model::link_types::LinkError;
use crate::intent_vm::intent_error_text;
use crate::registry::Read;
use crate::shell_state::{ConnectionEvent, ConnectionState};
use crate::view_models::{DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandOutcome, CommandSlot};

/// What a button says while the model has no defaults to show.
pub const UNAVAILABLE_LABEL: &str = "Unavailable";

/// A control that changes the agent defaults record, in any section: the
/// one a change was sent from, under which its failure shows. Each section
/// makes its own, with its name for the log and the id of its error line
/// ([`DefaultsControl::new`]); the Isolation radio's also tells the app
/// root of the choice ([`DefaultsControl::isolation`]).
#[derive(Clone, PartialEq, Eq)]
pub(super) struct DefaultsControl {
    name: SharedString,
    error_id: ElementId,
    tells_isolation: bool,
}

impl DefaultsControl {
    /// The control `name` (as the log says it), whose failure shows in the
    /// line `error_id`.
    pub(super) fn new(name: impl Into<SharedString>, error_id: impl Into<ElementId>) -> Self {
        Self {
            name: name.into(),
            error_id: error_id.into(),
            tells_isolation: false,
        }
    }

    /// The Isolation radio, whose failure shows in the line `error_id`: a
    /// change sent from it tells the app root an isolation was chosen here.
    pub(super) fn isolation(error_id: impl Into<ElementId>) -> Self {
        Self {
            tells_isolation: true,
            ..Self::new("Isolation", error_id)
        }
    }

    fn error_id(&self) -> ElementId {
        self.error_id.clone()
    }
}

/// The control's name, as the log says it.
impl Debug for DefaultsControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// Sends `defaults` as the runtime's agent defaults over `connection`, and
/// answers with the defaults the daemon stored: the command of the feature
/// that owns them. `None` while there is no command to send it with.
pub type WriteDefaults = Rc<
    dyn Fn(
        &ConnectionState,
        AgentDefaults,
    ) -> Option<LocalBoxFuture<'static, Result<AgentDefaults, LinkError>>>,
>;

/// Shared coordinator ensuring at most one `set_agent_defaults` command is in
/// flight across [`AgentDefaultsSection`](super::agent_defaults::AgentDefaultsSection)
/// and [`super::limits::LimitsSection`].
pub struct DefaultsCoordinator {
    defaults: Read<AgentDefaults>,
    connection: Entity<ConnectionState>,
    /// What sends the defaults; given by [`writing_with`](Self::writing_with).
    write: Option<WriteDefaults>,
    slot: CommandSlot<DefaultsControl>,
    error: Option<(DefaultsControl, String)>,
    _subscriptions: Vec<Subscription>,
}

impl DefaultsCoordinator {
    /// Changes the runtime's agent defaults, which `defaults` reads.
    pub fn new(
        defaults: Read<AgentDefaults>,
        connection: Entity<ConnectionState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(&connection, |this, _, event: &ConnectionEvent, cx| {
            if matches!(event, ConnectionEvent::Dropped) && this.slot.give_up() {
                cx.notify();
            }
        });
        Self {
            defaults,
            connection,
            write: None,
            slot: CommandSlot::new(),
            error: None,
            _subscriptions: vec![sub],
        }
    }

    /// The same coordinator, sending the defaults with `write`.
    #[must_use]
    pub fn writing_with(mut self, write: WriteDefaults) -> Self {
        self.write = Some(write);
        self
    }

    /// The command that sends `defaults`, if there is one to send it with.
    fn write_command(
        &self,
        defaults: AgentDefaults,
        cx: &App,
    ) -> Option<LocalBoxFuture<'static, Result<AgentDefaults, LinkError>>> {
        let Some(write) = &self.write else {
            tracing::error!("the agent defaults were changed with nothing to send them");
            debug_assert!(false, "a defaults coordinator was made with no writer");
            return None;
        };
        write(self.connection.read(cx), defaults)
    }

    pub(super) fn busy(&self) -> Option<DefaultsControl> {
        self.slot.key().cloned()
    }

    pub(super) fn stored_defaults(&self, cx: &App) -> Option<AgentDefaults> {
        let defaults = self.defaults.get(cx).cloned();
        if defaults.is_none() {
            tracing::debug!("no agent defaults to change");
        }
        defaults
    }

    pub(super) fn set_defaults(
        &mut self,
        control: DefaultsControl,
        defaults: AgentDefaults,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tells_isolation = control.tells_isolation;
        if self.slot.is_busy() {
            tracing::debug!(
                ?control,
                "a change of the agent defaults is already in flight"
            );
            return;
        }
        // An image of the owner's can name a private registry: the log
        // holds whether one is named, never the record.
        tracing::debug!(
            ?control,
            image = defaults.isolation.container.image.is_some(),
            "setting the agent defaults"
        );
        let command = self.write_command(defaults, cx);
        let timeout = self.connection.read(cx).command_timeout();
        let Some(command) = command else {
            self.error = Some((control, NOT_CONNECTED_TEXT.to_owned()));
            cx.notify();
            return;
        };
        self.error = None;
        self.slot.spawn_in(
            |this| &mut this.slot,
            control,
            timeout,
            command,
            window,
            cx,
            |this, control, outcome, _, cx| {
                match outcome {
                    CommandOutcome::Answered(stored) => {
                        tracing::debug!(
                            ?control,
                            image = stored.isolation.container.image.is_some(),
                            "agent defaults stored"
                        );
                    }
                    CommandOutcome::Error(e) => {
                        tracing::warn!(
                            ?control,
                            error = %e.logged(),
                            "cannot set the agent defaults"
                        );
                        this.error = Some((control, intent_error_text(&e)));
                    }
                    CommandOutcome::TimedOut => {
                        tracing::warn!(
                            ?control,
                            "the daemon did not answer a change of the agent defaults in time"
                        );
                        this.error = Some((control, DAEMON_SILENT_TEXT.to_owned()));
                    }
                    CommandOutcome::Disconnected => {
                        tracing::warn!(
                            ?control,
                            "the connection dropped while a change of the agent defaults waited"
                        );
                        this.error = Some((control, DAEMON_SILENT_TEXT.to_owned()));
                    }
                }
                cx.notify();
            },
        );
        // An Isolation choice is made on this runtime from now on: the
        // isolation the app kept for it from the form is never sent over it.
        // Told at the send, whatever the daemon answers, and after this
        // update ends, as the hook changes the app root's list.
        if tells_isolation {
            if let Some(chosen) = self.connection.read(cx).isolation_chosen() {
                cx.defer(move |cx| chosen(cx));
            }
        }
    }

    /// Why the last change failed, if `control` is the one that failed.
    pub(super) fn error_of(&self, control: DefaultsControl) -> Option<&str> {
        self.error
            .as_ref()
            .filter(|(failed, _)| *failed == control)
            .map(|(_, text)| text.as_str())
    }

    /// The line under `control` that says why its last change failed, if it
    /// is the one that failed: a status that announces itself.
    pub(super) fn error_line(
        &self,
        control: DefaultsControl,
        paint: &Paint,
    ) -> Option<impl IntoElement> {
        let (_, text) = self
            .error
            .as_ref()
            .filter(|(failed, _)| *failed == control)?;
        Some(
            div()
                .id(control.error_id())
                .role(Role::Status)
                .test_support()
                .aria_label(text.clone())
                .text_xs()
                .text_color(paint.destructive)
                .child(text.clone()),
        )
    }
}

/// A menu's button, `disabled` or not: `label` and a caret after it, both in
/// the region's text, muted while it is disabled. The kit draws its own
/// caret in its normal tone even when disabled, so the caret is drawn here.
/// Its auto start margin keeps it at the far edge of a button wider than its
/// label, with the label at the start.
pub(super) fn menu_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    disabled: bool,
    paint: &Paint,
) -> Button {
    let tone = if disabled {
        paint.muted_foreground
    } else {
        paint.foreground
    };
    Button::new(id)
        .label(label)
        .outline()
        .small()
        .text_color(tone)
        .child(
            Icon::new(IconName::ChevronDown)
                .small()
                .ml_auto()
                .text_color(tone),
        )
        .disabled(disabled)
}

/// A menu entry that reads `text`.
pub(super) fn menu_entry(id: ElementId, text: String) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .aria_label(text.clone())
            .text_sm()
            .child(text.clone())
    })
}

/// The names a person reads in lower case wherever they are written, at the
/// start of a sentence too.
const LOWER_CASE_NAMES: [&str; 2] = ["agy", "mise"];

/// Why a program command that ended in `outcome` failed, to show under its
/// control; `None` when the daemon answered. A refusal reads as
/// [`intent_error_text`] says it, except that a sentence that begins with
/// agy or mise keeps the name in lower case.
pub(super) fn failure_text<T>(outcome: &CommandOutcome<T>) -> Option<String> {
    match outcome {
        CommandOutcome::Answered(_) => None,
        CommandOutcome::Error(e) => Some(lower_case_name_kept(intent_error_text(e))),
        CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
            Some(DAEMON_SILENT_TEXT.to_owned())
        }
    }
}

/// `text` with its first letter lower case again when its first word is
/// one of [`LOWER_CASE_NAMES`], which [`intent_error_text`] capitalized.
fn lower_case_name_kept(text: String) -> String {
    let Some(first) = text.chars().next() else {
        return text;
    };
    let lowered = format!(
        "{}{}",
        first.to_ascii_lowercase(),
        &text[first.len_utf8()..]
    );
    let begins_with_a_name = LOWER_CASE_NAMES.iter().any(|name| {
        lowered
            .strip_prefix(name)
            .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    });
    if begins_with_a_name {
        lowered
    } else {
        text
    }
}

/// Logs how the program command pressed for `control` ended, by its kind
/// only.
pub(super) fn log_program_end<K: Debug, T>(control: K, outcome: &CommandOutcome<T>) {
    let silent = match outcome {
        CommandOutcome::Answered(_) => {
            tracing::debug!(?control, "program command answered");
            return;
        }
        CommandOutcome::Error(e) => {
            tracing::warn!(?control, error = %e.logged(), "a program command failed");
            return;
        }
        CommandOutcome::TimedOut => "the daemon did not answer a program command",
        CommandOutcome::Disconnected => "the connection dropped during a program command",
    };
    tracing::warn!(?control, "{silent}");
}

#[cfg(test)]
mod tests {
    use super::lower_case_name_kept;

    #[test]
    fn only_a_first_word_that_is_a_lower_case_name_turns_back() {
        let kept = |text: &str| lower_case_name_kept(text.to_owned());
        assert_eq!(kept("Agy is not held."), "agy is not held.");
        assert_eq!(
            kept("Agy's sign-in is refused."),
            "agy's sign-in is refused."
        );
        assert_eq!(
            kept("Mise failed with exit status 1"),
            "mise failed with exit status 1"
        );
        assert_eq!(kept("Mise"), "mise");
        assert_eq!(kept("Miserable."), "Miserable.");
        assert_eq!(kept("Agyle."), "Agyle.");
        assert_eq!(kept("Git could not push."), "Git could not push.");
        assert_eq!(kept("The agy sign-in."), "The agy sign-in.");
    }
}
