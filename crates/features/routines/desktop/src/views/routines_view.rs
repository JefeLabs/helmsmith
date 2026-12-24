//! The Routines view: the full view the left pane's Routines button opens
//! over everything right of it. A header names the shown runtime and offers
//! New routine; under it, the list of the runtime's routines (360 px,
//! scrolling) beside the selected routine's detail.
//!
//! A List | Calendar switch sits after New routine: Calendar shows the
//! routines' calendar ([`RoutinesCalendar`]) in the list's and detail's
//! place, and the view's one body focus goes with it.
//!
//! The keyboard: the button gives it to the list. Up and Down move the
//! selection and the detail follows; Enter is the selected row's Run now
//! (nothing where Run now is off). Tab goes New routine, the list, then the
//! detail's buttons in the order drawn. Escape does nothing here: the view
//! is left only by the shell's ways.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, App, AppContext as _, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window,
};
use helmsmith_desktop_model::words::NOT_CONNECTED_TEXT;
use helmsmith_desktop_model::workspace_vm::{runtime_shown_name, THIS_COMPUTER};
use helmsmith_protocol::ids::RoutineId;
use helmsmith_routines_model::list_vm::shown_label;
use helmsmith_routines_model::list_vm::{
    header_text, mark, rows, RoutineRowVm, DELETE_LABEL, EDIT_LABEL, EMPTY_TEXT, NEW_ROUTINE_LABEL,
    PAUSE_LABEL, READING_TEXT, READ_FAILED_TEXT, RESUME_LABEL, ROUTINES_NAME, RUN_NOW_LABEL,
    TRY_AGAIN_LABEL,
};
use helmsmith_routines_model::schedule_words::schedule_text;

use crate::link::routines::RoutineCommandsOf;
use crate::model::{Action, Connection};
use crate::registry::{FullView, FullViewPane, ViewMark};
use crate::routines::RoutinesAction;
use crate::shell_state::routines::RoutinesOf;
use crate::shell_state::ConnectionEvent;
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::views::answered;
use crate::views::question::{ask, Question};
use crate::views::routine_form::{draft_for, FormEvent, RoutineForm};
use crate::views::routine_row::{routine_row, RowActions};
use crate::views::routine_work::{work_part, work_rows, WorkActions, WorkWatch};
use crate::views::routines_calendar::{CalendarEvent, RoutinesCalendar};
use crate::views::run_history::{history, HistoryActions};
use crate::views::run_preview::{PreviewEvent, RunPreviewView};
use helmsmith_agents_desktop::shell_state::agents::AgentsOf;
use helmsmith_intents_desktop::shell_state::intents::IntentsOf;
use helmsmith_protocol::ids::{IntentId, RoutineRunId};
use helmsmith_routines_model::calendar_vm::{CALENDAR_LABEL, LIST_LABEL};
use helmsmith_routines_model::form_vm::{delete_title, DELETE_CONFIRM_LABEL, DELETE_TEXT};
use helmsmith_routines_model::history_vm::{run_rows, IntentSeen, RunRowVm};
use helmsmith_routines_model::preview_vm::PREVIEW_SILENT_TEXT;

gpui_kit::actions!(
    helmsmith_routines,
    [
        /// Select the routine above the selected one.
        SelectPreviousRoutine,
        /// Select the routine below the selected one.
        SelectNextRoutine,
        /// The selected routine's Run now.
        RunSelectedRoutine,
    ]
);

/// The full view's id.
pub const ROUTINES_VIEW: &str = "routines";
/// Key context of the list.
pub const LIST_CONTEXT: &str = "RoutinesList";
/// Element ids of the view's parts.
pub const ROUTINES_VIEW_ID: &str = "routines-view";
pub const HEADER_ID: &str = "routines-header";
pub const HEADER_TITLE_ID: &str = "routines-header-title";
pub const NEW_ROUTINE_ID: &str = "routines-new";
pub const LIST_ID: &str = "routines-list";
pub const LIST_STATUS_ID: &str = "routines-status";
pub const TRY_AGAIN_ID: &str = "routines-try-again";
pub const NOT_CONNECTED_ID: &str = "routines-not-connected";
pub const DETAIL_ID: &str = "routine-detail";
pub const DETAIL_LABEL_ID: &str = "routine-detail-label";
pub const DETAIL_SCHEDULE_ID: &str = "routine-detail-schedule";
pub const DETAIL_RUN_NOW_ID: &str = "routine-detail-run-now";
pub const DETAIL_PAUSE_ID: &str = "routine-detail-pause";
pub const DETAIL_EDIT_ID: &str = "routine-detail-edit";
pub const DETAIL_DELETE_ID: &str = "routine-detail-delete";
/// Delete's question.
pub const DELETE_TITLE_ID: &str = "routine-delete-title";
pub const DELETE_TEXT_ID: &str = "routine-delete-text";
pub const DELETE_CANCEL_ID: &str = "routine-delete-cancel";
pub const DELETE_CONFIRM_ID: &str = "routine-delete-confirm";
/// The List | Calendar switch's buttons.
pub const MODE_LIST_ID: &str = "routines-mode-list";
pub const MODE_CALENDAR_ID: &str = "routines-mode-calendar";

