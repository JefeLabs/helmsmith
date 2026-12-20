//! The Prompt-based operations section, the last of the pane: the
//! operations of the daemon on the runtime shown, one row each in the
//! daemon's order (a person's own by label, then each plugin's).
//!
//! - The first line names the runtime and where an operation is made.
//! - A row reads the operation's label, what it applies to with its scope
//!   and outcome, and whose it is (`Yours`, or `From <plugin>`). A person's
//!   own has `Edit…`, which opens the editor, and `Delete…`, which asks
//!   first; a plugin's has neither.
//! - One delete per row at a time. Its answer takes the row away; a refusal
//!   is said on the row as the daemon gave it; a delete that got no answer
//!   says to look at the list, which is read again.
//! - While the list is not known the section says why: not connected (or no
//!   commands to read it with), whatever a read left behind; the read's
//!   failure, with `Try again`; or that it loads. Never that there is none.
//!
//! The log holds a delete's id and a refusal's status and code: never a
//! label or the daemon's sentence.

use std::collections::HashMap;

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::{
    div, AnyElement, Context, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};
use helmsmith_protocol::prompt_operation::{PromptOperation, PromptOperationOrigin};

use super::radio_group::Paint;
use crate::link::operations::OperationCommandsOf;
use crate::model::{Action, Connection};
use crate::operation_form_vm::draft_from_operation;
use crate::operations::OperationsAction;
use crate::operations_vm::{
    applies_to_text, operation_name, outcome_text, scope_text, NEW_OPERATION_LABEL,
    OPERATIONS_UNREAD_TEXT,
};
use crate::plugins_model::PluginsModel;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use crate::tools_vm::{shown_text, MAX_SHOWN_LABEL_CHARS, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, NOT_CONNECTED_TEXT};
use crate::views::command_slot::{CommandMap, CommandOutcome};
use crate::views::operation_sheet;
use crate::views::operations_watch::{OperationsReadState, OperationsWatch};
use crate::views::question::{self, Question};

/// The section's first line, which names the runtime.
pub const OPERATIONS_LINE_ID: &str = "operations-line";
/// None, not connected, loading, or unreadable (with Try again).
pub const OPERATIONS_NOTE_ID: &str = "operations-note";
pub const OPERATIONS_TRY_AGAIN_ID: &str = "operations-try-again";
pub const OPERATION_DELETE_TITLE_ID: &str = "operation-delete-title";
pub const OPERATION_DELETE_TEXT_ID: &str = "operation-delete-text";
pub const OPERATION_DELETE_CANCEL_ID: &str = "operation-delete-cancel";
pub const OPERATION_DELETE_CONFIRM_ID: &str = "operation-delete-confirm";

/// What the section says with the list known and empty.
const NO_OPERATIONS_TEXT: &str = "No prompt-based operations yet.";
/// Whose a person's own operation is.
const YOURS_TEXT: &str = "Yours";
/// A person's own operation's two buttons.
pub const OPERATION_EDIT_LABEL: &str = "Edit…";
pub const OPERATION_DELETE_LABEL: &str = "Delete…";
const DELETE_TITLE: &str = "Delete this prompt-based operation?";
const DELETE_CONFIRM_LABEL: &str = "Delete";
/// A delete that got no answer.
const DELETE_SILENT_TEXT: &str =
    "The daemon did not answer in time. Look at the list to see whether the operation was deleted.";

/// Operation `id`'s row: a group named by the row's lines.
pub fn operation_row_id(id: &str) -> ElementId {
    ElementId::Name(format!("operation-row-{id}").into())
}

/// Operation `id`'s `Edit…`.
pub fn operation_edit_id(id: &str) -> ElementId {
    ElementId::Name(format!("operation-edit-{id}").into())
}

/// Operation `id`'s `Delete…`.
pub fn operation_delete_id(id: &str) -> ElementId {
    ElementId::Name(format!("operation-delete-{id}").into())
}

/// The line on operation `id`'s row that says why its delete failed.
pub fn operation_failure_id(id: &str) -> ElementId {
    ElementId::Name(format!("operation-failure-{id}").into())
}

/// `The prompt-based operations of the daemon on <runtime>. Make one with
/// New prompt-based operation… on a table.`
fn intro_text(runtime: &str) -> String {
    format!(
        "The prompt-based operations of the daemon on {runtime}. Make one with \
         {NEW_OPERATION_LABEL} on a table."
    )
}

/// `It is removed from the daemon on <runtime>. This cannot be undone.`
fn delete_text(runtime: &str) -> String {
    format!("It is removed from the daemon on {runtime}. This cannot be undone.")
}

