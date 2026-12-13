//! The watch that reads the prompt-based operations of the daemon the shell
//! is connected to, for the shell's model: the operations, the monitors'
//! follow-ups, the caps' defaults and the newest calls.
//!
//! When the model's connection becomes `Connected` (and when the watch is
//! made while it already is), the watch reads the four lists at once, each
//! given up after the command timeout. The calls ([`CALLS_READ`] of them,
//! newest first) are read by every read from a connect until they answer;
//! after that, until the connection drops, a read leaves them out. The watch
//! numbers its reads from 1: a read begins with
//! `Action::OperationsReadStarted`, and when every list has answered or been
//! given up, one `Action::OperationsRead` with the same number carries each
//! list that answered and `None` for the rest, so a list a read could not
//! get is unknown, never empty (the calls a read did not get stay as held).
//!
//! The watch's state is `Failed` when the operations' read was refused or
//! got no answer, with the reason as a person reads it; the model holds the
//! same reason. The caps' failure is kept apart
//! ([`OperationsWatch::caps_failure`]), and a read that answers them clears
//! it. A failed read is not tried again by itself: a connect, an event or
//! [`OperationsWatch::read_again`] reads again.
//!
//! The model asks to be read again when an event may have left its lists
//! wrong ([`OperationsModel::reread_wanted`](crate::operations::OperationsModel::reread_wanted)).
//! The watch then reads the operations, the follow-ups and the caps (and the
//! calls, while they have not answered) once more, but only while connected, never while a read is out, and no sooner
//! than [`REREAD_GAP`] after the last read began, so a burst of events is
//! read once. An event that arrives while a read is out leaves the mark set,
//! so exactly one more read follows it.
//!
//! When the connection drops, the reads in flight are given up, the watch is
//! idle and it marks the model stale (`Action::OperationsStale`): what the
//! model holds stays, but not current, and only the next connect's read,
//! begun after the mark, makes it current again. A reconnect replays no
//! event published while the app was away, and while disconnected the watch
//! reads nothing.
//!
//! The watch only reads: it asks the daemon for the four lists and for
//! nothing else.
//!
//! The app's log holds whether a read reads the calls, the counts of what it
//! read, and a failed list's name with the refusal's status and code;
//! nothing an operation, a follow-up or a call holds, and never a refusal's
//! sentence.

use std::time::{Duration, Instant};

use futures::future::{join4, OptionFuture};
use gpui_kit::{Context, Subscription, Task};
use smithagents_core::prompt_operation::{
    MonitorFollowUp, OperationCall, OperationCallsQuery, OperationCaps, PromptOperation,
};

use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::operations::OperationsRead;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT};
use crate::views::alerts_watch::REREAD_GAP;
use crate::views::answered;

/// How many calls a connect reads.
pub const CALLS_READ: u32 = 200;

/// Where the last read stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationsReadState {
    /// None is in flight, and the operations' last read did not fail (or the
    /// connection dropped since).
    Idle,
    /// A read is out: every list it asked for has not answered or been given up yet.
    Reading,
    /// The operations' read was refused or got no answer: the reason as a person reads it.
    Failed(String),
}

/// One command's answer: the value, or why not; `None` when none came in time.
type Answer<T> = Option<Result<T, LinkError>>;

/// What one read brought. `calls` is `None` when the read did not ask for them.
struct Answers {
    operations: Answer<Vec<PromptOperation>>,
    follow_ups: Answer<Vec<MonitorFollowUp>>,
    caps: Answer<OperationCaps>,
    calls: Option<Answer<Vec<OperationCall>>>,
}

/// Reads the shell's operations, follow-ups, caps and calls; made by the shell.
pub struct OperationsWatch {
    services: ShellServices,
    read: OperationsReadState,
    caps_failure: Option<String>,
    task: Option<Task<()>>,
    /// The one timer that waits out [`REREAD_GAP`].
    gap: Option<Task<()>>,
    last_start: Option<Instant>,
    /// The number of the last read begun; the first is 1.
    number: u64,
    /// The calls have not answered since the watch was made or the
    /// connection last dropped: every read asks for them.
    calls_due: bool,
    _subscriptions: Vec<Subscription>,
}