/// What the view shows: the list and the detail, or the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    List,
    Calendar,
}
/// The list's width.
const LIST_WIDTH: f32 = 360.;

/// The list's keys.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectPreviousRoutine, Some(LIST_CONTEXT)),
        KeyBinding::new("down", SelectNextRoutine, Some(LIST_CONTEXT)),
        KeyBinding::new("enter", RunSelectedRoutine, Some(LIST_CONTEXT)),
    ]);
    crate::views::routine_form::init(cx);
    crate::views::run_preview::init(cx);
    crate::views::routines_calendar::init(cx);
}

/// What opened a form: New routine, or a routine's Edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opener {
    New,
    Edit(RoutineId),
}

/// The one form kept: shown in place of the detail, or kept hidden after
/// Escape until its opener opens it again.
struct KeptForm {
    form: Entity<RoutineForm>,
    opener: Opener,
    shown: bool,
    _events: Subscription,
}

/// The Routines full view, as the app registers it: its button's mark is
/// the runs that need the person, in the warning token.
pub fn full_view(services: &ShellServices) -> FullView {
    let routines = services.routines().downgrade();
    let made = services.clone();
    FullView {
        id: ROUTINES_VIEW,
        name: ROUTINES_NAME,
        icon: IconName::RotateCw,
        mark: Some(Rc::new(move |cx: &App| {
            let said = mark(routines.upgrade()?.read(cx).model())?;
            Some(ViewMark {
                count: Some(said.count),
                token: "status-warn",
                words: said.words.into(),
            })
        })),
        view: Box::new(move |window, cx| {
            let view = cx.new(|cx| RoutinesView::new(made.clone(), window, cx));
            let focus = view.read(cx).list_focus.clone();
            FullViewPane {
                view: view.into(),
                focus,
                cards: None,
            }
        }),
    }
}

/// The Routines view.
pub struct RoutinesView {
    services: ShellServices,
    list_focus: FocusHandle,
    new_focus: FocusHandle,
    run_now: HashMap<RoutineId, FocusHandle>,
    detail_run_now: FocusHandle,
    detail_pause: FocusHandle,
    detail_edit: FocusHandle,
    detail_delete: FocusHandle,
    selected: Option<RoutineId>,
    /// The first row was selected once the list was known.
    first_selected: bool,
    /// Routines whose pause or resume waits for its answer.
    toggling: HashSet<RoutineId>,
    /// The routine whose History was read last.
    history_of: Option<RoutineId>,
    /// What Cancel's refusals said, by run.
    cancel_said: HashMap<RoutineRunId, String>,
    /// The connection dropped since History was last read.
    dropped: bool,
    form: Option<KeptForm>,
    /// Run now's preview, while it is open.
    preview: Option<(Entity<RunPreviewView>, Subscription)>,
    /// The selected routine's work read.
    work: Entity<WorkWatch>,
    mode: ViewMode,
    mode_list_focus: FocusHandle,
    mode_calendar_focus: FocusHandle,
    /// Made at the first press of Calendar, then kept, with its events.
    calendar: Option<Entity<RoutinesCalendar>>,
    calendar_events: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

/// Which Run now opened a preview: the keyboard goes back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunFrom {
    Row,
    Detail,
}

impl Focusable for RoutinesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.list_focus.clone()
    }
}

