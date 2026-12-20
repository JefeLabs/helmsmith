//! The call sheet of a prompt-based operation ([`open`]): what a call will
//! send, as the daemon composes it before anything starts, and `Start`, the
//! one thing in the app that starts an operation by hand.
//!
//! - **It opens on one preview** of the operation on the request's target,
//!   given up after the command timeout. `Loading…` is said while it is out;
//!   a refusal or no answer says why with `Try again`, which reads it again
//!   (one preview at a time). The answer is kept with the operation it was
//!   asked for: Start sends that operation's id, the request's target and the
//!   repository the preview named, so the repository shown is the one used.
//! - **It shows** the operation's label, what it is called on, then, once the
//!   preview answered, the repository, how many records go to the agent and
//!   how many were left out, whether they go in a file, what Start makes on
//!   the runtime, that the records are read again when Start is pressed (for
//!   every target, one record's too), and the message whole: each of its
//!   lines a row of a list as tall as 45% of the window, of which only the
//!   rows in view are drawn. In a window too short for the whole sheet the
//!   list gives way, so the buttons stay in the dialog. The list takes the
//!   keyboard: Up, Down, Page Up, Page Down, Home and End scroll it.
//! - **Start is offered** only while the preview answered, the message holds
//!   no character that cannot be shown, the shell is connected with operation
//!   commands, the operations are known and current, the model holds the
//!   operation as it was previewed, no Start is out and none went unanswered.
//!   Its press checks these again and sends nothing when one no longer holds.
//!   Enter never presses it: a click does, or Space once the focus is on it.
//! - **It follows the operation** and says the first of these that holds:
//!   not connected; the list being read; the list unreadable, with
//!   `Try again`, which asks the watch to read it again; the list not current
//!   (an event, a plugin's change or a dropped connection marked it, and no
//!   read begun since has answered); the operation gone, for good; the
//!   operation changed since the preview, with `Try again`, which reads the
//!   preview again for the operation as the model holds it now (the title
//!   follows it).
//! - **Start's wait** is a create's for a chat and the command timeout for an
//!   intent, the outcome the preview's (what Start sends, as the sentence
//!   above Start says), and is kept on the shell's command host, so the sheet may be
//!   closed while it waits: `Cancel` stays on and closes the sheet, never the
//!   call. With the sheet open at the answer, a call made closes it and opens
//!   what it made (the agent's chat once the model holds the agent, or the
//!   intent); a refusal is said and Start is offered again; no answer, or a
//!   dropped connection, says the agent or intent may have been made, before
//!   anything else, and Start is never offered again. With the sheet closed,
//!   a notice in the window says where the call's agent or intent is, or why
//!   it was not started; nothing opens by itself.
//! - **A call made is never made twice, and closes only this sheet.** Once
//!   one was made, Start is never offered again, whatever is drawn. The kit
//!   closes only the newest dialog, so while another dialog is over the sheet
//!   (a remote action's run sheet opens by itself), the call's answer closes
//!   nothing: the sheet stays, says where the agent or intent is, opens
//!   nothing, offers no Start, and `Cancel` reads `Close`.
//! - **Keys.** `Cancel` has the focus when the sheet opens. Enter, wherever
//!   the keyboard is in the sheet but on Start (where it does nothing), and
//!   Escape close it and do nothing else; a click outside closes nothing. When the
//!   control that has the keyboard is no longer drawn, the keyboard goes to
//!   the sheet itself, so Escape and Tab never stop working.
//!
//! The log holds the operation's id, the target's kind and counts, the
//! call's and its agent's or intent's ids, and a refusal's status and code:
//! never the message, a label, a record's id or a reason.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::{select, Either, LocalBoxFuture};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, WindowExt as _};
use gpui_kit::{
    div, list, px, AnyElement, App, AppContext as _, Context, ElementId, FocusHandle, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, ListAlignment, ListOffset,
    ListState, ParentElement as _, Pixels, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window,
};
use helmsmith_protocol::ids::AgentId;
use helmsmith_protocol::prompt_operation::{
    CallPreview, CallTarget, OperationCall, OperationOutcome, PromptOperation,
};

use crate::call_vm::{
    left_out_line, message_hidden, message_lines, preview_failed_text, records_line,
    repository_line, start_failed_title, start_silent_text, start_text, start_wait, FILE_TEXT,
    HIDDEN_MESSAGE_TEXT, MESSAGE_LABEL, OPERATION_CHANGED_TEXT, OPERATION_GONE_TEXT,
    READ_AGAIN_TEXT, START_LABEL,
};
use crate::link::operations::OperationCommandsOf;
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::operation_form_vm::CANCEL_LABEL;
use crate::operations::OperationsAction;
use crate::operations_vm::{on_text, operation_name, CalledOn, OPERATIONS_UNREAD_TEXT};
use crate::record_actions_vm::{
    AGENT_STARTED_TEXT, AGENT_STARTED_TITLE, INTENT_CREATED_TEXT, INTENT_CREATED_TITLE,
};
use crate::sheet_vm::CLOSE_LABEL;
use crate::shell_state::agents::AgentsOf;
use crate::shell_state::operations::OperationsIn;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::table_vm::{LOADING_TEXT, TRY_AGAIN_LABEL};
use crate::theme_adapter::token_paint;
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{
    command_error_text, new_set_copies, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT,
};
use crate::views::command_slot::{CommandOutcome, CommandSlot};
use crate::views::keys::without_enter;
use crate::views::run_sheet::SHEET_WIDTH;
use crate::views::{answered, close_own_dialog, pane_heading};

