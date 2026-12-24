//! The Routines view's calendar: the switch's Calendar side. It reads the
//! shown range of the shown runtime's routines itself, numbered, so only
//! the newest range's answer is drawn.
//!
//! It reads only while it shows (the Routines view open on its cards, with
//! the switch on Calendar) and the link is up, when the model wants a read:
//! one timer waits for the earliest time it wants. A routines reload or a
//! run update shown in the grid, a reconnect, and the minute while the grid
//! holds now ask for a read; a range change reads at once, and the read out
//! for the old range is dropped.
//!
//! The week is built once per answer, routines change, minute, connection
//! and first weekday, and drawn by [`crate::views::calendar_week`].
//!
//! The keyboard, on the grid: Left and Right move the selected day (past the
//! week's edge, the week moves); Up and Down move through the selected
//! day's blocks, or an open list's rows; Enter opens a block's routine, or a
//! band's or More's list; Escape closes an open list and does nothing else.
//!
//! The log holds a read's number, its days and its counts: never a label,
//! a reason or a daemon's sentence.

use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{NaiveDate, Weekday};
use futures::FutureExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, App, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    KeyBinding, ParentElement as _, Render, Role, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, TestSupportExt as _, Window,
};
use helmsmith_protocol::ids::RoutineId;
use helmsmith_protocol::routine::{ScheduleDays, ScheduleSpan};
use helmsmith_routines_model::calendar::{
    day_starts, CalendarAnswer, CalendarMode, CalendarModel, WEEK_STARTS_FALLBACK,
};
use helmsmith_routines_model::calendar_month_vm::{month_title, month_vm, MonthVm};
use helmsmith_routines_model::calendar_vm::{
    week_title, CALENDAR_FAILED_TEXT, CALENDAR_READING_TEXT, MONTH_LABEL, NEXT_MONTH_LABEL,
    NEXT_WEEK_LABEL, PREVIOUS_MONTH_LABEL, PREVIOUS_WEEK_LABEL, TODAY_LABEL, WEEK_LABEL,
};
use helmsmith_routines_model::calendar_vm::{
    week_vm, BlockKind, CalendarInput, WeekVm, HOUR_HEIGHT,
};
use helmsmith_routines_model::list_vm::TRY_AGAIN_LABEL;

use crate::link::routines::RoutineCommandsOf;
use crate::link::{CommandSource as _, LinkError};
use crate::model::Connection;
use crate::shell_state::routines::RoutinesOf;
use crate::shell_state::{ConnectionEvent, FullViewAt, ShellServices};
use crate::views::answered;
use crate::views::calendar_legend::legend;
use crate::views::calendar_month::{month as month_grid, CellClick, MONTH_ID, WEEK_ID};
use crate::views::calendar_week::{body, headings, minute_px, WeekActions, WeekPaint, WeekState};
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
/// Where and why the answer is cut.
pub const CUT_ID: &str = "calendar-cut";
/// What stands in the grid's place when nothing is in it.
pub const EMPTY_ID: &str = "calendar-empty";

gpui_kit::actions!(
    helmsmith_routines,
    [
        /// The day before the selected one.
        CalendarLeft,
        /// The day after the selected one.
        CalendarRight,
        /// The block, or the list's row, above.
        CalendarUp,
        /// The block, or the list's row, below.
        CalendarDown,
        /// Opens the selected block's routine, or its list.
        CalendarOpen,
        /// Closes an open list.
        CalendarClose,
    ]
);

/// The grid's keys.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", CalendarLeft, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("right", CalendarRight, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("up", CalendarUp, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("down", CalendarDown, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("enter", CalendarOpen, Some(CALENDAR_CONTEXT)),
        KeyBinding::new("escape", CalendarClose, Some(CALENDAR_CONTEXT)),
    ]);
}

/// The toolbar's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Week,
    Month,
    Previous,
    Today,
    Next,
}

