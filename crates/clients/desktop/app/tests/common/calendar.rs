//! The routines' calendar's tests: a connected shell showing Studio at
//! Laptop on a settable clock in −05:00 (Wednesday 2027-01-13 2:30 PM), a
//! zone fake whose first weekday the test sets, the Routines view opened,
//! and the steps those tests share.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc, Weekday};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::{FullViewAt, ShellState};
use helmsmith_desktop_app::app::views::full_view_frame::ids::crumb_id;
use helmsmith_desktop_app::app::views::routines_calendar::RoutinesCalendar;
use helmsmith_desktop_app::app::views::routines_view::{RoutinesView, ROUTINES_VIEW};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::routine::{Routine, RoutineRun};
use helmsmith_routines_desktop::app_zone::AppZone;

use super::monitors::event;
use super::routines::{studio_with_laptop, FakeRoutines, RoutineCommand};
use super::steps::{click, frame, with_window};
use super::ui::{open_shell_options, show_runtime};

/// The Routines button.
pub const BUTTON: &str = "full-view-routines";
/// The clock the tests start at: Wednesday 2:30 PM in −05:00.
pub const NOW: &str = "2027-01-13T14:30:00-05:00";

/// This computer's zone name and first weekday, as a test sets them.
pub struct CalendarZone {
    pub first: Cell<Option<Weekday>>,
}

impl AppZone for CalendarZone {
    fn name(&self) -> Option<String> {
        Some("America/New_York".to_owned())
    }

    fn first_weekday(&self) -> Option<Weekday> {
        self.first.get()
    }
}

pub struct Calendar {
    pub window: WindowHandle<Root>,
    pub shell: Entity<Shell>,
    pub state: Entity<ShellState>,
    pub fake: FakeRoutines,
    pub clock: Rc<Cell<DateTime<FixedOffset>>>,
    seq: Cell<u64>,
}

/// A connected shell listing `routines`, its week first on `first` (none:
/// this Mac's setting cannot be read), the Routines view opened on its
/// cards.
pub fn open_calendar(
    cx: &mut TestAppContext,
    routines: Vec<Routine>,
    first: Option<Weekday>,
) -> Calendar {
    let fake = FakeRoutines::listing(routines, "2027-01-13T19:00:00Z");
    let clock = Rc::new(Cell::new(
        DateTime::parse_from_rfc3339(NOW).unwrap_or_else(|e| panic!("{e}")),
    ));
    let read = clock.clone();
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        app_zone: Some(Rc::new(CalendarZone {
            first: Cell::new(first),
        })),
        // As the app's: a held read is out until it is released.
        command_timeout: Some(Duration::from_secs(600)),
        clock: Some(Rc::new(move || read.get())),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1400., 1000.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    click(cx, window, BUTTON);
    Calendar {
        window,
        shell,
        state,
        fake,
        clock,
        seq: Cell::new(100),
    }
}

impl Calendar {
    pub fn view(&self, cx: &mut TestAppContext) -> Entity<RoutinesView> {
        let made = self
            .shell
            .read_with(cx, |shell, _| shell.full_view_made(ROUTINES_VIEW));
        made.and_then(|view| view.downcast::<RoutinesView>().ok())
            .unwrap_or_else(|| panic!("the Routines view was made"))
    }

    pub fn calendar(&self, cx: &mut TestAppContext) -> Entity<RoutinesCalendar> {
        let view = self.view(cx);
        view.read_with(cx, |view, _| view.calendar().cloned())
            .unwrap_or_else(|| panic!("the calendar was made"))
    }

    pub fn dispatch(&self, cx: &mut TestAppContext, action: Action) {
        self.state
            .update(cx, |state, cx| state.dispatch(action, cx));
        frame(cx, self.window);
    }

    /// A live run update.
    pub fn run_updated(&self, cx: &mut TestAppContext, run: &RoutineRun) {
        self.seq.set(self.seq.get() + 1);
        self.dispatch(
            cx,
            event(
                self.seq.get(),
                EventKind::RoutineRunUpdated(Box::new(run.clone())),
            ),
        );
    }

    /// The shell's monotonic time and its wall clock pass `d`.
    pub fn pass(&self, cx: &mut TestAppContext, d: Duration) {
        let later =
            self.clock.get() + chrono::TimeDelta::from_std(d).unwrap_or_else(|e| panic!("{e}"));
        self.clock.set(later);
        cx.executor().advance_clock(d);
        frame(cx, self.window);
    }