/// What the section says while the list is not known, and whether `Try
/// again` goes with it: not connected (or no commands to read with) before
/// anything a read left behind, then why the last read failed, else that it
/// loads.
fn unknown_note(commands: bool, connected: bool, read: &OperationsReadState) -> (String, bool) {
    if !commands || !connected {
        return (NOT_CONNECTED_TEXT.to_owned(), false);
    }
    if let OperationsReadState::Failed(reason) = read {
        return (format!("{OPERATIONS_UNREAD_TEXT}{reason}"), true);
    }
    (LOADING_TEXT.to_owned(), false)
}

/// What a row says.
struct RowVm {
    id: String,
    label: String,
    /// `<applies to> · <scope> · <outcome>`.
    detail: String,
    /// `Yours` or `From <plugin>`.
    origin: String,
    /// A person's own: it can be edited and deleted.
    own: bool,
}

/// The row of `operation`; a plugin is named by its name while the model
/// holds it, else by its id.
fn row_vm(operation: &PromptOperation, plugins: &PluginsModel) -> RowVm {
    let detail = format!(
        "{} · {} · {}",
        applies_to_text(&operation.applies_to.target, plugins),
        scope_text(operation.applies_to.scope),
        outcome_text(operation.outcome)
    );
    let (origin, own) = match &operation.origin {
        PromptOperationOrigin::User => (YOURS_TEXT.to_owned(), true),
        PromptOperationOrigin::Plugin { plugin_id } => {
            let name = plugins
                .plugin(plugin_id)
                .map(|plugin| shown_text(&plugin.name, MAX_SHOWN_LABEL_CHARS))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| shown_text(plugin_id, MAX_SHOWN_LABEL_CHARS));
            (format!("From {name}"), false)
        }
    };
    RowVm {
        id: operation.id.clone(),
        label: operation_name(operation),
        detail,
        origin,
        own,
    }
}

pub struct OperationsSection {
    services: ShellServices,
    watch: Entity<OperationsWatch>,
    /// The deletes out, by operation id.
    deleting: CommandMap<String>,
    /// What a row's last delete said: a refusal, or that no answer came.
    failures: HashMap<String, String>,
    _subscriptions: Vec<Subscription>,
}