impl RoutinesView {
    pub fn new(services: ShellServices, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let work = cx.new(|cx| WorkWatch::new(services.clone(), cx));
        let subscriptions = vec![
            cx.observe(&work, |_, _, cx| cx.notify()),
            cx.observe(&services.routines(), |this, _, cx| {
                this.keep_selection(cx);
                cx.notify();
            }),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
            cx.subscribe(
                &services.connection,
                |this, _, event: &ConnectionEvent, cx| {
                    this.on_connection(event, cx);
                },
            ),
            cx.observe(&services.intents(), |_, _, cx| cx.notify()),
            cx.observe(&services.agents(), |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
        ];
        let mut view = Self {
            services,
            list_focus: cx.focus_handle().tab_stop(true),
            new_focus: cx.focus_handle(),
            run_now: HashMap::new(),
            detail_run_now: cx.focus_handle(),
            detail_pause: cx.focus_handle(),
            detail_edit: cx.focus_handle(),
            detail_delete: cx.focus_handle(),
            selected: None,
            first_selected: false,
            toggling: HashSet::new(),
            history_of: None,
            cancel_said: HashMap::new(),
            dropped: false,
            form: None,
            preview: None,
            work,
            mode: ViewMode::List,
            mode_list_focus: cx.focus_handle(),
            mode_calendar_focus: cx.focus_handle(),
            calendar: None,
            calendar_events: None,
            _subscriptions: subscriptions,
        };
        view.keep_selection(cx);
        view
    }

    /// The focus of the list, which the Routines button gives the keyboard.
    pub fn list_focus(&self) -> &FocusHandle {
        &self.list_focus
    }

    /// The focus of routine `id`'s row's Run now.
    pub fn run_now_focus(&self, id: RoutineId) -> FocusHandle {
        self.run_now
            .get(&id)
            .cloned()
            .unwrap_or_else(|| self.list_focus.clone())
    }

    /// The selected routine.
    pub fn selected(&self) -> Option<RoutineId> {
        self.selected
    }

    /// What the view shows.
    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    /// The calendar, once Calendar was pressed.
    pub fn calendar(&self) -> Option<&Entity<RoutinesCalendar>> {
        self.calendar.as_ref()
    }

    /// A block of the calendar opened routine `id`: the list shows it
    /// selected, its History read, and has the keyboard.
    fn open_from_calendar(&mut self, id: RoutineId, window: &mut Window, cx: &mut Context<Self>) {
        tracing::debug!(routine = %id, "routine opened from the calendar");
        self.set_mode(ViewMode::List, window, cx);
        self.select(id, cx);
    }

    /// Shows `mode`; the body focus goes with it.
    fn set_mode(&mut self, mode: ViewMode, window: &mut Window, cx: &mut Context<Self>) {
        if mode == ViewMode::Calendar && self.calendar.is_none() {
            let services = self.services.clone();
            let body = self.list_focus.clone();
            let calendar = cx.new(|cx| RoutinesCalendar::new(services, body, cx));
            self.calendar_events = Some(cx.subscribe_in(
                &calendar,
                window,
                |this, _, event: &CalendarEvent, window, cx| match *event {
                    CalendarEvent::OpenRoutine(id) => this.open_from_calendar(id, window, cx),
                },
            ));
            self.calendar = Some(calendar);
        }
        self.mode = mode;
        tracing::debug!(?mode, "routines view mode");
        if let Some(calendar) = self.calendar.clone() {
            calendar.update(cx, |calendar, cx| {
                calendar.set_in_calendar(mode == ViewMode::Calendar, cx);
            });
        }
        self.list_focus.focus(window, cx);
        cx.notify();
    }

    fn rows(&self, cx: &App) -> Vec<RoutineRowVm> {
        let connection = self.services.connection.read(cx);
        let connected = connection.connection() == Connection::Connected;
        let now = connection.now().to_utc();
        let zone = connection.zone();
        let shape = self.services.meta.read(cx).shown_shape();
        rows(
            self.services.routines().read(cx).model(),
            connected,
            shape,
            now,
            &*zone,
        )
    }

    /// The first opening selects the first row, once the list is known; a
    /// selected routine that went selects none.
    fn keep_selection(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<RoutineId> = self.rows(cx).iter().map(|row| row.id).collect();
        if let Some(id) = self.selected {
            if !ids.contains(&id) {
                self.selected = None;
            }
        }
        if !self.first_selected && !ids.is_empty() {
            self.first_selected = true;
            if self.selected.is_none() {
                self.selected = ids.first().copied();
            }
        }
        self.run_now.retain(|id, _| ids.contains(id));
        for id in ids {
            self.run_now
                .entry(id)
                .or_insert_with(|| cx.focus_handle().tab_stop(false));
        }
        self.keep_history(cx);
    }

    /// Selecting a routine reads its History's first page.
    fn keep_history(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected;
        self.work.update(cx, |work, cx| work.select(selected, cx));
        if self.selected != self.history_of {
            self.history_of = self.selected;
            if let Some(id) = self.selected {
                self.read_runs(id, None, cx);
            }
        }
    }

    /// Reads a page of `id`'s runs: the first, or the one before `before`.
    fn read_runs(&mut self, id: RoutineId, before: Option<RoutineRunId>, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            (
                conn.routine_commands()
                    .map(|commands| commands.routine_runs(id, before)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        let older = before.is_some();
        tracing::debug!(routine = %id, older, "a routine's runs read");
        let timer = cx.background_executor().timer(timeout);
        cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| match answer {
                Some(Ok(page)) => ShellDispatcher::dispatch(
                    &this.services,
                    Action::feature(RoutinesAction::RunsRead {
                        routine: id,
                        page,
                        older,
                    }),
                    cx,
                ),
                Some(Err(error)) => {
                    tracing::warn!(routine = %id, error = %error.logged(), "a routine's runs not read");
                }
                None => tracing::warn!(routine = %id, "a routine's runs: no answer in time"),
            });
        })
        .detach();
    }

