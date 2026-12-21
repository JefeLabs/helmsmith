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
//! `OperationsAction::ReadStarted`, and when every list has answered or been
//! given up, one `OperationsAction::Read` with the same number carries each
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
//! calls, while they have not answered) once more, but only while
//! connected, never while a read is out, and no sooner than [`REREAD_GAP`]
//! after the last read began, so a burst of events is read once. An event
//! that arrives while a read is out leaves the mark set, so exactly one more
//! read follows it. A follow-up's note follows the runtime's agent defaults,
//! which the daemon publishes no event for: when the defaults read change
//! from one record to a different one, the watch marks the follow-ups to be
//! read again (`OperationsAction::FollowUpsStale`, which leaves the operations
//! current). The defaults' first read marks nothing.
//!
//! When the connection drops, the reads in flight are given up, the watch is
//! idle and it marks the model stale (`OperationsAction::Stale`): what the
//! model holds stays, but not current, and only the next connect's read,
//! begun after the mark, makes it current again. A reconnect replays no
//! event published while the app was away, and while disconnected the watch
//! reads nothing.
//!
//! The watch only reads: it asks the daemon for the four lists and for
//! nothing else.
//!
//! The watch also tells the model's news, the live ends of automatic runs,
//! in the window's notifications. The shell hands it the window each time
//! the plugins change ([`OperationsWatch::tell_news`]); the first news not
//! told waits [`TELL_WINDOW`] for the rest of its burst, then the newest
//! [`MAX_RUN_NOTICES`] are posted each keyed by its call, and the rest are
//! one count keyed once. `told` (the last serial told) then moves to the
//! model's last serial. While the operations are not known nothing is told
//! and `told` follows the last serial, so what was untold is dropped.
//!
//! The app's log holds whether a read reads the calls, the counts of what it
//! read, a failed list's name with the refusal's status and code, and a
//! tell's counts with each posted call's id and state;
//! nothing an operation, a follow-up or a call holds, and never a refusal's
//! sentence.

use std::time::{Duration, Instant};

use futures::future::{join4, OptionFuture};
use gpui_kit::component::label::Label;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{
    App, Context, ElementId, IntoElement as _, SharedString, Styled as _, Subscription, Task,
    Window,
};
use helmsmith_protocol::ids::OperationCallId;
use helmsmith_protocol::intent::AgentDefaults;
use helmsmith_protocol::prompt_operation::{
    MonitorFollowUp, OperationCall, OperationCallsQuery, OperationCaps, PromptOperation,
};

use crate::call_vm::{
    automatic_notice, more_runs_text, CallNotice, CallNoticeKind, MAX_RUN_NOTICES, MORE_RUNS_TITLE,
};
use crate::link::operations::OperationCommandsOf;
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::operations::{OperationsAction, OperationsRead};
use crate::shell_state::agents::AgentsOf;
use crate::shell_state::operations::OperationsIn;
use crate::shell_state::plugins::PluginsOf;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::tools_vm::{shown_text, MAX_SHOWN_MESSAGE_CHARS};
use crate::view_models::{command_error_text, DAEMON_SILENT_TEXT};
use crate::views::alerts_watch::{REREAD_GAP, TELL_WINDOW};
use crate::views::answered;

/// How many calls (the newest) a read asks for while the calls are due:
/// every read from a connect until the calls answer.
pub const CALLS_READ: u32 = 200;

/// The id of the text (a `Label`) of the one notice that counts a burst's
/// rest; it keys the notice too.
pub const MORE_RUNS_NOTICE_ID: &str = "operation-call-notice-more";

/// The id of the text (a `Label`) of the automatic run `call`'s notice; it
/// keys the notice too.
pub fn call_notice_id(call: OperationCallId) -> ElementId {
    ElementId::Name(format!("operation-call-notice-{call}").into())
}

