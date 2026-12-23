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
//! Runs-seen: when the Routines view opens, and again when it is left, the
//! watch sends `routine_runs_seen` with the `read_at` of the newest list
//! read held (the daemon's clock when it read), once per read. When the view
//! opens before any list is held, the first read that lands while it is
//! open sends it. Nothing else does: runs-seen itself publishes
//! `routines_changed`, whose read must not send it again.
//!
//! Notices: the model's news (live run updates only) is told through the
//! notifier, by the badge's rule (`notice_of`). The first news waits
//! [`TELL_WINDOW`] for the rest of its burst; then the newest
//! [`MAX_RUN_NOTICES`] are posted, each tagged by its run, and the rest are
//! one count. While the routines are not known, news is dropped untold.
//!
//! The app's log holds the read's number and the routines' count, a
//! failure's status and code, and a tell's counts with each posted run's id
//! and state: never a routine's text, a daemon's sentence or a notice's.

use std::rc::Rc;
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
use crate::views::routines_view::ROUTINES_VIEW;
use helmsmith_desktop::notifier::{NoNotifier, Notifier, OsNotice};
use helmsmith_desktop::view_models::{command_error_text, DAEMON_SILENT_TEXT};
use helmsmith_routines_model::notice_vm::{more_notice, notice_of, NoticeVm, MAX_RUN_NOTICES};

/// The routines' watch, as the shell registers it.
pub const ROUTINES_WATCH: WatchId = WatchId("routines");

/// The least time between the starts of two reads: a burst of
/// `routines_changed` is read once.
pub const REREAD_GAP: Duration = Duration::from_secs(2);

/// How long the first news waits for the rest of its burst (as the
/// operations' and alerts' watches wait).
pub const TELL_WINDOW: Duration = Duration::from_millis(250);

/// Reads the shell's routines; made by the shell.
pub struct RoutinesWatch {
    services: ShellServices,
    task: Option<Task<()>>,
    /// The one timer that waits out [`REREAD_GAP`].
    gap: Option<Task<()>>,
    last_start: Option<Instant>,
    /// The number of the last read begun; the first is 1.
    number: u64,
    /// The Routines view is open.
    view_open: bool,
    /// Runs-seen waits to be sent: the view opened or was left.
    seen_due: bool,
    notifier: Rc<dyn Notifier>,
    /// The one timer that waits out [`TELL_WINDOW`].
    tell_timer: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl RoutinesWatch {
    /// Watches `services.connection` and the routines' state, and reads at
    /// once when it is connected.
    pub fn new(
        services: ShellServices,
        notifier: Option<Rc<dyn Notifier>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let connected = services.connection.read(cx).connection() == Connection::Connected;
        let subscriptions = vec![
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| match event {
                    ConnectionEvent::Connected => this.read_again(cx),
                    ConnectionEvent::Dropped => this.on_connection_dropped(cx),
                },
            ),
            cx.observe(&services.routines(), |this, _, cx| {
                this.wake(cx);
                this.send_seen(cx);
                this.watch_news(cx);
            }),
            cx.observe(&services.chrome, |this, _, cx| this.view_followed(cx)),
        ];
        let mut watch = Self {
            services,
            task: None,
            gap: None,
            last_start: None,
            number: 0,
            view_open: false,
            seen_due: false,
            notifier: notifier.unwrap_or_else(|| Rc::new(NoNotifier)),
            tell_timer: None,
            _subscriptions: subscriptions,
        };
        if connected {
            watch.read_again(cx);
        }
        watch
    }

    /// The view opened or was left: runs-seen is due.
    fn view_followed(&mut self, cx: &mut Context<Self>) {
        let open = self.services.chrome.read(cx).full_view() == Some(ROUTINES_VIEW);
        if open == self.view_open {
            return;
        }
        self.view_open = open;
        self.seen_due = true;
        self.send_seen(cx);
    }

    /// Sends runs-seen when it is due and a read's `read_at` was not sent
    /// yet; while the view is open with no list held, it waits for the first.
    fn send_seen(&mut self, cx: &mut Context<Self>) {
        if !self.seen_due {
            return;
        }
        let (until, held) = {
            let model = self.services.routines().read(cx).model();
            (model.seen_to_send(), model.read_at().is_some())
        };
        let Some(until) = until else {
            if held || !self.view_open {
                self.seen_due = false;
            }
            return;
        };
        let command = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            conn.routine_commands()
                .map(|commands| commands.routine_runs_seen(until))
        };
        let Some(command) = command else {
            return;
        };
        self.seen_due = false;
        tracing::debug!("runs seen sent");
        cx.spawn(async move |this, cx| match command.await {
            Ok(()) => {
                let _ = this.update(cx, |this, cx| {
                    ShellDispatcher::dispatch(
                        &this.services,
                        Action::feature(RoutinesAction::SeenSent(until)),
                        cx,
                    );
                });
            }
            Err(error) => tracing::warn!(error = %error.logged(), "runs seen refused"),
        })
        .detach();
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

    /// Follows the model's news: while the routines are not known it is
    /// dropped untold; news starts the one timer that tells it.
    fn watch_news(&mut self, cx: &mut Context<Self>) {
        let (known, news) = {
            let model = self.services.routines().read(cx).model();
            (model.routines().is_some(), model.has_news())
        };
        if !news {
            return;
        }
        if !known {
            let dropped = self
                .services
                .routines()
                .update(cx, |state, _| state.take_news());
            tracing::debug!(
                dropped = dropped.len(),
                "run news dropped: the routines are not known"
            );
            return;
        }
        if self.tell_timer.is_none() {
            let timer = cx.background_executor().timer(TELL_WINDOW);
            self.tell_timer = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.tell_timer = None;
                    this.tell(cx);
                });
            }));
        }
    }

    /// Tells the news held: the newest [`MAX_RUN_NOTICES`] that say
    /// something, each in its own notice, and the rest in one count.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let known = self
            .services
            .routines()
            .read(cx)
            .model()
            .routines()
            .is_some();
        let news = self
            .services
            .routines()
            .update(cx, |state, _| state.take_news());
        if !known {
            return;
        }
        // Each run once, at its newest state: a run that changed twice in the
        // burst is one notice, and the count counts runs.
        let mut newest: Vec<helmsmith_protocol::routine::RoutineRun> = Vec::new();
        for run in news {
            newest.retain(|held| held.id != run.id);
            newest.push(run);
        }
        let told: Vec<_> = newest
            .iter()
            .filter_map(|run| notice_of(run).map(|notice| (run.id, run.state, notice)))
            .collect();
        if told.is_empty() {
            return;
        }
        let rest = told.len().saturating_sub(MAX_RUN_NOTICES);
        // The ids and states of the ones posted, and the counts: all the log may say.
        tracing::debug!(total = told.len(), rest, "routine runs told");
        for (run, state, notice) in told.into_iter().skip(rest) {
            tracing::debug!(run = %run, state = ?state, "a routine run told");
            self.post(notice, cx);
        }
        if rest > 0 {
            self.post(more_notice(rest), cx);
        }
    }

    fn post(&self, notice: NoticeVm, cx: &mut Context<Self>) {
        self.notifier.notify(
            OsNotice {
                tag: notice.tag,
                title: notice.title,
                body: notice.body,
            },
            cx,
        );
    }
}
