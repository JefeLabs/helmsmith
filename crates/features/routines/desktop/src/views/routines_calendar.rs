//! The Routines view's calendar: the switch's Calendar side. It reads the
//! shown range of the shown runtime's routines itself, numbered, so only
//! the newest range's answer is drawn.
//!
//! It reads only while it shows (the Routines view open, in Calendar) and
//! the link is up, when the model wants a read: one timer waits for the
//! earliest time it wants. A routines reload or a run update shown in the
//! grid, a reconnect, and the minute while the grid holds now ask for a
//! read; a range change reads at once, and the read out for the old range
//! is dropped.
//!
//! The log holds a read's number, its days and its counts: never a label,
//! a reason or a daemon's sentence.

use std::time::{Duration, Instant};

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, TestSupportExt as _, Window,
};
use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::routine::ScheduleSpan;
use helmsmith_routines_model::calendar::{
    day_starts, CalendarAnswer, CalendarModel, WEEK_STARTS_FALLBACK,
};
use helmsmith_routines_model::calendar_vm::{
    week_title, CALENDAR_FAILED_TEXT, CALENDAR_READING_TEXT, NEXT_WEEK_LABEL, PREVIOUS_WEEK_LABEL,
    TODAY_LABEL,
};
use helmsmith_routines_model::list_vm::TRY_AGAIN_LABEL;

use crate::link::routines::RoutineCommandsOf;
use crate::link::{CommandSource as _, LinkError};
use crate::model::Connection;
use crate::shell_state::routines::RoutinesOf;
use crate::shell_state::{ConnectionEvent, ShellServices};
use crate::views::answered;
use crate::views::routines_view::ROUTINES_VIEW;
use helmsmith_desktop::view_models::{command_error_text, DAEMON_SILENT_TEXT};

/// Key context of the calendar's grid.
pub const CALENDAR_CONTEXT: &str = "RoutinesCalendar";
/// The now line moves, and this week is read again, this often.
pub const NOW_TICK: Duration = Duration::from_secs(60);
/// Element ids of the calendar's parts.
pub const CALENDAR_ID: &str = "routines-calendar";
pub const GRID_ID: &str = "calendar-grid";
pub const TITLE_ID: &str = "calendar-title";
pub const PREVIOUS_ID: &str = "calendar-previous";
pub const TODAY_ID: &str = "calendar-today";
pub const NEXT_ID: &str = "calendar-next";
pub const STATUS_ID: &str = "calendar-status";
pub const TRY_AGAIN_ID: &str = "calendar-try-again";

/// What the calendar asks of the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarEvent {
    OpenRoutine(RoutineId),
}