    /// The week reads sent so far, by their starts.
    pub fn reads(&self) -> Vec<Vec<DateTime<Utc>>> {
        self.fake
            .sent()
            .into_iter()
            .filter_map(|command| match command {
                RoutineCommand::ScheduleSpan { starts } => Some(starts),
                _ => None,
            })
            .collect()
    }

    pub fn press(&self, cx: &mut TestAppContext, key: &str) {
        with_window(cx, self.window, |window, cx| window.press(key, cx));
        frame(cx, self.window);
    }

    pub fn focused(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        with_window(cx, self.window, |window, _| {
            window
                .try_find(id)
                .is_some_and(|e| e.focused() == Some(true))
        })
    }

    /// The open full view and where it is.
    pub fn at(&self, cx: &mut TestAppContext) -> (Option<&'static str>, FullViewAt) {
        let chrome = self
            .shell
            .read_with(cx, |shell, _| shell.services().chrome.clone());
        chrome.read_with(cx, |chrome, _| (chrome.full_view(), chrome.full_view_at()))
    }

    /// Back to the cards, by the breadcrumb's first part.
    pub fn back(&self, cx: &mut TestAppContext) {
        click(cx, self.window, crumb_id(ROUTINES_VIEW));
    }

    /// Whether `id` is drawn inside `outer`.
    pub fn within(
        &self,
        cx: &mut TestAppContext,
        id: impl Into<ElementId>,
        outer: impl Into<ElementId>,
    ) -> bool {
        let (id, outer) = (id.into(), outer.into());
        with_window(cx, self.window, |window, _| {
            window
                .try_find(id)
                .is_some_and(|e| e.path().contains(&outer))
        })
    }

    pub fn leave_view(&self, cx: &mut TestAppContext) {
        let chrome = self
            .shell
            .read_with(cx, |shell, _| shell.services().chrome.clone());
        chrome.update(cx, |chrome, cx| chrome.leave_full_view(cx));
        frame(cx, self.window);
    }
}

/// `count` midnights in −05:00, a day apart, from `first` (`YYYY-MM-DD`).
pub fn midnights(first: &str, count: usize) -> Vec<DateTime<Utc>> {
    let start: DateTime<Utc> = format!("{first}T05:00:00Z")
        .parse()
        .unwrap_or_else(|e| panic!("{e}"));
    (0..count)
        .map(|i| start + chrono::TimeDelta::days(i64::try_from(i).unwrap_or(0)))
        .collect()
}

/// The week of Monday 2027-01-11 in −05:00, with nothing in it.
pub fn the_week() -> helmsmith_protocol::routine::ScheduleSpan {
    super::routines::empty_span(&midnights("2027-01-11", 8))
}

/// `routine`'s due times at local times in −05:00 (`2027-01-13 09:00`).
pub fn due_at(routine: &Routine, at: &[&str]) -> helmsmith_protocol::routine::RoutineDue {
    helmsmith_protocol::routine::RoutineDue {
        routine: routine.id,
        label: routine.spec.label.clone(),
        at: at.iter().map(|text| local(text)).collect(),
    }
}

/// A local time in −05:00 (`2027-01-13 09:00`) as an instant.
pub fn local(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(&format!("{}:00-05:00", text.replace(' ', "T")))
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

impl Calendar {
    /// The element `id`'s place in the window, as drawn.
    pub fn bounds(
        &self,
        cx: &mut TestAppContext,
        id: impl Into<ElementId>,
    ) -> gpui_kit::Bounds<gpui_kit::Pixels> {
        let id = id.into();
        with_window(cx, self.window, |window, _| window.find(id).bounds())
    }

    /// Whether `id` is drawn pressed, as a toggle button.
    pub fn pressed(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        with_window(cx, self.window, |window, _| {
            window
                .try_find(id)
                .is_some_and(|e| e.checked() == Some(true))
        })
    }

    /// Whether `id` is drawn selected.
    pub fn selected(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
        let id = id.into();
        with_window(cx, self.window, |window, _| {
            window
                .try_find(id)
                .is_some_and(|e| e.selected() == Some(true))
        })
    }
}