    /// A reconnect replays no event: the History shown is read again, its
    /// older pages dropped.
    fn on_connection(&mut self, event: &ConnectionEvent, cx: &mut Context<Self>) {
        match event {
            ConnectionEvent::Dropped => self.dropped = true,
            ConnectionEvent::Connected => {
                if std::mem::take(&mut self.dropped) {
                    if let Some(id) = self.selected {
                        self.read_runs(id, None, cx);
                    }
                }
            }
        }
    }

    /// Show older: the page before the oldest run held.
    fn read_older(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        let oldest = self
            .services
            .routines()
            .read(cx)
            .model()
            .runs(id)
            .and_then(|held| held.runs.last().map(|run| run.id));
        if let Some(oldest) = oldest {
            self.read_runs(id, Some(oldest), cx);
        }
    }

    /// Cancel of a run waiting to start: its answer is kept; a refusal is
    /// said on its row.
    fn cancel_run(&mut self, run: RoutineRunId, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.routine_commands()
                    .map(|commands| commands.cancel_routine_run(id, run)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        tracing::debug!(routine = %id, run = %run, "run cancel sent");
        self.cancel_said.remove(&run);
        let timer = cx.background_executor().timer(timeout);
        cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Some(Ok(changed)) => ShellDispatcher::dispatch(
                        &this.services,
                        Action::feature(RoutinesAction::RunChanged(Box::new(changed))),
                        cx,
                    ),
                    Some(Err(error)) => {
                        tracing::warn!(run = %run, error = %error.logged(), "run cancel refused");
                        this.cancel_said.insert(
                            run,
                            helmsmith_desktop::view_models::command_error_text(&error),
                        );
                    }
                    None => {
                        tracing::warn!(run = %run, "run cancel: no answer in time");
                        this.cancel_said.insert(run, PREVIEW_SILENT_TEXT.to_owned());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// History's rows of the selected routine, as the app knows their
    /// intents and agents now.
    fn history_rows(&self, id: RoutineId, cx: &App) -> (Vec<RunRowVm>, bool) {
        let model = self.services.routines().read(cx).model();
        let Some(held) = model.runs(id) else {
            return (Vec::new(), false);
        };
        let intents = self.services.intents();
        let agents = self.services.agents();
        let seen = |intent: IntentId| {
            let state = intents.read(cx).intent(intent)?.state;
            let open_agent = agents
                .read(cx)
                .open_agents()
                .iter()
                .find(|agent| agent.intent_id == Some(intent))
                .map(|agent| agent.id);
            Some(IntentSeen { state, open_agent })
        };
        let connection = self.services.connection.read(cx);
        let mut rows = run_rows(
            &held.runs,
            &seen,
            connection.now().to_utc(),
            &*connection.zone(),
        );
        if let Some(work) = model.work(id) {
            for row in &mut rows {
                row.work_waiting = work.waiting.iter().any(|run| run.run == row.id);
            }
        }
        (rows, held.more)
    }

    fn history_actions(&self, cx: &mut Context<Self>) -> HistoryActions {
        let weak = cx.entity().downgrade();
        let services = self.services.clone();
        HistoryActions {
            cancel: {
                let weak = weak.clone();
                Rc::new(move |run, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.cancel_run(run, cx));
                })
            },
            chat: {
                let services = services.clone();
                Rc::new(move |agent, _, cx| {
                    tracing::debug!(agent = %agent, "history: open chat");
                    services
                        .chrome
                        .update(cx, |chrome, cx| chrome.leave_full_view(cx));
                    ShellDispatcher::dispatch(&services, Action::OpenTab(agent), cx);
                })
            },
            intent: Rc::new(move |intent, _, cx| {
                tracing::debug!(intent = %intent, "history: open intent");
                services
                    .chrome
                    .update(cx, |chrome, cx| chrome.open_intent(intent, cx));
            }),
            older: Rc::new(move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.read_older(cx));
            }),
        }
    }

    fn select(&mut self, id: RoutineId, cx: &mut Context<Self>) {
        if self.selected != Some(id) {
            tracing::debug!(routine = %id, "routine selected");
            self.selected = Some(id);
            self.keep_history(cx);
            cx.notify();
        }
    }

    fn move_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let ids: Vec<RoutineId> = self.rows(cx).iter().map(|row| row.id).collect();
        let Some(last) = ids.len().checked_sub(1) else {
            return;
        };
        let at = self
            .selected
            .and_then(|id| ids.iter().position(|row| *row == id));
        let next = match (at, down) {
            (Some(ix), true) => (ix + 1).min(last),
            (Some(ix), false) => ix.saturating_sub(1),
            (None, true) => 0,
            (None, false) => last,
        };
        self.select(ids[next], cx);
    }

    fn on_previous(&mut self, _: &SelectPreviousRoutine, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(false, cx);
    }

    fn on_next(&mut self, _: &SelectNextRoutine, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(true, cx);
    }

    fn on_run_selected(
        &mut self,
        _: &RunSelectedRoutine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.selected else {
            return;
        };
        let can = self
            .rows(cx)
            .iter()
            .any(|row| row.id == id && row.can_run_now);
        if can {
            self.run_now(id, RunFrom::Row, window, cx);
        }
    }

    /// Run now: the preview opens in place of the detail and takes the
    /// keyboard; it asks the daemon what a run would be. Nothing runs until
    /// its own `Run now`.
    pub fn run_now(
        &mut self,
        id: RoutineId,
        from: RunFrom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(label) = self
            .services
            .routines()
            .read(cx)
            .model()
            .routine(id)
            .map(|routine| shown_label(&routine.spec.label))
        else {
            return;
        };
        let services = self.services.clone();
        let preview = cx.new(|cx| RunPreviewView::new(services, id, &label, cx));
        let events = cx.subscribe_in(
            &preview,
            window,
            move |this, _, event: &PreviewEvent, window, cx| match event {
                PreviewEvent::Closed => {
                    this.preview = None;
                    let focus = match from {
                        RunFrom::Row => this.run_now_focus(id),
                        RunFrom::Detail => this.detail_run_now.clone(),
                    };
                    focus.focus(window, cx);
                    cx.notify();
                }
            },
        );
        let focus = preview.read(cx).run_focus().clone();
        self.preview = Some((preview, events));
        focus.focus(window, cx);
        cx.notify();
    }

    /// The preview shown, if any.
    pub fn preview(&self) -> Option<&Entity<RunPreviewView>> {
        self.preview.as_ref().map(|(preview, _)| preview)
    }

    /// The switch, Pause and Resume: sends `enabled`, and keeps the switch
    /// off until the answer, which is kept.
    fn set_enabled(&mut self, id: RoutineId, enabled: bool, cx: &mut Context<Self>) {
        if self.toggling.contains(&id) {
            return;
        }
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.routine_commands()
                    .map(|commands| commands.set_routine_enabled(id, enabled)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        tracing::debug!(routine = %id, enabled, "routine enabled sent");
        self.toggling.insert(id);
        let timer = cx.background_executor().timer(timeout);
        cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| {
                this.toggling.remove(&id);
                match answer {
                    Some(Ok(routine)) => {
                        ShellDispatcher::dispatch(
                            &this.services,
                            Action::feature(RoutinesAction::Upserted(Box::new(routine))),
                            cx,
                        );
                    }
                    Some(Err(error)) => {
                        tracing::warn!(routine = %id, error = %error.logged(), "routine enabled refused");
                    }
                    None => tracing::warn!(routine = %id, "routine enabled: no answer in time"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The form shown, if any.
    pub fn form(&self) -> Option<&Entity<RoutineForm>> {
        self.form
            .as_ref()
            .filter(|kept| kept.shown)
            .map(|kept| &kept.form)
    }

    /// New routine or Edit: the kept form when the same button opened it,
    /// else a fresh one in its place; the keyboard on Label.
    fn open_form(&mut self, opener: Opener, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == ViewMode::Calendar {
            self.set_mode(ViewMode::List, window, cx);
        }
        let kept = self.form.as_mut().filter(|kept| {
            kept.opener == opener
                && kept
                    .form
                    .read(cx)
                    .edit_of()
                    .map_or(Opener::New, Opener::Edit)
                    == opener
        });
        if let Some(kept) = kept {
            kept.shown = true;
            let form = kept.form.clone();
            let label = form.read(cx).label_focus(cx);
            label.focus(window, cx);
            cx.notify();
            return;
        }
        let routine = match opener {
            Opener::New => None,
            Opener::Edit(id) => {
                let Some(routine) = self
                    .services
                    .routines()
                    .read(cx)
                    .model()
                    .routine(id)
                    .cloned()
                else {
                    return;
                };
                Some(routine)
            }
        };
        if let Some(routine) = routine
            .as_ref()
            .filter(|routine| routine.changed_outside_app)
        {
            self.send_seen(routine.id, cx);
        }
        let app_zone = {
            use crate::link::CommandSource as _;
            self.services
                .connection
                .read(cx)
                .given()
                .get::<Rc<dyn crate::app_zone::AppZone>>()
                .and_then(|zone| zone.name())
        };
        let zone_fallback = routine.is_none() && app_zone.is_none();
        let (draft, stored) = draft_for(routine.as_ref(), app_zone.as_deref());
        let services = self.services.clone();
        let form =
            cx.new(|cx| RoutineForm::new(services, draft, stored, zone_fallback, window, cx));
        let events = cx.subscribe_in(&form, window, |this, _, event: &FormEvent, window, cx| {
            this.form_event(*event, window, cx);
        });
        tracing::debug!(?opener, "routine form opened");
        self.form = Some(KeptForm {
            form: form.clone(),
            opener,
            shown: true,
            _events: events,
        });
        let label = form.read(cx).label_focus(cx);
        label.focus(window, cx);
        cx.notify();
    }

    fn form_event(&mut self, event: FormEvent, window: &mut Window, cx: &mut Context<Self>) {
        let opener = self.form.as_ref().map(|kept| kept.opener);
        match event {
            FormEvent::Saved(id) => {
                self.form = None;
                self.selected = Some(id);
                self.list_focus.focus(window, cx);
            }
            FormEvent::Cancelled => {
                self.form = None;
                self.focus_opener(opener, window, cx);
            }
            FormEvent::Closed => {
                if let Some(kept) = self.form.as_mut() {
                    kept.shown = false;
                }
                self.focus_opener(opener, window, cx);
            }
        }
        cx.notify();
    }

    fn focus_opener(&self, opener: Option<Opener>, window: &mut Window, cx: &mut App) {
        match opener {
            Some(Opener::New) => self.new_focus.focus(window, cx),
            Some(Opener::Edit(_)) => self.detail_edit.focus(window, cx),
            None => self.list_focus.focus(window, cx),
        }
    }

    /// A person opened a routine saved through the API: it is seen.
    fn send_seen(&self, id: RoutineId, cx: &mut Context<Self>) {
        let seen = self
            .services
            .connection
            .read(cx)
            .routine_commands()
            .map(|commands| commands.routine_seen(id));
        if let Some(seen) = seen {
            tracing::debug!(routine = %id, "routine seen sent");
            cx.spawn(async move |_, _| {
                if let Err(error) = seen.await {
                    tracing::warn!(error = %error.logged(), "routine seen refused");
                }
            })
            .detach();
        }
    }

    /// Delete…: asks, then deletes; the answer drops the routine.
    fn ask_delete(&mut self, id: RoutineId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(label) = self
            .services
            .routines()
            .read(cx)
            .model()
            .routine(id)
            .map(|routine| shown_label(&routine.spec.label))
        else {
            return;
        };
        // The question gives the keyboard back to what had it: Delete….
        self.detail_delete.focus(window, cx);
        let weak = cx.entity().downgrade();
        ask(
            Question::new(
                DELETE_TITLE_ID,
                delete_title(&label),
                DELETE_TEXT_ID,
                DELETE_TEXT,
                DELETE_CANCEL_ID,
                DELETE_CONFIRM_ID,
                DELETE_CONFIRM_LABEL,
            )
            .confirm_ignoring_enter(),
            move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.delete(id, cx));
            },
            window,
            cx,
        );
    }

    fn delete(&mut self, id: RoutineId, cx: &mut Context<Self>) {
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            (
                conn.routine_commands()
                    .map(|commands| commands.delete_routine(id)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        tracing::debug!(routine = %id, "routine delete sent");
        let timer = cx.background_executor().timer(timeout);
        cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| match answer {
                Some(Ok(())) => {
                    if this.form.as_ref().is_some_and(|kept| kept.opener == Opener::Edit(id)) {
                        this.form = None;
                    }
                    ShellDispatcher::dispatch(
                        &this.services,
                        Action::feature(RoutinesAction::Removed(id)),
                        cx,
                    );
                }
                Some(Err(error)) => {
                    tracing::warn!(routine = %id, error = %error.logged(), "routine delete refused");
                }
                None => tracing::warn!(routine = %id, "routine delete: no answer in time"),
            });
        })
        .detach();
    }

    /// Try again: the routines are marked to be read, and the watch reads.
    fn try_again(&mut self, cx: &mut Context<Self>) {
        ShellDispatcher::dispatch(&self.services, Action::feature(RoutinesAction::Stale), cx);
    }

    fn runtime_name(&self, cx: &App) -> String {
        self.services
            .meta
            .read(cx)
            .shown_runtime()
            .map_or_else(|| THIS_COMPUTER.to_owned(), runtime_shown_name)
    }

    fn header(&self, connected: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let title = header_text(&self.runtime_name(cx));
        h_flex()
            .id(HEADER_ID)
            .test_support()
            .w_full()
            .px_4()
            .py_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(self.paint(cx).border)
            .child(
                div()
                    .id(HEADER_TITLE_ID)
                    .test_support()
                    .flex_1()
                    .role(Role::Heading)
                    .aria_label(title.clone())
                    .text_base()
                    .child(Label::new(title)),
            )
            .child(
                Button::new(NEW_ROUTINE_ID)
                    .small()
                    .label(NEW_ROUTINE_LABEL)
                    .track_focus(&self.new_focus)
                    .disabled(!connected)
                    .on_click({
                        let weak = cx.entity().downgrade();
                        move |_, window, cx| {
                            let _ =
                                weak.update(cx, |this, cx| this.open_form(Opener::New, window, cx));
                        }
                    }),
            )
            .child(self.mode_button(ViewMode::List, cx))
            .child(self.mode_button(ViewMode::Calendar, cx))
    }

    /// One of the switch's buttons, selected when it is the mode.
    fn mode_button(&self, mode: ViewMode, cx: &mut Context<Self>) -> impl IntoElement {
        let (id, label, focus) = match mode {
            ViewMode::List => (MODE_LIST_ID, LIST_LABEL, &self.mode_list_focus),
            ViewMode::Calendar => (MODE_CALENDAR_ID, CALENDAR_LABEL, &self.mode_calendar_focus),
        };
        let weak = cx.entity().downgrade();
        Button::new(id)
            .small()
            .label(label)
            .selected(self.mode == mode)
            .track_focus(focus)
            .on_click(move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.set_mode(mode, window, cx));
            })
    }

    /// What stands in the list's place while it holds no row.
    fn status(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let model = self.services.routines().read(cx).model();
        let (text, retry) = match (model.routines(), model.failure()) {
            (Some([]), _) => (EMPTY_TEXT, false),
            (Some(_), _) => return None,
            (None, Some(_)) => (READ_FAILED_TEXT, true),
            (None, None) => (READING_TEXT, false),
        };
        let weak = cx.entity().downgrade();
        Some(
            v_flex()
                .id(LIST_STATUS_ID)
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

    fn list(&self, rows: &[RoutineRowVm], cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let actions = RowActions {
            select: {
                let weak = weak.clone();
                Rc::new(move |id, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.select(id, cx));
                })
            },
            run_now: {
                let weak = weak.clone();
                Rc::new(move |id, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.select(id, cx);
                        this.run_now(id, RunFrom::Row, window, cx);
                    });
                })
            },
            set_enabled: Rc::new(move |id, enabled, _, cx| {
                let _ = weak.update(cx, |this, cx| this.set_enabled(id, enabled, cx));
            }),
        };
        let status = self.status(cx);
        v_flex()
            .id(LIST_ID)
            .role(Role::ListBox)
            .test_support()
            .aria_label(ROUTINES_NAME)
            .key_context(LIST_CONTEXT)
            .track_focus(&self.list_focus)
            .on_action(cx.listener(Self::on_previous))
            .on_action(cx.listener(Self::on_next))
            .on_action(cx.listener(Self::on_run_selected))
            .flex_none()
            .w(px(LIST_WIDTH))
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(self.paint(cx).border)
            .children(status)
            .children(rows.iter().map(|row| {
                routine_row(
                    row,
                    self.selected == Some(row.id),
                    self.toggling.contains(&row.id),
                    self.run_now_focus(row.id),
                    &actions,
                    self.paint(cx),
                )
            }))
    }

    fn detail(&self, row: Option<&RoutineRowVm>, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let schedule = row.and_then(|row| {
            let routine = self.services.routines().read(cx).model().routine(row.id)?;
            Some(schedule_text(
                routine.spec.schedule.as_ref(),
                routine.preset.as_ref(),
            ))
        });
        v_flex()
            .id(DETAIL_ID)
            .test_support()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_4()
            .gap_2()
            .when_some(row, |this, row| {
                let id = row.id;
                let toggling = self.toggling.contains(&id);
                let (run, pause) = (weak.clone(), weak.clone());
                let enabled = row.enabled;
                this.child(
                    div()
                        .id(DETAIL_LABEL_ID)
                        .test_support()
                        .role(Role::Heading)
                        .aria_label(row.label.clone())
                        .text_lg()
                        .child(Label::new(row.label.clone())),
                )
                .children(schedule.map(|schedule| {
                    div()
                        .id(DETAIL_SCHEDULE_ID)
                        .test_support()
                        .aria_label(schedule.clone())
                        .text_color(self.paint(cx).muted_foreground)
                        .child(Label::new(schedule))
                }))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new(DETAIL_RUN_NOW_ID)
                                .small()
                                .label(RUN_NOW_LABEL)
                                .track_focus(&self.detail_run_now)
                                .disabled(!row.can_run_now)
                                .on_click(move |_, window, cx| {
                                    let _ = run.update(cx, |this, cx| {
                                        this.run_now(id, RunFrom::Detail, window, cx);
                                    });
                                }),
                        )
                        .child(
                            Button::new(DETAIL_PAUSE_ID)
                                .small()
                                .label(if enabled { PAUSE_LABEL } else { RESUME_LABEL })
                                .track_focus(&self.detail_pause)
                                .disabled(row.greyed || toggling)
                                .on_click(move |_, _, cx| {
                                    let _ = pause
                                        .update(cx, |this, cx| this.set_enabled(id, !enabled, cx));
                                }),
                        )
                        .child(
                            Button::new(DETAIL_EDIT_ID)
                                .small()
                                .label(EDIT_LABEL)
                                .track_focus(&self.detail_edit)
                                .disabled(!row.can_edit)
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, window, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            this.open_form(Opener::Edit(id), window, cx);
                                        });
                                    }
                                }),
                        )
                        .child(
                            Button::new(DETAIL_DELETE_ID)
                                .small()
                                .label(DELETE_LABEL)
                                .track_focus(&self.detail_delete)
                                .disabled(row.greyed)
                                .on_click({
                                    let weak = weak.clone();
                                    move |_, window, cx| {
                                        let _ = weak
                                            .update(cx, |this, cx| this.ask_delete(id, window, cx));
                                    }
                                }),
                        ),
                )
                .children(self.work_part(id, cx))
                .child(self.history_part(id, cx))
            })
    }
}