/// The sheet's content, drawn while it is open.
pub const CALL_SHEET_ID: &str = "call-sheet";
pub const CALL_SHEET_TITLE_ID: &str = "call-sheet-title";
pub const CALL_ON_ID: &str = "call-on";
pub const CALL_REPOSITORY_ID: &str = "call-repository";
pub const CALL_RECORDS_ID: &str = "call-records";
pub const CALL_LEFT_OUT_ID: &str = "call-left-out";
pub const CALL_FILE_ID: &str = "call-file";
pub const CALL_START_TEXT_ID: &str = "call-start-text";
pub const CALL_READ_AGAIN_ID: &str = "call-read-again";
/// The message's box: a virtual list of its lines, which takes Up, Down, Page Up, Page Down,
/// Home and End.
pub const CALL_MESSAGE_ID: &str = "call-message";
pub const CALL_HIDDEN_ID: &str = "call-hidden";
/// Loading, a refusal's sentence, a Start's refusal, or what no answer says.
pub const CALL_SAID_ID: &str = "call-said";
pub const CALL_TRY_AGAIN_ID: &str = "call-try-again";
pub const CALL_START_ID: &str = "call-start";
pub const CALL_CANCEL_ID: &str = "call-cancel";
/// The text of a notification, after the sheet closed.
pub const CALL_NOTICE_ID: &str = "call-notice";
/// A notice's title, above its text.
pub const CALL_NOTICE_TITLE_ID: &str = "call-notice-title";

/// The message's box's height, as a share of the window's.
const MESSAGE_SHARE: f32 = 0.45;
/// How far past the lines in view the lines are laid out.
const MESSAGE_OVERDRAW: f32 = 640.;
/// How far Up and Down scroll the message.
const MESSAGE_STEP: f32 = 20.;

/// Line `n` of the message, a `Label`.
pub fn message_line_id(n: usize) -> ElementId {
    ElementId::Name(format!("call-message-line-{n}").into())
}

/// What a call's button has done once a Start answers with a call.
pub type OnStarted = Rc<dyn Fn(&mut App)>;

/// A call as its button was drawn.
#[derive(Clone)]
pub struct CallRequest {
    pub operation: PromptOperation,
    pub target: CallTarget,
    pub on: CalledOn,
    /// Called once when a Start answers with a call, the sheet open or closed (the selection
    /// bar clears its marks, while they are still the records the call was made on).
    pub on_started: Option<OnStarted>,
}

/// Opens the call sheet of `request` over the window and reads its preview.
pub fn open(services: ShellServices, request: CallRequest, window: &mut Window, cx: &mut App) {
    log_open(&request);
    let sheet = cx.new(|cx| CallSheet::new(services, request, window, cx));
    sheet.update(cx, |sheet, cx| {
        let operation = sheet.request.operation.clone();
        sheet.read_preview(operation, cx);
    });
    let first_build = Rc::new(Cell::new(true));
    crate::views::overlay::open_dialog(window, cx, move |dialog, window, cx| {
        // The builder runs again whenever the dialog layer rebuilds: Cancel
        // takes the focus on the first run only.
        if first_build.replace(false) {
            let cancel = sheet.read(cx).cancel_focus.clone();
            cancel.focus(window, cx);
        }
        let (confirmed, cancelled, closed) =
            (sheet.downgrade(), sheet.downgrade(), sheet.downgrade());
        let content = sheet.clone();
        dialog
            .width(px(SHEET_WIDTH))
            .close_button(false)
            // A click outside closes nothing.
            .overlay_closable(false)
            // Enter (the dialog's `Confirm`) and Escape close the sheet and do
            // nothing else; a Start that is out keeps its wait.
            .on_ok(move |_, _, cx| {
                mark_closed(&confirmed, cx);
                true
            })
            .on_cancel(move |_, _, cx| {
                mark_closed(&cancelled, cx);
                true
            })
            .on_close(move |_, _, cx| mark_closed(&closed, cx))
            // The sheet may be shorter than its content: the message's box gives way.
            .content(move |body, _, _| body.min_h_0().child(content.clone()))
    });
}