/// What the week was built from: a new one is built when any changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WeekKey {
    answer: u64,
    routines: u64,
    minute: i64,
    connected: bool,
    first: Weekday,
}

/// What the calendar asks of the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarEvent {
    OpenRoutine(RoutineId),
}

/// The calendar.
pub struct RoutinesCalendar {
    services: ShellServices,
    body: FocusHandle,
    week_focus: FocusHandle,
    month_focus: FocusHandle,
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
    /// The week built last, and what it was built from.
    week: Option<(WeekKey, Rc<WeekVm>)>,
    week_builds: u64,
    /// The band's or More's key whose list is open, and its selected row.
    list_open: Option<String>,
    list_row: usize,
    scroll: ScrollHandle,
    /// The week whose grid was scrolled to the now line, or to 8:00 AM.
    scrolled_for: Option<NaiveDate>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<CalendarEvent> for RoutinesCalendar {}

impl RoutinesCalendar {
    /// `body` is the calendar's own focus, which its grid tracks: the frame
    /// gives it the keyboard where it would give the cards'.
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
            week_focus: cx.focus_handle(),
            month_focus: cx.focus_handle(),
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
            week: None,
            week_builds: 0,
            list_open: None,
            list_row: 0,
            scroll: ScrollHandle::new(),
            scrolled_for: None,
            _subscriptions: subscriptions,
        }
    }

    /// The band's or More's key whose list is open.
    pub fn list_open(&self) -> Option<&str> {
        self.list_open.as_deref()
    }

    /// How many times the week was built.
    #[doc(hidden)]
    pub fn week_builds(&self) -> u64 {
        self.week_builds
    }

    /// The calendar's model: its range, selection and reads.
    pub fn model(&self) -> &CalendarModel {
        &self.model
    }

    /// The switch is on Calendar, or on Cards.
    pub fn set_in_calendar(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.in_calendar = shown;
        self.follow(cx);
    }

    /// Whether the calendar shows: the Routines view open on its cards
    /// (not a routine's page), with the switch on Calendar.
    fn shown(&self, cx: &App) -> bool {
        let chrome = self.services.chrome.read(cx);
        self.in_calendar
            && chrome.full_view() == Some(ROUTINES_VIEW)
            && chrome.full_view_at() == FullViewAt::Cards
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
        let month = self.model.mode() == CalendarMode::Month;
        let (command, timeout) = {
            let connection = self.services.connection.read(cx);
            (
                connection.routine_commands().map(|commands| {
                    if month {
                        let days = commands.schedule_days(starts.clone());
                        async move { days.await.map(CalendarAnswer::Month) }.boxed_local()
                    } else {
                        let span = commands.schedule_span(starts.clone());
                        async move { span.await.map(CalendarAnswer::Week) }.boxed_local()
                    }
                }),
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
        answer: Option<Result<CalendarAnswer, LinkError>>,
        cx: &mut Context<Self>,
    ) {
        self.read = None;
        let answer = kept_answer(number, answer);
        let at = self.at(cx);
        if self.model.take_answer(number, answer, at) {
            self.list_open = None;
        } else {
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
        self.list_open = None;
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
        let in_month = self.model.mode() == CalendarMode::Month;
        let title = if in_month {
            let (year, month) = self.model.month();
            month_title(year, month)
        } else {
            week_title(self.model.shown().0)
        };
        let (previous, next) = if in_month {
            (PREVIOUS_MONTH_LABEL, NEXT_MONTH_LABEL)
        } else {
            (PREVIOUS_WEEK_LABEL, NEXT_WEEK_LABEL)
        };
        let weak = cx.entity().downgrade();
        let button = |id: &'static str, label: &'static str, focus: &FocusHandle, press: Press| {
            let weak = weak.clone();
            Button::new(id)
                .small()
                .label(label)
                .track_focus(focus)
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.press(press, cx));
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
            .child(button(WEEK_ID, WEEK_LABEL, &self.week_focus, Press::Week).selected(!in_month))
            .child(
                button(MONTH_ID, MONTH_LABEL, &self.month_focus, Press::Month).selected(in_month),
            )
            .child(button(
                PREVIOUS_ID,
                previous,
                &self.previous_focus,
                Press::Previous,
            ))
            .child(button(
                TODAY_ID,
                TODAY_LABEL,
                &self.today_focus,
                Press::Today,
            ))
            .child(button(NEXT_ID, next, &self.next_focus, Press::Next))
    }

    /// A toolbar button.
    fn press(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Week | Press::Month => {
                let mode = if press == Press::Week {
                    CalendarMode::Week
                } else {
                    CalendarMode::Month
                };
                let changed = self.model.set_mode(mode);
                self.changed_range(changed, cx);
            }
            Press::Previous => self.step(false, cx),
            Press::Next => self.step(true, cx),
            Press::Today => self.go_today(cx),
        }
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

/// A line of the calendar's own words, named by them.
fn said(id: &'static str, text: String, color: gpui_kit::Hsla) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .px_4()
        .py_1()
        .text_sm()
        .text_color(color)
        .aria_label(text.clone())
        .child(Label::new(text))
}

/// A read's answer as the model keeps it, logged by its number and counts:
/// never a label, a reason or a daemon's sentence.
fn kept_answer(
    number: u64,
    answer: Option<Result<CalendarAnswer, LinkError>>,
) -> Result<CalendarAnswer, String> {
    match answer {
        Some(Ok(answer)) => {
            match &answer {
                CalendarAnswer::Week(span) => log_span(number, span),
                CalendarAnswer::Month(days) => log_days(number, days),
            }
            Ok(answer)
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

fn log_days(number: u64, days: &ScheduleDays) {
    let counted: u32 = days
        .days
        .iter()
        .fold(0, |sum, day| sum.saturating_add(day.counts.total()));
    tracing::debug!(
        number,
        days = days.days.len(),
        counted,
        cut = days.cut.is_some(),
        "the calendar's month read"
    );
}

impl Render for RoutinesCalendar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status(cx);
        let week = self.week(cx);
        if let Some(week) = &week {
            self.scroll_first_show(week);
        }
        let month = self.month_vm(cx);
        let paint = WeekPaint::of(&self.services, cx);
        let (cut, empty) = match (&week, &month) {
            (Some(week), _) => (week.cut.clone(), week.empty),
            (None, Some(month)) => (month.cut.clone(), month.empty),
            (None, None) => (None, None),
        };
        let grid = match (&week, &month) {
            (Some(week), _) => {
                let state = WeekState {
                    selected_day: self.model.selected_day(),
                    selected_block: self.model.selected_block(),
                    list_open: self.list_open.as_deref(),
                    list_row: self.list_row,
                    greyed: !self.connected(cx),
                };
                Some(body(week, &state, &paint, &self.week_actions(cx)).into_any_element())
            }
            (None, Some(vm)) => Some(
                month_grid(vm, self.model.selected_day(), &paint, &self.cell_click(cx))
                    .into_any_element(),
            ),
            (None, None) => None,
        };
        v_flex()
            .id(CALENDAR_ID)
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.toolbar(cx))
            .child(legend(&paint))
            .children(cut.map(|cut| said(CUT_ID, cut, paint.token("status-warn"))))
            .children(empty.map(|text| said(EMPTY_ID, text.to_owned(), paint.muted)))
            .children(week.as_ref().map(|week| headings(week, &paint)))
            .child(
                v_flex()
                    .id(GRID_ID)
                    .test_support()
                    .role(Role::Grid)
                    .key_context(CALENDAR_CONTEXT)
                    .track_focus(&self.body)
                    .track_scroll(&self.scroll)
                    .on_action(cx.listener(Self::on_left))
                    .on_action(cx.listener(Self::on_right))
                    .on_action(cx.listener(Self::on_up))
                    .on_action(cx.listener(Self::on_down))
                    .on_action(cx.listener(Self::on_open))
                    .on_action(cx.listener(Self::on_close))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(status)
                    .children(grid),
            )
    }
}

/// The month: drawn from the daemon's days, and a day opens its week.
impl RoutinesCalendar {
    fn month_vm(&self, cx: &App) -> Option<MonthVm> {
        let Some(CalendarAnswer::Month(days)) = self.model.answer() else {
            return None;
        };
        let connection = self.services.connection.read(cx);
        let listed = self
            .services
            .routines()
            .read(cx)
            .model()
            .routines()
            .is_some_and(|routines| !routines.is_empty());
        let zone = connection.zone();
        Some(month_vm(
            days,
            self.model.shown(),
            self.model.month().1,
            listed,
            connection.now().date_naive(),
            &*zone,
        ))
    }

    fn cell_click(&self, cx: &mut Context<Self>) -> CellClick {
        let weak = cx.entity().downgrade();
        Rc::new(move |date, window, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.body.focus(window, cx);
                this.open_week(date, cx);
            });
        })
    }

    /// A day of the month opens its week, read at once.
    fn open_week(&mut self, date: NaiveDate, cx: &mut Context<Self>) {
        let shown = (self.model.mode(), self.model.shown());
        self.model.open_week(date);
        self.changed_range((self.model.mode(), self.model.shown()) != shown, cx);
        cx.notify();
    }

    fn in_month(&self) -> bool {
        self.model.mode() == CalendarMode::Month
    }
}

