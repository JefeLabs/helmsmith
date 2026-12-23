//! The watch that reads the routines of the daemon the shell is connected
//! to, for the shell's model.
//!
//! When the connection becomes `Connected` (and when the watch is made while
//! it already is), the watch reads the routines, given up after the command
//! timeout. It numbers its reads from 1: a read begins with
//! `RoutinesAction::ReadStarted` and ends with one `RoutinesAction::Read` of
//! the same number, carrying the routines, or `None` and why not.
//!
//! The model asks to be read again after `routines_changed`. The watch then
//! reads once more, but only while connected, never while a read is out,
//! and no sooner than [`REREAD_GAP`] after the last read began, so a burst
//! of events is read once; an event that arrives while a read is out leaves
//! the mark set, so exactly one more read follows it.
//!
//! When the connection drops, the read in flight is given up and the model
//! is marked `Stale`. A reconnect replays no event: the connect's read
//! catches the list up. While disconnected the watch reads nothing.
//!
//! The app's log holds the read's number and the routines' count, and a
//! failure's status and code: never a routine's text nor a daemon's
//! sentence.

use std::time::{Duration, Instant};

use gpui_kit::{Context, Subscription, Task};
use helmsmith_protocol::routine::Routines;

use crate::link::routines::RoutineCommandsOf;
use crate::link::LinkError;
use crate::model::{Action, Connection};
use crate::registry::WatchId;
use crate::routines::{RoutinesAction, RoutinesRead};
use crate::shell_state::routines::RoutinesOf;
use crate::shell_state::{ConnectionEvent, ShellDispatcher, ShellServices};
use crate::views::answered;
use helmsmith_desktop::view_models::{command_error_text, DAEMON_SILENT_TEXT};

/// The routines' watch, as the shell registers it.
pub const ROUTINES_WATCH: WatchId = WatchId("routines");

/// The least time between the starts of two reads: a burst of
/// `routines_changed` is read once.
pub const REREAD_GAP: Duration = Duration::from_secs(2);

/// Reads the shell's routines; made by the shell.
pub struct RoutinesWatch {
    services: ShellServices,
    task: Option<Task<()>>,
    /// The one timer that waits out [`REREAD_GAP`].
    gap: Option<Task<()>>,
    last_start: Option<Instant>,
    /// The number of the last read begun; the first is 1.
    number: u64,
    _subscriptions: Vec<Subscription>,
}

impl RoutinesWatch {
    /// Watches `services.connection` and the routines' state, and reads at
    /// once when it is connected.
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let subscriptions = vec![
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| match event {
                    ConnectionEvent::Connected => this.read_again(cx),
                    ConnectionEvent::Dropped => this.on_connection_dropped(cx),
                },
            ),
            cx.observe(&services.routines(), |this, _, cx| this.wake(cx)),
        ];
        let mut watch = Self {
            services,
            task: None,
            gap: None,
            last_start: None,
            number: 0,
            _subscriptions: subscriptions,
        };
        if connected {
            watch.read_again(cx);
        }
        watch
    }

    /// Whether a read is out.
    pub fn reading(&self) -> bool {
        self.task.is_some()
    }

    /// Reads now (`Try again`): nothing while a read is out, not connected,
    /// or with no commands.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() {
            return;
        }
        let (read, timeout) = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            let Some(commands) = conn.routine_commands() else {
                return;
            };
            (commands.routines(), conn.command_timeout())
        };
        let executor = cx.background_executor().clone();
        let read = answered(read, executor.timer(timeout));
        self.gap = None;
        self.last_start = Some(executor.now());
        self.number += 1;
        let number = self.number;
        ShellDispatcher::dispatch(
            &self.services,
            Action::feature(RoutinesAction::ReadStarted(number)),
            cx,
        );
        tracing::debug!(number, "reading the routines");
        self.task = Some(cx.spawn(async move |this, cx| {
            let answer = read.await;
            let _ = this.update(cx, |this, cx| this.answered(number, answer, cx));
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
        if !self.services.routines().read(cx).model().reread_wanted() {
            return;
        }
        let ready = {
            let conn = self.services.connection.read(cx);
            conn.connection() == Connection::Connected && conn.routine_commands().is_some()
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

    /// Gives the read up when the connection drops; the next connect reads
    /// again.
    fn on_connection_dropped(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.gap = None;
        ShellDispatcher::dispatch(&self.services, Action::feature(RoutinesAction::Stale), cx);
        cx.notify();
    }

    /// Read `number` is over: the model gets its answer, then the watch
    /// reads again if an event asked for it meanwhile.
    fn answered(
        &mut self,
        number: u64,
        answer: Option<Result<Routines, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        let read = match answer {
            Some(Ok(routines)) => {
                tracing::debug!(number, routines = routines.routines.len(), "routines read");
                RoutinesRead {
                    number,
                    routines: Some(routines),
                    failure: None,
                }
            }
            Some(Err(error)) => {
                tracing::warn!(number, error = %error.logged(), "cannot read the routines");
                RoutinesRead {
                    number,
                    routines: None,
                    failure: Some(command_error_text(&error)),
                }
            }
            None => {
                tracing::warn!(
                    number,
                    error = "no answer in time",
                    "cannot read the routines"
                );
                RoutinesRead {
                    number,
                    routines: None,
                    failure: Some(DAEMON_SILENT_TEXT.to_owned()),
                }
            }
        };
        ShellDispatcher::dispatch(
            &self.services,
            Action::feature(RoutinesAction::Read(read)),
            cx,
        );
        cx.notify();
        self.wake(cx);
    }
}