/// Opens agent `agent`'s chat once the agents domain holds it (now, if it does); given up when
/// the connection drops. Kept on `services.command_host`, so it outlives the sheet. The task
/// holds the services until it ends: the agent's arrival, the drop, or the host's clearing when
/// the shell shuts down.
pub(crate) fn open_when_known(services: &ShellServices, agent: AgentId, cx: &mut App) {
    if services.agents().read(cx).has_agent(agent) {
        tracing::debug!(%agent, "opening the chat of a call's agent");
        ShellDispatcher::dispatch(services, Action::OpenTab(agent), cx);
        return;
    }
    tracing::debug!(%agent, "a call's agent is not known yet; its chat opens when it is");
    let held = services.clone();
    let agents = services.agents().clone();
    let connection = services.connection.clone();
    services.command_host.clone().update(cx, |host, cx| {
        host.track(cx, |task_id, weak_host, host_cx| {
            let (done_tx, done_rx) = oneshot::channel::<bool>();
            let done = Rc::new(RefCell::new(Some(done_tx)));
            let on_known = done.clone();
            let known = host_cx.observe(&agents, move |_, agents, cx| {
                if agents.read(cx).has_agent(agent) {
                    if let Some(tx) = on_known.borrow_mut().take() {
                        let _ = tx.send(true);
                    }
                }
            });
            let dropped =
                host_cx.subscribe(&connection, move |_, _, event: &ConnectionEvent, _| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        if let Some(tx) = done.borrow_mut().take() {
                            let _ = tx.send(false);
                        }
                    }
                });
            host_cx.spawn(async move |_, cx| {
                let arrived = done_rx.await.unwrap_or(false);
                drop((known, dropped));
                if arrived {
                    tracing::debug!(%agent, "opening the chat of a call's agent");
                    cx.update(|cx| {
                        ShellDispatcher::dispatch(&held, Action::OpenTab(agent), cx);
                    });
                } else {
                    tracing::debug!(%agent, "the connection dropped before a call's agent was known");
                }
                let _ = weak_host.update(cx, |host, _| host.complete(task_id));
            })
        });
    });
}

/// Logs the sheet's operation and its target's kind, with the count of records it names.
fn log_open(request: &CallRequest) {
    let operation = &request.operation.id;
    match &request.target {
        CallTarget::Records { ids, .. } => tracing::debug!(
            %operation,
            target = "records",
            records = ids.len(),
            "a call sheet opens"
        ),
        CallTarget::View { .. } | CallTarget::ShapeView { .. } => {
            tracing::debug!(%operation, target = "view", "a call sheet opens");
        }
        CallTarget::Alert { alert_id } => {
            tracing::debug!(%operation, target = "alert", alert = %alert_id, "a call sheet opens");
        }
    }
}

/// Notes that the dialog of `sheet` is gone or going: a Start's answer is then told in a notice.
fn mark_closed(sheet: &WeakEntity<CallSheet>, cx: &mut App) {
    let _ = sheet.update(cx, |sheet, _| sheet.closed = true);
}

/// What the preview's read gave.
enum Preview {
    /// Out: `Loading…`.
    Reading,
    /// Refused, or no answer: why, as a person reads it.
    Failed(String),
    /// Answered.
    Answered(Box<Shown>),
}

/// A preview's answer, ready to draw. The message's lines are built once, when the answer
/// comes, and only those in view are drawn.
struct Shown {
    /// The operation as the sheet held it when it asked.
    operation: PromptOperation,
    preview: CallPreview,
    lines: Rc<Vec<SharedString>>,
    /// The message holds a character that cannot be shown.
    hidden: bool,
    list: ListState,
}

impl Shown {
    fn new(operation: PromptOperation, preview: CallPreview) -> Self {
        let lines: Vec<SharedString> = message_lines(&preview.message)
            .into_iter()
            .map(SharedString::from)
            .collect();
        let list = ListState::new(lines.len(), ListAlignment::Top, px(MESSAGE_OVERDRAW));
        Self {
            operation,
            hidden: message_hidden(&preview.message),
            preview,
            lines: Rc::new(lines),
            list,
        }
    }

    /// Scrolls the message by `keystroke`: a step with Up or Down, a view with Page Up or Page
    /// Down, to the first or the last line with Home or End. Whether it was one of those keys.
    fn scroll_by_key(&self, keystroke: &Keystroke) -> bool {
        let held = &keystroke.modifiers;
        if held.platform || held.control || held.alt {
            return false;
        }
        let view = self.list.viewport_bounds().size.height;
        let page = (view - px(MESSAGE_STEP)).max(px(MESSAGE_STEP));
        match keystroke.key.as_str() {
            "down" => self.list.scroll_by(px(MESSAGE_STEP)),
            "up" => self.list.scroll_by(px(-MESSAGE_STEP)),
            "pagedown" => self.list.scroll_by(page),
            "pageup" => self.list.scroll_by(-page),
            "home" => self.list.scroll_to(ListOffset::default()),
            "end" => self.list.scroll_to_end(),
            _ => return false,
        }
        true
    }
}