impl RoutinesView {
    /// The selected routine's History.
    fn history_part(&self, id: RoutineId, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let (rows, more) = self.history_rows(id, cx);
        let actions = self.history_actions(cx);
        history(&rows, more, &self.cancel_said, &actions, self.paint(cx))
    }

    /// The selected routine's work line and its counted runs.
    fn work_part(&self, id: RoutineId, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let work = self.services.routines().read(cx).model().work(id)?.clone();
        let this_computer = self
            .services
            .meta
            .read(cx)
            .shown_runtime()
            .is_none_or(|runtime| {
                runtime.place == helmsmith_desktop_model::workspaces::Place::ThisComputer
            });
        let runtime = self.runtime_name(cx);
        let rows = {
            let agents = self.services.agents();
            let agents = agents.read(cx);
            let action = |run: &helmsmith_protocol::routine::WorkRun| {
                helmsmith_routines_model::work_vm::work_run_action(
                    run,
                    agents.has_agent(run.agent),
                    this_computer,
                    &runtime,
                )
            };
            let connection = self.services.connection.read(cx);
            work_rows(
                &work,
                &action,
                connection.now().to_utc(),
                &*connection.zone(),
            )
        };
        let watch = self.work.clone();
        let list_open = watch.read(cx).list_open();
        let history = self.history_actions(cx);
        let actions = WorkActions {
            toggle: {
                let watch = watch.downgrade();
                Rc::new(move |_, cx| {
                    let _ = watch.update(cx, |watch, cx| watch.toggle_list(cx));
                })
            },
            chat: history.chat,
            intent: history.intent,
            show: {
                let watch = watch.downgrade();
                Rc::new(move |agent, _, cx| {
                    let _ = watch.update(cx, |watch, cx| watch.show_worktree(agent, cx));
                })
            },
        };
        work_part(&work, &rows, list_open, &actions, self.paint(cx))
    }
}