/// The week: built, kept, and moved through.
impl RoutinesCalendar {
    /// The week shown, built when what it is built from changed.
    fn week(&mut self, cx: &mut Context<Self>) -> Option<Rc<WeekVm>> {
        let Some(CalendarAnswer::Week(span)) = self.model.answer() else {
            return None;
        };
        let connection = self.services.connection.read(cx);
        let now = connection.now().to_utc();
        let routines = self.services.routines().read(cx).model();
        let key = WeekKey {
            answer: self.model.answer_number(),
            routines: routines.changes(),
            minute: now.timestamp() / 60,
            connected: connection.connection() == Connection::Connected,
            first: self.model.first_weekday(),
        };
        if let Some((built, week)) = &self.week {
            if *built == key {
                return Some(week.clone());
            }
        }
        let zone = connection.zone();
        let week = Rc::new(week_vm(
            &CalendarInput {
                span,
                routines: routines.routines().unwrap_or_default(),
                now,
                zone: &*zone,
            },
            self.model.shown().0,
        ));
        self.week_builds += 1;
        self.week = Some((key, week.clone()));
        Some(week)
    }

    /// At a week's first show, the grid is scrolled so the now line is in
    /// view, else so 8:00 AM is at the top.
    fn scroll_first_show(&mut self, week: &WeekVm) {
        let first = self.model.shown().0;
        if self.scrolled_for == Some(first) {
            return;
        }
        self.scrolled_for = Some(first);
        let y = match week.now {
            Some(now) => (minute_px(now.minute) - 2. * HOUR_HEIGHT).max(0.),
            None => 8. * HOUR_HEIGHT,
        };
        self.scroll.set_offset(point(px(0.), px(-y)));
    }