/// What `Try again` reads again.
#[derive(Clone, Copy)]
enum Retry {
    /// The preview, for the operation as the model holds it now.
    Preview,
    /// The operations' list, by the watch.
    List,
}

/// What the sheet says at [`CALL_SAID_ID`], its colour, and what `Try again` beside it reads.
struct Said {
    text: String,
    color: Hsla,
    retry: Option<Retry>,
}

/// The colours the sheet paints with.
#[derive(Clone, Copy)]
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    destructive: Hsla,
    warn: Hsla,
    /// The message's box's edge, and its ring while it has the keyboard.
    border: Hsla,
    ring: Hsla,
}

/// One line of the sheet under `id`, in `color`.
fn line(id: &'static str, text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    Label::new(text.into())
        .id(id)
        .text_sm()
        .text_color(color)
        .into_any_element()
}

/// What the dialog draws.
struct CallSheet {
    services: ShellServices,
    request: CallRequest,
    /// The operation the last preview was asked for.
    asked: PromptOperation,
    preview: Preview,
    previewing: CommandSlot<PromptOperation>,
    /// A Start is out.
    starting: bool,
    /// A Start got no answer: it may have made an agent or an intent, so Start is never
    /// offered again.
    silent: bool,
    /// A Start's refusal, as the daemon gave it.
    refused: Option<String>,
    /// The model stopped holding the operation: it is never offered again.
    gone: bool,
    /// A Start's answer was a call, of this outcome: Start is never offered again. The
    /// sheet, still drawn under another dialog or while it leaves, says where the call's
    /// agent or intent is.
    made: Option<OperationOutcome>,
    /// The dialog is gone or going.
    closed: bool,
    /// The sheet's own, not a tab stop: where the keyboard goes when the control that has it
    /// is no longer drawn.
    sheet_focus: FocusHandle,
    cancel_focus: FocusHandle,
    /// The message's box's: it takes the keyboard, which scrolls it.
    message_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl CallSheet {
    fn new(
        services: ShellServices,
        request: CallRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            // The repository's name.
            cx.observe(&services.agents(), |_, _, cx| cx.notify()),
            // The operation as the model holds it.
            cx.observe(&services.plugins(), |this, _, cx| {
                this.note_gone(cx);
                cx.notify();
            }),
            // A control that had the keyboard is no longer drawn (the preview's answer
            // replaces `Try again`): the keyboard goes back to the closest of its holders
            // still drawn, the message's box or the sheet, so Escape and Tab still work. It is
            // given once the frame is done, so it wins over a listener that moves it at once.
            cx.on_focus_lost(window, |this, window, cx| {
                let Some(target) = window.focus_lost_restore_target(cx) else {
                    return;
                };
                if target != this.message_focus && target != this.sheet_focus {
                    return;
                }
                cx.defer_in(window, move |_, window, cx| {
                    tracing::debug!("the call sheet's focused control is gone; keeping the keyboard in the sheet");
                    target.focus(window, cx);
                });
            }),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Dropped) {
                        // Given up, where the monitor sheet cancels its read:
                        // a preview answer queued at the drop lands as one
                        // answered just before it, which the sheet keeps by
                        // design. Start is held by `operations_current` until
                        // a read after the reconnect, and the daemon reads
                        // everything again at Start.
                        this.previewing.give_up();
                    }
                    cx.notify();
                },
            ),
        ];
        Self {
            asked: request.operation.clone(),
            services,
            request,
            preview: Preview::Reading,
            previewing: CommandSlot::new(),
            starting: false,
            silent: false,
            refused: None,
            gone: false,
            made: None,
            closed: false,
            sheet_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            message_focus: cx.focus_handle().tab_stop(true),
            _subscriptions: subscriptions,
        }
    }

    /// Whether the link is connected and can call operations.
    fn linked(&self, cx: &App) -> bool {
        let conn = self.services.connection.read(cx);
        conn.connection() == Connection::Connected && conn.operation_commands().is_some()
    }

    /// Notes, for good, that the model's list, known and current, no longer holds the
    /// operation.
    fn note_gone(&mut self, cx: &App) {
        let operations = self.services.plugins().read(cx).operations();
        let id = &self.request.operation.id;
        if !self.gone
            && operations.known()
            && operations.operations_current()
            && operations.operation(id).is_none()
        {
            tracing::debug!(operation = %id, "a call sheet's operation is no longer listed");
            self.gone = true;
        }
    }

    /// Reads the preview of `operation` on the request's target; one at a time.
    fn read_preview(&mut self, operation: PromptOperation, cx: &mut Context<Self>) {
        self.preview = Preview::Reading;
        self.refused = None;
        self.asked = operation.clone();
        let (future, timeout) = {
            let conn = self.services.connection.read(cx);
            let connected = conn.connection() == Connection::Connected;
            let future = conn
                .operation_commands()
                .filter(|_| connected)
                .map(|commands| {
                    commands.preview_call(operation.id.clone(), self.request.target.clone(), None)
                });
            (future, conn.command_timeout())
        };
        let Some(future) = future else {
            self.preview = Preview::Failed(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        self.previewing.spawn(
            |this| &mut this.previewing,
            operation,
            timeout,
            future,
            cx,
            |this, operation, outcome, cx| this.previewed(operation, outcome, cx),
        );
        cx.notify();
    }

    fn previewed(
        &mut self,
        operation: PromptOperation,
        outcome: CommandOutcome<CallPreview>,
        cx: &mut Context<Self>,
    ) {
        self.preview = match outcome {
            CommandOutcome::Answered(preview) => {
                let shown = Shown::new(operation, preview);
                tracing::debug!(
                    records = shown.preview.records,
                    left_out = shown.preview.left_out,
                    in_file = shown.preview.records_in_file,
                    lines = shown.lines.len(),
                    "a call's message previewed"
                );
                Preview::Answered(Box::new(shown))
            }
            CommandOutcome::Error(error) => {
                tracing::warn!(error = %error.logged(), "a call's preview was refused");
                Preview::Failed(shown_text(
                    &command_error_text(&error),
                    MAX_SHOWN_MESSAGE_CHARS,
                ))
            }
            CommandOutcome::TimedOut | CommandOutcome::Disconnected => {
                tracing::warn!("the daemon did not answer a call's preview in time");
                Preview::Failed(DAEMON_SILENT_TEXT.to_owned())
            }
        };
        cx.notify();
    }

    /// Reads the preview again, for the operation as the model holds it now.
    fn retry_preview(&mut self, cx: &mut Context<Self>) {
        let held = self
            .services
            .plugins()
            .read(cx)
            .operations()
            .operation(&self.request.operation.id)
            .cloned();
        let operation = held.unwrap_or_else(|| self.asked.clone());
        self.read_preview(operation, cx);
    }

    /// The preview's answer, once it came.
    fn shown(&self) -> Option<&Shown> {
        match &self.preview {
            Preview::Answered(shown) => Some(shown),
            Preview::Reading | Preview::Failed(_) => None,
        }
    }

    /// Whether Start may be pressed now.
    fn start_offered(&self, cx: &App) -> bool {
        let Some(shown) = self.shown() else {
            return false;
        };
        let ended = self.made.is_some() || self.closed;
        if ended || shown.hidden || self.starting || self.silent || self.gone || !self.linked(cx) {
            return false;
        }
        let operations = self.services.plugins().read(cx).operations();
        operations.known()
            && operations.operations_current()
            && operations.operation(&shown.operation.id) == Some(&shown.operation)
    }

    /// Sends Start for the operation, the target and the repository previewed, when it may be
    /// pressed now.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.start_offered(cx) {
            return;
        }
        let Some(shown) = self.shown() else {
            return;
        };
        let id = shown.operation.id.clone();
        // What Start makes is the preview's: it is what Start sends (a changed operation is
        // refused as changed).
        let outcome = shown.preview.outcome;
        let repository = shown.preview.repository;
        let label = operation_name(&shown.operation);
        let (future, wait) = {
            let conn = self.services.connection.read(cx);
            let future = conn.operation_commands().map(|commands| {
                commands.start_call(id.clone(), self.request.target.clone(), Some(repository))
            });
            let agents = self.services.agents().read(cx);
            let defaults = agents.agent_defaults();
            let copies = new_set_copies(agents.repos());
            (
                future,
                start_wait(outcome, copies, defaults, conn.command_timeout()),
            )
        };
        let Some(future) = future else {
            return;
        };
        tracing::debug!(operation = %id, %repository, "a call's start is sent");
        self.starting = true;
        self.refused = None;
        let told = Told {
            label,
            outcome,
            on_started: self.request.on_started.clone(),
        };
        self.wait_for_start(future, wait, told, window, cx);
        cx.notify();
    }

    /// Waits for Start's answer on the shell's command host, at most `wait` and until the
    /// connection drops, holding the sheet weakly, so the sheet may close meanwhile.
    fn wait_for_start(
        &self,
        future: LocalBoxFuture<'static, Result<OperationCall, LinkError>>,
        wait: Duration,
        told: Told,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let timer = cx.background_executor().timer(wait);
        let waited = Box::pin(answered(future, timer));
        let sheet = cx.weak_entity();
        let connection = self.services.connection.clone();
        self.services.command_host.clone().update(cx, |host, cx| {
            host.track(cx, |task_id, weak_host, host_cx| {
                let (dropped_tx, dropped_rx) = oneshot::channel();
                let mut dropped_tx = Some(dropped_tx);
                let dropped =
                    host_cx.subscribe(&connection, move |_, _, event: &ConnectionEvent, _| {
                        if matches!(event, ConnectionEvent::Dropped) {
                            if let Some(tx) = dropped_tx.take() {
                                let _ = tx.send(());
                            }
                        }
                    });
                host_cx.spawn_in(window, async move |_, cx| {
                    let answer = match select(waited, dropped_rx).await {
                        Either::Left((answer, _)) => answer,
                        Either::Right(_) => None,
                    };
                    drop(dropped);
                    let _ =
                        cx.update(|window, cx| start_answered(answer, &sheet, &told, window, cx));
                    let _ = weak_host.update(cx, |host, _| host.complete(task_id));
                })
            });
        });
    }

    /// Start's answer with the sheet open: a call made closes the sheet and opens what it made
    /// (while another dialog is over the sheet, the sheet stays, says where it is and opens
    /// nothing); a refusal is said, and Start is offered again; no answer is said, and Start is
    /// never offered again.
    fn start_answered(
        &mut self,
        answer: Option<Result<OperationCall, LinkError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.starting = false;
        match answer {
            Some(Ok(call)) => {
                self.made = Some(call.outcome);
                if !close_own_dialog(&self.sheet_focus, window, cx) {
                    tracing::debug!("a call was made under another dialog; the sheet stays");
                    cx.notify();
                    return;
                }
                self.closed = true;
                match (call.outcome, call.agent_id, call.intent_id) {
                    (OperationOutcome::Chat, Some(agent), _) => {
                        open_when_known(&self.services, agent, cx);
                    }
                    (OperationOutcome::Intent, _, Some(intent)) => {
                        self.services
                            .chrome
                            .update(cx, |chrome, cx| chrome.open_intent(intent, cx));
                    }
                    _ => {}
                }
            }
            Some(Err(error)) => {
                self.refused = Some(shown_text(
                    &command_error_text(&error),
                    MAX_SHOWN_MESSAGE_CHARS,
                ));
            }
            None => self.silent = true,
        }
        cx.notify();
    }

    fn paint(&self, cx: &App) -> Paint {
        let native = self.services.appearance.read(cx).native_theme();
        Paint {
            foreground: token_paint(native, "popover-foreground", cx),
            muted: token_paint(native, "muted-foreground", cx),
            destructive: token_paint(native, "destructive", cx),
            warn: token_paint(native, "status-warn", cx),
            border: token_paint(native, "border", cx),
            ring: token_paint(native, "ring", cx),
        }
    }

    /// The title: the operation's name as the model holds it, else as it was last asked for.
    fn title(&self, cx: &App) -> String {
        let operations = self.services.plugins().read(cx).operations();
        operations
            .operation(&self.request.operation.id)
            .map_or_else(|| operation_name(&self.asked), operation_name)
    }

    /// What the sheet says: a Start's silence; the link's absence; the preview's read or its
    /// failure; nothing while a Start is out; what the list says of the operation; a Start's
    /// refusal. The first that holds.
    fn said(&self, paint: &Paint, cx: &App) -> Option<Said> {
        let say = |text: String, color: Hsla, retry: Option<Retry>| Said { text, color, retry };
        if let Some(outcome) = self.made {
            let text = match outcome {
                OperationOutcome::Chat => AGENT_STARTED_TEXT,
                OperationOutcome::Intent => INTENT_CREATED_TEXT,
            };
            return Some(say(text.to_owned(), paint.foreground, None));
        }
        if self.silent {
            let outcome = self
                .shown()
                .map_or(self.asked.outcome, |s| s.preview.outcome);
            return Some(say(
                start_silent_text(outcome).to_owned(),
                paint.destructive,
                None,
            ));
        }
        if !self.linked(cx) {
            return Some(say(NOT_CONNECTED_TEXT.to_owned(), paint.warn, None));
        }
        match &self.preview {
            Preview::Reading => return Some(say(LOADING_TEXT.to_owned(), paint.muted, None)),
            Preview::Failed(reason) => {
                let text = preview_failed_text(reason);
                return Some(say(text, paint.destructive, Some(Retry::Preview)));
            }
            Preview::Answered(_) if self.starting => return None,
            Preview::Answered(_) => {}
        }
        if let Some(said) = self.list_said(paint, cx) {
            return Some(said);
        }
        self.refused
            .clone()
            .map(|text| say(text, paint.destructive, None))
    }

    /// What the list says of the operation, while Start waits for it: not known (read, or
    /// unreadable), not current, gone, or changed since the preview.
    fn list_said(&self, paint: &Paint, cx: &App) -> Option<Said> {
        let loading = || Said {
            text: LOADING_TEXT.to_owned(),
            color: paint.muted,
            retry: None,
        };
        let operations = self.services.plugins().read(cx).operations();
        if !operations.known() {
            if operations.reading() {
                return Some(loading());
            }
            return Some(match operations.failure() {
                Some(reason) => Said {
                    text: format!("{OPERATIONS_UNREAD_TEXT}{reason}"),
                    color: paint.destructive,
                    retry: Some(Retry::List),
                },
                None => loading(),
            });
        }
        if !operations.operations_current() {
            return Some(loading());
        }
        let held = operations.operation(&self.request.operation.id);
        if self.gone || held.is_none() {
            return Some(Said {
                text: OPERATION_GONE_TEXT.to_owned(),
                color: paint.warn,
                retry: None,
            });
        }
        let previewed = self.shown().map(|shown| &shown.operation);
        (held != previewed).then(|| Said {
            text: OPERATION_CHANGED_TEXT.to_owned(),
            color: paint.warn,
            retry: Some(Retry::Preview),
        })
    }

    /// The preview's lines, once it answered: the repository, the records, what was left out,
    /// whether they go in a file, what Start makes, that the records are read again, and
    /// whether the message cannot be shown.
    fn preview_lines(&self, paint: &Paint, cx: &App) -> Vec<AnyElement> {
        let Some(shown) = self.shown() else {
            return Vec::new();
        };
        let preview = &shown.preview;
        let repos = self.services.agents().read(cx).repos();
        let runtime = self.services.meta.read(cx).runtime_name();
        let mut lines = vec![
            line(
                CALL_REPOSITORY_ID,
                repository_line(preview.repository, repos),
                paint.muted,
            ),
            line(CALL_RECORDS_ID, records_line(preview), paint.muted),
        ];
        lines.extend(left_out_line(preview).map(|text| line(CALL_LEFT_OUT_ID, text, paint.muted)));
        if preview.records_in_file {
            lines.push(line(CALL_FILE_ID, FILE_TEXT, paint.muted));
        }
        lines.push(line(
            CALL_START_TEXT_ID,
            start_text(preview.outcome, runtime),
            paint.muted,
        ));
        lines.push(line(CALL_READ_AGAIN_ID, READ_AGAIN_TEXT, paint.muted));
        if shown.hidden {
            lines.push(line(CALL_HIDDEN_ID, HIDDEN_MESSAGE_TEXT, paint.destructive));
        }
        lines
    }

    /// `Message` and the message's box, `height` tall at most: a virtual list of its lines,
    /// each a row, wrapped and never cut; a blank line keeps its place (an empty label is a
    /// line tall). The box takes the keyboard, ringed while it has it, and its keys scroll it.
    fn message(
        &self,
        height: Pixels,
        paint: &Paint,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let shown = self.shown()?;
        let lines = shown.lines.clone();
        let color = paint.foreground;
        let edge = if self.message_focus.is_focused(window) {
            paint.ring
        } else {
            paint.border
        };
        let rows = list(shown.list.clone(), move |n, _, _| match lines.get(n) {
            Some(text) => div()
                .w_full()
                .min_w_0()
                .child(
                    Label::new(text.clone())
                        .id(message_line_id(n))
                        .text_sm()
                        .text_color(color),
                )
                .into_any_element(),
            None => div().into_any_element(),
        })
        .w_full()
        .flex_1()
        .min_h_0();
        let the_box = v_flex()
            .id(CALL_MESSAGE_ID)
            .test_support()
            .role(Role::List)
            .aria_label(MESSAGE_LABEL)
            .track_focus(&self.message_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let scrolled = this
                    .shown()
                    .is_some_and(|shown| shown.scroll_by_key(&event.keystroke));
                if scrolled {
                    this.message_focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .w_full()
            .min_w_0()
            .h(height)
            .min_h_0()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(edge)
            .child(rows);
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .min_h_0()
                .gap_1()
                .child(
                    Label::new(MESSAGE_LABEL)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(paint.foreground),
                )
                .child(the_box)
                .into_any_element(),
        )
    }

    /// What the sheet says, with `Try again` when something can be read again.
    fn said_row(&self, paint: &Paint, cx: &Context<Self>) -> Option<AnyElement> {
        let said = self.said(paint, cx)?;
        let retry = said.retry.map(|retry| {
            Button::new(CALL_TRY_AGAIN_ID)
                .label(TRY_AGAIN_LABEL)
                .outline()
                .on_click(cx.listener(move |this, _, _, cx| match retry {
                    Retry::Preview => this.retry_preview(cx),
                    Retry::List => {
                        tracing::debug!("a call sheet asks for the operations again");
                        ShellDispatcher::dispatch(
                            &this.services,
                            Action::feature(OperationsAction::Stale),
                            cx,
                        );
                    }
                }))
        });
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(said.text)
                            .id(CALL_SAID_ID)
                            .text_sm()
                            .text_color(said.color),
                    ),
                )
                .children(retry)
                .into_any_element(),
        )
    }

    /// `Cancel`, which closes the sheet and never the call, and Start, which Enter never
    /// presses.
    fn buttons(&self, cx: &Context<Self>) -> impl IntoElement {
        // Once a call was made, Start is gone and Cancel reads Close.
        let start = self.made.is_none().then(|| {
            without_enter(
                Button::new(CALL_START_ID)
                    .label(START_LABEL)
                    .primary()
                    .disabled(!self.start_offered(cx))
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            )
        });
        let cancel_label = if self.made.is_some() {
            CLOSE_LABEL
        } else {
            CANCEL_LABEL
        };
        let cancel = Button::new(CALL_CANCEL_ID)
            .label(cancel_label)
            .outline()
            .track_focus(&self.cancel_focus)
            .on_click(cx.listener(|this, _, window, cx| {
                this.closed = true;
                window.close_dialog(cx);
            }));
        h_flex()
            .w_full()
            .gap_2()
            .justify_end()
            .child(cancel)
            .children(start)
    }
}