impl RoutinesView {
    /// The view's colours, read through the center's region.
    fn paint(&self, cx: &App) -> crate::views::routines_paint::RoutinesPaint {
        crate::views::routines_paint::RoutinesPaint::of(&self.services, cx)
    }
}

impl Render for RoutinesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = self.services.connection.read(cx).connection() == Connection::Connected;
        let rows = self.rows(cx);
        let selected = self
            .selected
            .and_then(|id| rows.iter().find(|row| row.id == id))
            .cloned();
        v_flex()
            .id(ROUTINES_VIEW_ID)
            .test_support()
            .size_full()
            .bg(self.paint(cx).background)
            .text_color(self.paint(cx).foreground)
            .child(self.header(connected, cx))
            .when(!connected, |this| {
                this.child(
                    div()
                        .id(NOT_CONNECTED_ID)
                        .test_support()
                        .px_4()
                        .py_1()
                        .aria_label(NOT_CONNECTED_TEXT)
                        .text_sm()
                        .text_color(self.paint(cx).muted_foreground)
                        .child(Label::new(NOT_CONNECTED_TEXT)),
                )
            })
            .when_some(
                self.calendar
                    .clone()
                    .filter(|_| self.mode == ViewMode::Calendar),
                |this, calendar| this.child(h_flex().flex_1().min_h_0().w_full().child(calendar)),
            )
            .when(self.mode == ViewMode::List, |this| {
                this.child(self.body(&rows, selected.as_ref(), cx))
            })
    }
}

impl RoutinesView {
    /// The list beside the detail, the form or the preview.
    fn body(
        &self,
        rows: &[RoutineRowVm],
        selected: Option<&RoutineRowVm>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(self.list(rows, cx))
            .map(
                |this| match (self.preview().cloned(), self.form().cloned()) {
                    (Some(preview), _) => {
                        this.child(div().flex_1().min_w_0().h_full().child(preview))
                    }
                    (None, Some(form)) => this.child(div().flex_1().min_w_0().h_full().child(form)),
                    (None, None) => this.child(self.detail(selected, cx)),
                },
            )
    }
}

/// The element id of a routine's row.
pub fn routine_row_id(id: RoutineId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-row-{id}")))
}