/// The calendar.
pub struct RoutinesCalendar {
    services: ShellServices,
    body: FocusHandle,
    previous_focus: FocusHandle,
    today_focus: FocusHandle,
    next_focus: FocusHandle,
    model: CalendarModel,
    /// The reads' monotonic zero.
    epoch: Instant,
    /// The view shows Calendar (the view itself may be closed).
    in_calendar: bool,
    /// The read out.
    read: Option<Task<()>>,
    /// The one timer that waits for the next read wanted.
    wait: Option<Task<()>>,
    /// The minute's timer, while the calendar shows.
    tick: Option<Task<()>>,
    /// The routines' changes seen.
    changes_seen: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CalendarEvent> for RoutinesCalendar {}

impl RoutinesCalendar {
    /// `body` is the view's own focus, which the Routines button gives the
    /// keyboard.
    pub fn new(services: ShellServices, body: FocusHandle, cx: &mut Context<Self>) -> Self {
        let first = {
            let connection = services.connection.read(cx);
            connection
                .given()
                .get::<std::rc::Rc<dyn crate::app_zone::AppZone>>()
                .and_then(|zone| zone.first_weekday())
                .unwrap_or(WEEK_STARTS_FALLBACK)
        };
        let today = services.connection.read(cx).now().date_naive();
        let changes_seen = services.routines().read(cx).model().changes();
        let subscriptions = vec![
            cx.observe(&services.chrome, |this, _, cx| this.follow(cx)),
            cx.observe(&services.routines(), |this, _, cx| {
                this.routines_changed(cx)
            }),
            cx.observe(&services.connection, |this, _, cx| this.follow(cx)),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    if matches!(event, ConnectionEvent::Connected) {
                        this.mark_stale(cx);
                    }
                },
            ),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
        ];
        let epoch = cx.background_executor().now();
        Self {
            services,
            body,
            previous_focus: cx.focus_handle(),
            today_focus: cx.focus_handle(),
            next_focus: cx.focus_handle(),
            model: CalendarModel::new(today, first),
            epoch,
            in_calendar: false,
            read: None,
            wait: None,
            tick: None,
            changes_seen,
            _subscriptions: subscriptions,
        }
    }

    /// The calendar's model: its range, selection and reads.
    pub fn model(&self) -> &CalendarModel {
        &self.model
    }

    /// The view shows Calendar, or List.
    pub fn set_in_calendar(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.in_calendar = shown;
        self.follow(cx);
    }

    /// Whether the calendar shows: the Routines view open, in Calendar.
    fn shown(&self, cx: &App) -> bool {
        self.in_calendar && self.services.chrome.read(cx).full_view() == Some(ROUTINES_VIEW)
    }

    fn connected(&self, cx: &App) -> bool {
        self.services.connection.read(cx).connection() == Connection::Connected
    }

    /// The shell's monotonic time, from the calendar's zero.
    fn at(&self, cx: &App) -> Duration {
        cx.background_executor()
            .now()
            .saturating_duration_since(self.epoch)
    }

    /// Shown or connected changed: the minute's timer and the reads follow.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown(cx);
        if shown && self.tick.is_none() {
            self.start_tick(cx);
        } else if !shown {
            self.tick = None;
        }
        self.arm(cx);
    }

    fn start_tick(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(NOW_TICK);
        self.tick = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.tick = None;
                if this.holds_now(cx) {
                    this.mark_stale(cx);
                }
                cx.notify();
                this.follow(cx);
            });
        }));
    }

    /// Whether the grid shown holds today.
    fn holds_now(&self, cx: &App) -> bool {
        let today = self.services.connection.read(cx).now().date_naive();
        let (first, days) = self.model.shown();
        today >= first && (today - first).num_days() < i64::from(days)
    }

    /// The grid's first and last start, in this computer's zone.
    fn range(&self, cx: &App) -> Vec<chrono::DateTime<chrono::Utc>> {
        let (first, days) = self.model.shown();
        let zone = self.services.connection.read(cx).zone();
        day_starts(first, days, &*zone)
    }

    /// A routines reload, or a run update shown in the grid, asks for a
    /// read.
    fn routines_changed(&mut self, cx: &mut Context<Self>) {
        let starts = self.range(cx);
        let (changed, changes) = {
            let model = self.services.routines().read(cx).model();
            let changed = match (starts.first(), starts.last()) {
                (Some(from), Some(to)) => model.changed_in(self.changes_seen, *from, *to),
                _ => false,
            };
            (changed, model.changes())
        };
        self.changes_seen = changes;
        if changed {
            self.mark_stale(cx);
        }
    }

    fn mark_stale(&mut self, cx: &mut Context<Self>) {
        let at = self.at(cx);
        self.model.mark_stale(at);
        self.arm(cx);
    }

    /// Sets the one timer to the next read wanted, or reads now.
    fn arm(&mut self, cx: &mut Context<Self>) {
        self.wait = None;
        if !self.shown(cx) || !self.connected(cx) {
            return;
        }
        let Some(wanted) = self.model.next_read_at() else {
            return;
        };
        let wait = wanted.saturating_sub(self.at(cx));
        if wait.is_zero() {
            self.read_now(cx);
            return;
        }
        let timer = cx.background_executor().timer(wait);
        self.wait = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| this.arm(cx));
        }));
    }

    /// Reads the grid shown.
    fn read_now(&mut self, cx: &mut Context<Self>) {
        let starts = self.range(cx);
        let (command, timeout) = {
            let connection = self.services.connection.read(cx);
            (
                connection
                    .routine_commands()
                    .map(|commands| commands.schedule_span(starts.clone())),
                connection.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        let at = self.at(cx);
        let number = self.model.begin_read(at);
        tracing::debug!(
            number,
            days = starts.len().saturating_sub(1),
            "reading the calendar"
        );
        let timer = cx.background_executor().timer(timeout);
        self.read = Some(cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| this.answered(number, answer, cx));
        }));
        cx.notify();
    }

    fn answered(
        &mut self,
        number: u64,
        answer: Option<Result<ScheduleSpan, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        self.read = None;
        let answer = kept_answer(number, answer);
        let at = self.at(cx);
        if !self.model.take_answer(number, answer, at) {
            tracing::debug!(number, "an older calendar read's answer is dropped");
        }
        cx.notify();
        self.arm(cx);
    }

    /// A range change: the read out for the old one is dropped, with its
    /// future.
    fn changed_range(&mut self, changed: bool, cx: &mut Context<Self>) {
        if !changed {
            return;
        }
        self.read = None;
        cx.notify();
        self.arm(cx);
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let changed = self.model.step(forward);
        self.changed_range(changed, cx);
    }

    fn go_today(&mut self, cx: &mut Context<Self>) {
        let today = self.services.connection.read(cx).now().date_naive();
        let changed = self.model.go_today(today);
        self.changed_range(changed, cx);
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        self.model.try_again();
        cx.notify();
        self.arm(cx);
    }

    fn paint(&self, cx: &App) -> crate::views::routines_paint::RoutinesPaint {
        crate::views::routines_paint::RoutinesPaint::of(&self.services, cx)
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (first, _) = self.model.shown();
        let title = week_title(first);
        let weak = cx.entity().downgrade();
        let button = |id: &'static str, label: &'static str, focus: &FocusHandle, forward| {
            let weak = weak.clone();
            Button::new(id)
                .small()
                .label(label)
                .track_focus(focus)
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| match forward {
                        Some(forward) => this.step(forward, cx),
                        None => this.go_today(cx),
                    });
                })
        };
        h_flex()
            .w_full()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .child(
                div()
                    .id(TITLE_ID)
                    .test_support()
                    .flex_1()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .child(Label::new(title)),
            )
            .child(button(
                PREVIOUS_ID,
                PREVIOUS_WEEK_LABEL,
                &self.previous_focus,
                Some(false),
            ))
            .child(button(TODAY_ID, TODAY_LABEL, &self.today_focus, None))
            .child(button(
                NEXT_ID,
                NEXT_WEEK_LABEL,
                &self.next_focus,
                Some(true),
            ))
    }

    /// The status line, while nothing is drawn or the last read failed.
    fn status(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let (text, retry) = match (self.model.failure(), self.model.answer()) {
            (Some(_), _) => (CALENDAR_FAILED_TEXT, true),
            (None, None) => (CALENDAR_READING_TEXT, false),
            (None, Some(_)) => return None,
        };
        let weak = cx.entity().downgrade();
        Some(
            v_flex()
                .id(STATUS_ID)
                .test_support()
                .p_4()
                .gap_2()
                .aria_label(text)
                .child(Label::new(text).text_color(self.paint(cx).muted_foreground))
                .when(retry, |this| {
                    this.child(
                        Button::new(TRY_AGAIN_ID)
                            .small()
                            .label(TRY_AGAIN_LABEL)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| this.try_again(cx));
                            }),
                    )
                })
                .into_any_element(),
        )
    }
}