/// What a Start's answer is told with once the sheet is closed, and whom it calls.
struct Told {
    /// The operation's name, as one clean line.
    label: String,
    outcome: OperationOutcome,
    on_started: Option<OnStarted>,
}

/// Start's answer: logged, `on_started` called once for a call made, then said in the sheet
/// while it is open, else told in a notice of the window.
fn start_answered(
    answer: Option<Result<OperationCall, LinkError>>,
    sheet: &WeakEntity<CallSheet>,
    told: &Told,
    window: &mut Window,
    cx: &mut App,
) {
    match &answer {
        Some(Ok(call)) => {
            log_started(call);
            if let Some(on_started) = &told.on_started {
                on_started(cx);
            }
        }
        Some(Err(error)) => {
            tracing::warn!(error = %error.logged(), "a call's start was refused");
        }
        None => tracing::warn!("the daemon did not answer a call's start in time"),
    }
    match sheet.upgrade().filter(|sheet| !sheet.read(cx).closed) {
        Some(sheet) => sheet.update(cx, |sheet, cx| sheet.start_answered(answer, window, cx)),
        None => tell_closed(answer, told, window, cx),
    }
}

/// Logs a call made by its id and its agent's or intent's.
fn log_started(call: &OperationCall) {
    let id = call.id;
    match (call.agent_id, call.intent_id) {
        (Some(agent), _) => tracing::debug!(call = %id, %agent, "a call started"),
        (None, Some(intent)) => tracing::debug!(call = %id, %intent, "a call started"),
        (None, None) => tracing::debug!(call = %id, "a call started"),
    }
}