impl OperationsSection {
    pub fn new(
        services: ShellServices,
        watch: Entity<OperationsWatch>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.observe(&watch, |_, _, cx| cx.notify()),
            cx.observe(&services.plugins(), |this, plugins, cx| {
                // A row that went takes its line with it.
                let operations = plugins.read(cx).operations();
                if operations.known() {
                    this.failures
                        .retain(|id, _| operations.operation(id).is_some());
                }
                cx.notify();
            }),
            // A dropped connection ends the wait of every delete out: each
            // may or may not have been made.
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) && !this.deleting.is_empty() {
                        this.deleting.give_up_all();
                        cx.notify();
                    }
                },
            ),
        ];
        Self {
            services,
            watch,
            deleting: CommandMap::new(),
            failures: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Opens the editor on operation `id`, as the model holds it.
    fn edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let draft = {
            let plugins = self.services.plugins().read(cx);
            plugins
                .operations()
                .operation(id)
                .map(|operation| draft_from_operation(operation, plugins.plugins()))
        };
        if let Some(draft) = draft {
            operation_sheet::open(self.services.clone(), draft, window, cx);
        }
    }

    /// Asks before deleting operation `id`: only a click, or Space, on
    /// `Delete` deletes; Enter means `Cancel`.
    fn ask_delete(&self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = self.services.meta.read(cx).runtime_name().to_owned();
        let asked = Question {
            title_id: OPERATION_DELETE_TITLE_ID,
            title: DELETE_TITLE.into(),
            description_id: OPERATION_DELETE_TEXT_ID,
            description: delete_text(&runtime).into(),
            cancel_id: OPERATION_DELETE_CANCEL_ID,
            confirm_id: OPERATION_DELETE_CONFIRM_ID,
            confirm: DELETE_CONFIRM_LABEL.into(),
            confirm_ignores_enter: true,
        };
        let view = cx.entity().downgrade();
        question::ask(
            asked,
            move |window, cx| {
                let id = id.clone();
                let _ = view.update(cx, |this, cx| this.delete(id, window, cx));
            },
            window,
            cx,
        );
    }

    /// Sends the delete of operation `id`, once while one is out.
    fn delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.deleting.contains_key(&id) {
            return;
        }
        self.failures.remove(&id);
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            let future = conn
                .operation_commands()
                .filter(|_| connected)
                .map(|commands| commands.delete_prompt_operation(id.clone()));
            (future, conn.command_timeout())
        };
        let Some(future) = future else {
            self.failures.insert(id, NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!(id = %id, "an operation's delete is sent");
        self.deleting.spawn_in(
            |this| &mut this.deleting,
            id,
            timeout,
            future,
            window,
            cx,
            |this, id, outcome, _, cx| this.deleted(id, outcome, cx),
        );
    }

    fn deleted(&mut self, id: String, outcome: CommandOutcome<()>, cx: &mut Context<Self>) {
        match outcome {
            CommandOutcome::Answered(()) => {
                tracing::debug!(id = %id, "an operation was deleted");
                self.failures.remove(&id);
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::feature(OperationsAction::Removed(id)),
                    cx,
                );
            }
            CommandOutcome::Error(error) => {
                tracing::warn!(id = %id, error = %error.logged(), "an operation's delete was refused");
                let text = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
                self.failures.insert(id, text);
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!(id = %id, "an operation's delete got no answer");
                self.failures.insert(id, DELETE_SILENT_TEXT.to_owned());
                // Whether it went shows once the list is read again.
                ShellDispatcher::dispatch(
                    &self.services,
                    Action::feature(OperationsAction::Stale),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// The note in the rows' place, with `Try again` when `retry`.
    fn note(&self, text: String, retry: bool, paint: &Paint, cx: &mut Context<Self>) -> AnyElement {
        let color = if retry {
            paint.destructive
        } else {
            paint.muted_foreground
        };
        let button = retry.then(|| {
            Button::new(OPERATIONS_TRY_AGAIN_ID)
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
                        .id(OPERATIONS_NOTE_ID)
                        .text_xs()
                        .text_color(color),
                ),
            )
            .children(button)
            .into_any_element()
    }

    /// `Edit…` and `Delete…` of a person's own operation `id`.
    fn row_buttons(&self, id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.deleting.contains_key(&id.to_owned());
        let (edited, deleted) = (id.to_owned(), id.to_owned());
        h_flex()
            .gap_2()
            .child(
                Button::new(operation_edit_id(id))
                    .label(OPERATION_EDIT_LABEL)
                    .outline()
                    .small()
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.edit(&edited, window, cx)),
                    ),
            )
            .child(
                Button::new(operation_delete_id(id))
                    .label(OPERATION_DELETE_LABEL)
                    .outline()
                    .small()
                    .loading(busy)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_delete(deleted.clone(), window, cx)
                    })),
            )
    }

    /// A row: a group named by its three lines, its buttons for a person's
    /// own, and what its last delete said.
    fn row(&self, row: RowVm, paint: &Paint, cx: &mut Context<Self>) -> impl IntoElement {
        let named = format!("{}\n{}\n{}", row.label, row.detail, row.origin);
        let buttons = row.own.then(|| self.row_buttons(&row.id, cx));
        let failure = self.failures.get(&row.id).map(|text| {
            Label::new(text.clone())
                .id(operation_failure_id(&row.id))
                .text_xs()
                .text_color(paint.destructive)
        });
        v_flex()
            .id(operation_row_id(&row.id))
            .role(Role::Group)
            .test_support()
            .aria_label(named)
            .w_full()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .text_color(paint.foreground)
                    .child(row.label),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(paint.muted_foreground)
                    .child(row.detail),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(paint.muted_foreground)
                    .child(row.origin),
            )
            .children(buttons)
            .children(failure)
    }

    /// The rows, or the note in their place.
    fn body(&self, paint: &Paint, cx: &mut Context<Self>) -> AnyElement {
        let (commands, connected) = {
            let conn = self.services.connection.read(cx);
            (
                conn.operation_commands().is_some(),
                conn.connection() == Connection::Connected,
            )
        };
        let rows: Option<Vec<RowVm>> = {
            let held = self.services.plugins().read(cx);
            let operations = held.operations();
            operations.known().then(|| {
                operations
                    .operations()
                    .iter()
                    .map(|operation| row_vm(operation, held.plugins()))
                    .collect()
            })
        };
        let Some(rows) = rows else {
            let (text, retry) = unknown_note(commands, connected, self.watch.read(cx).read());
            return self.note(text, retry, paint, cx);
        };
        if rows.is_empty() {
            return self.note(NO_OPERATIONS_TEXT.to_owned(), false, paint, cx);
        }
        v_flex()
            .w_full()
            .gap_3()
            .children(rows.into_iter().map(|row| self.row(row, paint, cx)))
            .into_any_element()
    }
}

impl Render for OperationsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.services.appearance.read(cx).native_theme(), cx);
        let runtime = self.services.meta.read(cx).runtime_name().to_owned();
        let body = self.body(&paint, cx);
        v_flex()
            .w_full()
            .gap_2()
            .child(
                Label::new(intro_text(&runtime))
                    .id(OPERATIONS_LINE_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground),
            )
            .child(body)
    }
}