/// Keys an automatic run's notice, with the call's id: told again, it replaces its own.
struct CallNoticeKey;
/// Keys the one notice that counts a burst's rest: a later count replaces it.
struct MoreRunsKey;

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
    /// The agent defaults as last read; kept while they are not read.
    defaults: Option<AgentDefaults>,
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
    /// The model's last serial of news told, or dropped untold.
    told: u64,
    /// The one timer that waits out [`TELL_WINDOW`] for the rest of a burst.
    tell_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl OperationsWatch {
    /// Watches `services.connection`, `services.plugins` and the agent
    /// defaults, and reads at once when it is connected.
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let told = services.plugins().read(cx).operations().last_serial();
        let defaults = services.agents().read(cx).agent_defaults().cloned();
        let subscriptions = vec![
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| match event {
                    ConnectionEvent::Connected => this.read_again(cx),
                    ConnectionEvent::Dropped => this.on_connection_dropped(cx),
                },
            ),
            cx.observe(&services.plugins(), |this, _, cx| this.wake(cx)),
            cx.observe(&services.agents(), |this, _, cx| this.defaults_changed(cx)),
        ];
        let mut watch = Self {
            defaults,
            services,
            read: OperationsReadState::Idle,
            caps_failure: None,
            task: None,
            gap: None,
            last_start: None,
            number: 0,
            calls_due: true,
            told,
            tell_timer: None,
            _subscriptions: subscriptions,
        };
        if connected {
            watch.read_again(cx);
        }
        watch
    }

    /// A follow-up's note follows the runtime's agent defaults, and the
    /// daemon publishes nothing when they change: when they go from one
    /// record read to a different one, the follow-ups are marked to be read
    /// again (the operations stay current). Their first read marks nothing,
    /// and while they are not read the last ones read are kept.
    fn defaults_changed(&mut self, cx: &mut Context<Self>) {
        let Some(now) = self.services.agents().read(cx).agent_defaults().cloned() else {
            return;
        };
        let Some(before) = self.defaults.replace(now.clone()) else {
            return;
        };
        if before != now {
            tracing::debug!("the agent defaults changed; the follow-ups are read again");
            ShellDispatcher::dispatch(
                &self.services,
                Action::feature(OperationsAction::FollowUpsStale),
                cx,
            );
        }
    }

    /// Where the last read stands; `Failed` carries the reason as a person reads it.
    pub fn read(&self) -> &OperationsReadState {
        &self.read
    }

    /// Why the caps' last read failed, as a person reads it; `None` once they are read.
    pub fn caps_failure(&self) -> Option<&str> {
        self.caps_failure.as_deref()
    }

    /// Follows the model's news: while the operations are not known, what is
    /// untold is dropped; untold news starts the one timer that tells it in
    /// `window` when [`TELL_WINDOW`] ends.
    pub fn tell_news(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (known, last) = {
            let operations = self.services.plugins().read(cx).operations();
            (operations.known(), operations.last_serial())
        };
        if !known {
            self.told = last;
            return;
        }
        if last > self.told && self.tell_timer.is_none() {
            let timer = cx.background_executor().timer(TELL_WINDOW);
            self.tell_timer = Some(cx.spawn_in(window, async move |this, cx| {
                timer.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.tell_timer = None;
                    this.tell(window, cx);
                });
            }));
        }
    }

    /// Tells everything above the last serial told, in one go: the newest
    /// [`MAX_RUN_NOTICES`] each in its own notification, and the rest in one
    /// count. Tells nothing while the operations are not known.
    fn tell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (posted, total, last) = {
            let operations = self.services.plugins().read(cx).operations();
            let last = operations.last_serial();
            if !operations.known() {
                self.told = last;
                return;
            }
            let held: Vec<_> = operations
                .news()
                .iter()
                .filter(|news| news.serial > self.told)
                .collect();
            let posted: Vec<(OperationCallId, CallNotice)> = held
                [held.len().saturating_sub(MAX_RUN_NOTICES)..]
                .iter()
                .filter_map(|news| automatic_notice(&news.call).map(|said| (news.call.id, said)))
                .collect();
            (posted, last - self.told.min(last), last)
        };
        self.told = last;
        if total == 0 {
            return;
        }
        // The ids and states of the ones posted, and the counts: all the log may say.
        tracing::debug!(total, posted = posted.len(), "automatic runs told");
        for (call, said) in &posted {
            tracing::debug!(call = %call, state = %logged_state(said.kind), "an automatic run told");
        }
        let rest = total.saturating_sub(u64::try_from(posted.len()).unwrap_or(u64::MAX));
        for (call, said) in posted {
            let kind = match said.kind {
                CallNoticeKind::Started => NotificationType::Success,
                CallNoticeKind::NotRun => NotificationType::Warning,
                CallNoticeKind::Failed => NotificationType::Error,
            };
            let id = call_notice_id(call);
            push(
                Notification::new().id1::<CallNoticeKey>(id.clone()),
                kind,
                said.title,
                said.text,
                id,
                window,
                cx,
            );
        }
        if rest > 0 {
            let id = ElementId::Name(MORE_RUNS_NOTICE_ID.into());
            push(
                Notification::new().id1::<MoreRunsKey>(id.clone()),
                NotificationType::Info,
                MORE_RUNS_TITLE.to_owned(),
                more_runs_text(rest),
                id,
                window,
                cx,
            );
        }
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
        ShellDispatcher::dispatch(
            &self.services,
            Action::feature(OperationsAction::ReadStarted(number)),
            cx,
        );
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
        if !self
            .services
            .plugins()
            .read(cx)
            .operations()
            .reread_wanted()
        {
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
        ShellDispatcher::dispatch(&self.services, Action::feature(OperationsAction::Stale), cx);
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
        ShellDispatcher::dispatch(
            &self.services,
            Action::feature(OperationsAction::Read(read)),
            cx,
        );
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

/// The call's state as the daemon names it, for the log.
fn logged_state(kind: CallNoticeKind) -> &'static str {
    match kind {
        CallNoticeKind::Started => "started",
        CallNoticeKind::NotRun => "not_run",
        CallNoticeKind::Failed => "failed",
    }
}

/// Pushes `notification` into `window` as `kind`, with `title` and `text`,
/// the text a `Label` with the id `label_id`.
fn push(
    notification: Notification,
    kind: NotificationType,
    title: String,
    text: String,
    label_id: ElementId,
    window: &mut Window,
    cx: &mut App,
) {
    let text: SharedString = text.into();
    window.push_notification(
        notification
            .with_type(kind)
            .title(SharedString::from(title))
            .content(move |_, _, cx| {
                Label::new(text.clone())
                    .id(label_id.clone())
                    .text_sm()
                    .text_color(cx.theme().popover_foreground)
                    .into_any_element()
            }),
        cx,
    );
}