/// Tells Start's answer in a notice of the window, the sheet being closed: where the agent or
/// the intent is, or why nothing was started. Nothing opens by itself. The silence stays until
/// it is closed: an agent or an intent may have been made.
fn tell_closed(
    answer: Option<Result<OperationCall, LinkError>>,
    told: &Told,
    window: &mut Window,
    cx: &mut App,
) {
    let (kind, title, text, stays) = match answer {
        Some(Ok(call)) => match call.outcome {
            OperationOutcome::Chat => (
                NotificationType::Success,
                AGENT_STARTED_TITLE.to_owned(),
                AGENT_STARTED_TEXT.to_owned(),
                false,
            ),
            OperationOutcome::Intent => (
                NotificationType::Success,
                INTENT_CREATED_TITLE.to_owned(),
                INTENT_CREATED_TEXT.to_owned(),
                false,
            ),
        },
        Some(Err(error)) => (
            NotificationType::Error,
            start_failed_title(&told.label),
            shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS),
            false,
        ),
        None => (
            NotificationType::Error,
            start_failed_title(&told.label),
            start_silent_text(told.outcome).to_owned(),
            true,
        ),
    };
    let (title, text) = (SharedString::from(title), SharedString::from(text));
    // The title is drawn in the content, as the kit draws its own, so that it can be found.
    window.push_notification(
        Notification::new()
            .with_type(kind)
            .autohide(!stays)
            .content(move |_, _, cx| {
                let color = cx.theme().popover_foreground;
                v_flex()
                    .child(
                        Label::new(title.clone())
                            .id(CALL_NOTICE_TITLE_ID)
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color),
                    )
                    .child(
                        Label::new(text.clone())
                            .id(CALL_NOTICE_ID)
                            .text_sm()
                            .text_color(color),
                    )
                    .into_any_element()
            }),
        cx,
    );
}

impl Render for CallSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = self.paint(cx);
        let title = SharedString::from(self.title(cx));
        let message_height = window.viewport_size().height * MESSAGE_SHARE;
        v_flex()
            .id(CALL_SHEET_ID)
            .test_support()
            .track_focus(&self.sheet_focus)
            // The keyboard can land here when a focused control goes: named, so
            // assistive tools say the sheet rather than the whole window.
            .role(Role::Group)
            .aria_label(title.clone())
            .w_full()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .child(
                pane_heading(CALL_SHEET_TITLE_ID, title, paint.foreground)
                    .w_full()
                    .min_w_0(),
            )
            .child(line(CALL_ON_ID, on_text(&self.request.on), paint.muted))
            .children(self.preview_lines(&paint, cx))
            .children(self.message(message_height, &paint, window, cx))
            .children(self.said_row(&paint, cx))
            .child(self.buttons(cx))
    }
}