    /// Scrolls the grid so the selected block is in view.
    fn scroll_to_selected(&self) {
        let Some(block) = self.selected_block_vm() else {
            return;
        };
        let (top, bottom) = (minute_px(block.top), minute_px(block.end));
        let shown = -f32::from(self.scroll.offset().y);
        let height = f32::from(self.scroll.bounds().size.height);
        if top < shown {
            self.scroll.set_offset(point(px(0.), px(-top)));
        } else if height > 0. && bottom > shown + height {
            self.scroll
                .set_offset(point(px(0.), px(-(bottom - height).max(0.))));
        }
    }

    fn selected_day_vm(&self) -> Option<&helmsmith_routines_model::calendar_vm::DayVm> {
        let day = self.model.selected_day();
        self.week.as_ref()?.1.days.iter().find(|vm| vm.date == day)
    }

    fn selected_block_vm(&self) -> Option<&helmsmith_routines_model::calendar_vm::BlockVm> {
        self.selected_day_vm()?
            .blocks
            .get(self.model.selected_block())
    }

    fn week_actions(&self, cx: &mut Context<Self>) -> WeekActions {
        let weak = cx.entity().downgrade();
        let rows = weak.clone();
        WeekActions {
            block: Rc::new(move |day, index, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.body.focus(window, cx);
                    let shown = this.model.shown();
                    let changed = this.model.select_block(day, index);
                    this.changed_range(this.model.shown() != shown, cx);
                    if changed {
                        this.list_open = None;
                    }
                    this.open_selected(cx);
                });
            }),
            row: Rc::new(move |index, window, cx| {
                let _ = rows.update(cx, |this, cx| {
                    this.body.focus(window, cx);
                    this.list_row = index;
                    this.open_selected(cx);
                });
            }),
        }
    }

    /// Enter: a list's row or a single block opens its routine; a band or
    /// a More opens its list, or closes it when it is open.
    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if self.in_month() {
            let day = self.model.selected_day();
            self.open_week(day, cx);
            return;
        }
        let Some(block) = self.selected_block_vm().cloned() else {
            return;
        };
        if self.list_open.as_deref() == Some(block.key.as_str()) {
            if let Some(item) = block.opens.get(self.list_row) {
                let routine = item.routine;
                self.list_open = None;
                cx.emit(CalendarEvent::OpenRoutine(routine));
            }
            cx.notify();
            return;
        }
        match (block.kind, block.routine) {
            (BlockKind::One(_), Some(routine)) => cx.emit(CalendarEvent::OpenRoutine(routine)),
            _ => {
                self.list_open = Some(block.key);
                self.list_row = 0;
            }
        }
        cx.notify();
    }

    fn move_day(&mut self, by: i64, cx: &mut Context<Self>) {
        let shown = self.model.shown();
        if self.model.move_day(by) {
            self.list_open = None;
            self.changed_range(self.model.shown() != shown, cx);
            cx.notify();
        }
    }

    fn move_down(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.in_month() {
            self.move_day(if down { 7 } else { -7 }, cx);
            return;
        }
        if let Some(open) = self.list_open.clone() {
            let rows = self
                .selected_day_vm()
                .and_then(|day| day.blocks.iter().find(|block| block.key == open))
                .map_or(0, |block| block.opens.len());
            self.list_row = if down {
                (self.list_row + 1).min(rows.saturating_sub(1))
            } else {
                self.list_row.saturating_sub(1)
            };
            cx.notify();
            return;
        }
        let blocks = self.selected_day_vm().map_or(0, |day| day.blocks.len());
        if self.model.move_block(down, blocks) {
            self.scroll_to_selected();
            cx.notify();
        }
    }

    fn on_left(&mut self, _: &CalendarLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_day(-1, cx);
    }

    fn on_right(&mut self, _: &CalendarRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_day(1, cx);
    }

    fn on_up(&mut self, _: &CalendarUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_down(false, cx);
    }

    fn on_down(&mut self, _: &CalendarDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_down(true, cx);
    }

    fn on_open(&mut self, _: &CalendarOpen, _: &mut Window, cx: &mut Context<Self>) {
        self.open_selected(cx);
    }

    /// Escape closes an open list, and the band stays selected; with none
    /// open it does nothing: the view is left only by the shell's ways.
    fn on_close(&mut self, _: &CalendarClose, _: &mut Window, cx: &mut Context<Self>) {
        if self.list_open.take().is_some() {
            cx.notify();
        }
    }
}