/// A read's answer as the model keeps it, logged by its number and counts:
/// never a label, a reason or a daemon's sentence.
fn kept_answer(
    number: u64,
    answer: Option<Result<ScheduleSpan, LinkError>>,
) -> Result<CalendarAnswer, String> {
    match answer {
        Some(Ok(span)) => {
            log_span(number, &span);
            Ok(CalendarAnswer::Week(span))
        }
        Some(Err(error)) => {
            tracing::warn!(number, error = %error.logged(), "cannot read the calendar");
            Err(command_error_text(&error))
        }
        None => {
            tracing::warn!(
                number,
                error = "no answer in time",
                "cannot read the calendar"
            );
            Err(DAEMON_SILENT_TEXT.to_owned())
        }
    }
}

fn log_span(number: u64, span: &ScheduleSpan) {
    let due: usize = span.due.iter().map(|due| due.at.len()).sum();
    tracing::debug!(
        number,
        days = span.days.len(),
        due,
        runs = span.runs.len(),
        missed = span.missed.len(),
        cut = span.cut.is_some(),
        "the calendar read"
    );
}

impl Render for RoutinesCalendar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status(cx);
        v_flex()
            .id(CALENDAR_ID)
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.toolbar(cx))
            .child(
                v_flex()
                    .id(GRID_ID)
                    .test_support()
                    .role(Role::Grid)
                    .key_context(CALENDAR_CONTEXT)
                    .track_focus(&self.body)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(status),
            )
    }
}