impl OperationsWatch {
    /// Watches `services.connection` and `services.plugins`, and reads at
    /// once when it is connected.
    pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let subscriptions = vec![
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| match event {
                    ConnectionEvent::Connected => this.read_again(cx),
                    ConnectionEvent::Dropped => this.on_connection_dropped(cx),
                },
            ),
            cx.observe(&services.plugins, |this, _, cx| this.wake(cx)),
        ];
        let mut watch = Self {
            services,
            read: OperationsReadState::Idle,
            caps_failure: None,
            task: None,
            gap: None,
            last_start: None,
            number: 0,
            calls_due: true,
            _subscriptions: subscriptions,
        };
        if connected {
            watch.read_again(cx);
        }
        watch
    }

    /// Where the last read stands; `Failed` carries the reason as a person reads it.
    pub fn read(&self) -> &OperationsReadState {
        &self.read
    }

    /// Why the caps' last read failed, as a person reads it; `None` once they are read.
    pub fn caps_failure(&self) -> Option<&str> {
        self.caps_failure.as_deref()
    }

    /// Reads now (`Try again`): nothing while a read is out, not connected, or with no commands.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() {
            return;
        }
        let with_calls = self.calls_due;
        let (operations, follow_ups, caps, calls, timeout) = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            let Some(commands) = conn.operation_commands() else {
                return;
            };
            (
                commands.prompt_operations(),
                commands.monitor_follow_ups(),
                commands.operation_caps(),
                with_calls.then(|| {
                    commands.operation_calls(OperationCallsQuery {
                        limit: Some(CALLS_READ),
                        ..Default::default()
                    })
                }),
                conn.command_timeout(),
            )
        };
        let executor = cx.background_executor().clone();
        let calls: OptionFuture<_> = calls
            .map(|calls| answered(calls, executor.timer(timeout)))
            .into();
        let reads = join4(
            answered(operations, executor.timer(timeout)),
            answered(follow_ups, executor.timer(timeout)),
            answered(caps, executor.timer(timeout)),
            calls,
        );
        self.gap = None;
        self.last_start = Some(executor.now());
        self.number += 1;
        let number = self.number;
        self.read = OperationsReadState::Reading;
        ShellDispatcher::dispatch(&self.services, Action::OperationsReadStarted(number), cx);
        tracing::debug!(calls = with_calls, "reading the prompt-based operations");
        self.task = Some(cx.spawn(async move |this, cx| {
            let (operations, follow_ups, caps, calls) = reads.await;
            let answers = Answers {
                operations,
                follow_ups,
                caps,
                calls,
            };
            let _ = this.update(cx, |this, cx| this.answered(number, answers, cx));
        }));
        cx.notify();
    }

    /// Reads again when the model asks and nothing stands in the way: the
    /// connection is up, no read is out, and [`REREAD_GAP`] has passed since
    /// the last one began (else one timer waits it out).
    fn wake(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || self.gap.is_some() {
            return;
        }
        if !self.services.plugins.read(cx).operations().reread_wanted() {
            return;
        }
        let ready = {
            let conn = self.services.connection.read(cx);
            conn.connection() == Connection::Connected && conn.operation_commands().is_some()
        };
        if !ready {
            return;
        }
        let executor = cx.background_executor();
        let wait = self.last_start.map_or(Duration::ZERO, |start| {
            (start + REREAD_GAP).saturating_duration_since(executor.now())
        });
        if wait.is_zero() {
            self.read_again(cx);
            return;
        }
        let timer = executor.timer(wait);
        self.gap = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.gap = None;
                this.wake(cx);
            });
        }));
    }

    /// Gives every read up when the connection drops, and marks what the
    /// model holds as not current: the next connect's read makes it so again.
    fn on_connection_dropped(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.gap = None;
        self.calls_due = true;
        self.read = OperationsReadState::Idle;
        self.caps_failure = None;
        ShellDispatcher::dispatch(&self.services, Action::OperationsStale, cx);
        cx.notify();
    }

    /// Read `number` is over: the model gets what answered, the watch keeps
    /// why the operations and the caps were not read. Then reads again if
    /// events asked for it meanwhile.
    fn answered(&mut self, number: u64, answers: Answers, cx: &mut Context<Self>) {
        self.task = None;
        let Answers {
            operations,
            follow_ups,
            caps,
            calls,
        } = answers;
        let (operations, failure) = kept("operations", operations);
        let (follow_ups, _) = kept("follow_ups", follow_ups);
        let (caps, caps_failure) = kept("caps", caps);
        let calls = calls.and_then(|calls| kept("calls", calls).0);
        if calls.is_some() {
            self.calls_due = false;
        }
        tracing::debug!(
            operations = operations.as_ref().map(Vec::len),
            follow_ups = follow_ups.as_ref().map(Vec::len),
            calls = calls.as_ref().map(Vec::len),
            "prompt-based operations read"
        );
        self.read = failure
            .clone()
            .map_or(OperationsReadState::Idle, OperationsReadState::Failed);
        self.caps_failure = caps_failure;
        let read = OperationsRead {
            number,
            operations,
            follow_ups,
            caps,
            calls,
            failure,
        };
        ShellDispatcher::dispatch(&self.services, Action::OperationsRead(read), cx);
        cx.notify();
        self.wake(cx);
    }
}

/// `list`'s answer, or `None` and why not as a person reads it: a refusal as
/// the daemon gave it, a silence as [`DAEMON_SILENT_TEXT`]. A failure is
/// logged by the list's name and the refusal's status and code only: the
/// daemon's sentence can quote what an operation holds.
fn kept<T>(list: &'static str, answer: Answer<T>) -> (Option<T>, Option<String>) {
    match answer {
        Some(Ok(value)) => (Some(value), None),
        Some(Err(error)) => {
            tracing::warn!(list, error = %error.logged(), "cannot read the prompt-based operations");
            let reason = shown_text(&command_error_text(&error), MAX_SHOWN_MESSAGE_CHARS);
            (None, Some(reason))
        }
        None => {
            tracing::warn!(
                list,
                error = "no answer in time",
                "cannot read the prompt-based operations"
            );
            (None, Some(DAEMON_SILENT_TEXT.to_owned()))
        }
    }
}
