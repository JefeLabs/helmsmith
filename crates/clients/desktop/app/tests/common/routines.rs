//! The routines' fake commands ([`FakeRoutines`]) and the routines and runs
//! the whole-app tests of routines hold, with made-up names only.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use chrono::{DateTime, Utc};
use futures::channel::oneshot;
use futures::future::{FutureExt as _, LocalBoxFuture};
use helmsmith_client::ClientError;
use helmsmith_desktop_app::app::link::{LinkError, RoutineCommands};
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::{AgentId, RoutineId, RoutineRunId};
use helmsmith_protocol::intent::FlowTypeName;
use helmsmith_protocol::routine::{
    ChangedBy, NewRoutine, Routine, RoutineRun, RoutineRunsPage, RoutineWork, Routines, RunPreview,
    RunState, SaveRoutine, ScheduleCheck, ScheduleCheckRequest, ScheduleDays, ScheduleSpan,
    StartedBy,
};

/// The time `text` (RFC 3339) names.
pub fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|e| panic!("{text}: {e}"))
        .with_timezone(&Utc)
}

/// A routine's spec from JSON, as the daemon would read it.
pub fn spec(value: serde_json::Value) -> NewRoutine {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("not a routine: {e}"))
}

/// An on-demand Solo routine called `label`, made by the app, with nothing
/// to say.
pub fn routine(label: &str) -> Routine {
    Routine {
        id: RoutineId::new(),
        spec: spec(serde_json::json!({"label": label, "prompt": "Plan the day"})),
        enabled: true,
        newer: false,
        next_due_at: None,
        changed_by: ChangedBy::App,
        changed_outside_app: false,
        last_run: None,
        runs_need_you: 0,
        created_at: at("2027-01-10T08:00:00Z"),
        updated_at: at("2027-01-10T08:00:00Z"),
        preset: None,
    }
}

/// A run of `routine` in `state`, made (and changed) `when`.
pub fn run(routine: RoutineId, state: RunState, when: &str) -> RoutineRun {
    RoutineRun {
        id: RoutineRunId::new(),
        routine_id: routine,
        label: "Start of day".into(),
        flow_type: FlowTypeName::Solo,
        started_by: StartedBy::Schedule,
        automatic: true,
        state,
        due_at: Some(at(when)),
        started_at: None,
        first_missed: None,
        missed_count: 0,
        intent_id: None,
        flow_run_id: None,
        flow_revision: None,
        goal_id: None,
        message_id: None,
        record_count: 0,
        left_out: 0,
        reason_code: None,
        reason: None,
        created_at: at(when),
        updated_at: at(when),
    }
}

/// `routines` as a list read at `read_at` that accepts Solo.
pub fn listing(routines: Vec<Routine>, read_at: &str) -> Routines {
    Routines {
        routines,
        flow_types: vec![FlowTypeName::Solo],
        read_at: at(read_at),
    }
}

/// One routine command, as the app sent it.
#[derive(Debug, Clone, PartialEq)]
pub enum RoutineCommand {
    Routines,
    Create(SaveRoutine),
    Update(RoutineId, SaveRoutine),
    Delete(RoutineId),
    Enabled(RoutineId, bool),
    Runs(RoutineId, Option<RoutineRunId>),
    RunsSeen(DateTime<Utc>),
    Seen(RoutineId),
    Check(ScheduleCheckRequest),
    Preview(RoutineId),
    Run(RoutineId),
    Cancel(RoutineId, RoutineRunId),
    Work(RoutineId),
    RunAgent(AgentId),
    ScheduleSpan { starts: Vec<DateTime<Utc>> },
    ScheduleDays { starts: Vec<DateTime<Utc>> },
}

type Q<T> = RefCell<VecDeque<Result<T, LinkError>>>;

/// The answers queued for each kind of command, the routines the fake
/// lists when none is queued, the commands sent and those held back.
#[derive(Default)]
struct Inner {
    sent: RefCell<Vec<RoutineCommand>>,
    /// What `routines()` answers when nothing is queued for it.
    list: RefCell<Option<Routines>>,
    lists: Q<Routines>,
    routine: Q<Routine>,
    delete: Q<()>,
    runs: Q<RoutineRunsPage>,
    seen: Q<()>,
    check: Q<ScheduleCheck>,
    preview: Q<RunPreview>,
    run: Q<RoutineRun>,
    cancel: Q<RoutineRun>,
    /// What `routine_work` answers when nothing is queued for it.
    work_now: RefCell<Option<RoutineWork>>,
    work: Q<RoutineWork>,
    agents: Q<Agent>,
    /// What `schedule_span` answers when nothing is queued for it.
    span_now: RefCell<Option<ScheduleSpan>>,
    spans: Q<ScheduleSpan>,
    /// What `schedule_days` answers when nothing is queued for it.
    days_now: RefCell<Option<ScheduleDays>>,
    days: Q<ScheduleDays>,
    held: Cell<bool>,
    pending: RefCell<Vec<Box<dyn FnOnce()>>>,
}

/// Records each command and answers it from its queue, in order; with none
/// queued, the list it holds, an empty page or `Ok` for runs-seen and seen,
/// else a refusal. While it holds answers a command waits until
/// [`release`](Self::release). A clone shares everything.
#[derive(Clone, Default)]
pub struct FakeRoutines {
    inner: Rc<Inner>,
}

/// The daemon's refusal with this status, code and message.
pub fn api_error(status: u16, code: &str, message: &str) -> LinkError {
    LinkError::Client(ClientError::Api {
        status,
        code: code.to_owned(),
        message: message.to_owned(),
    })
}

fn pop<T>(queue: &Q<T>) -> Option<Result<T, LinkError>> {
    queue.borrow_mut().pop_front()
}

fn unanswered<T>() -> Result<T, LinkError> {
    Err(api_error(500, "internal", "no answer queued"))
}

impl FakeRoutines {
    /// The fake listing `routines`, read at `read_at`, until told otherwise.
    pub fn listing(routines: Vec<Routine>, read_at: &str) -> Self {
        let fake = Self::default();
        fake.set_list(listing(routines, read_at));
        fake
    }

    /// What `routines()` answers from now on, when nothing is queued.
    pub fn set_list(&self, list: Routines) {
        *self.inner.list.borrow_mut() = Some(list);
    }

    pub fn answer_list(&self, answer: Result<Routines, LinkError>) {
        self.inner.lists.borrow_mut().push_back(answer);
    }

    pub fn answer_routine(&self, answer: Result<Routine, LinkError>) {
        self.inner.routine.borrow_mut().push_back(answer);
    }

    pub fn answer_delete(&self, answer: Result<(), LinkError>) {
        self.inner.delete.borrow_mut().push_back(answer);
    }

    pub fn answer_runs(&self, answer: Result<RoutineRunsPage, LinkError>) {
        self.inner.runs.borrow_mut().push_back(answer);
    }

    pub fn answer_seen(&self, answer: Result<(), LinkError>) {
        self.inner.seen.borrow_mut().push_back(answer);
    }

    pub fn answer_check(&self, answer: Result<ScheduleCheck, LinkError>) {
        self.inner.check.borrow_mut().push_back(answer);
    }

    pub fn answer_preview(&self, answer: Result<RunPreview, LinkError>) {
        self.inner.preview.borrow_mut().push_back(answer);
    }

    pub fn answer_run(&self, answer: Result<RoutineRun, LinkError>) {
        self.inner.run.borrow_mut().push_back(answer);
    }

    pub fn answer_cancel(&self, answer: Result<RoutineRun, LinkError>) {
        self.inner.cancel.borrow_mut().push_back(answer);
    }

    /// What `routine_work` answers from now on, when nothing is queued.
    pub fn set_work(&self, work: RoutineWork) {
        *self.inner.work_now.borrow_mut() = Some(work);
    }

    pub fn answer_work(&self, answer: Result<RoutineWork, LinkError>) {
        self.inner.work.borrow_mut().push_back(answer);
    }

    pub fn answer_agent(&self, answer: Result<Agent, LinkError>) {
        self.inner.agents.borrow_mut().push_back(answer);
    }

    /// What `schedule_span` answers from now on, when nothing is queued.
    pub fn set_span(&self, span: ScheduleSpan) {
        *self.inner.span_now.borrow_mut() = Some(span);
    }

    pub fn answer_span(&self, answer: Result<ScheduleSpan, LinkError>) {
        self.inner.spans.borrow_mut().push_back(answer);
    }

    /// What `schedule_days` answers from now on, when nothing is queued.
    pub fn set_days(&self, days: ScheduleDays) {
        *self.inner.days_now.borrow_mut() = Some(days);
    }

    pub fn answer_days(&self, answer: Result<ScheduleDays, LinkError>) {
        self.inner.days.borrow_mut().push_back(answer);
    }

    /// Answers the command held at `index` (in the order held), and keeps
    /// the hold.
    pub fn release_at(&self, index: usize) {
        let answer = {
            let mut pending = self.inner.pending.borrow_mut();
            (index < pending.len()).then(|| pending.remove(index))
        };
        if let Some(answer) = answer {
            answer();
        }
    }

    /// How many commands wait for their answer.
    pub fn held(&self) -> usize {
        self.inner.pending.borrow().len()
    }

    /// From now on a command waits until [`release`](Self::release).
    pub fn hold_answers(&self) {
        self.inner.held.set(true);
    }

    /// Ends the hold: each command held takes its answer, in order.
    pub fn release(&self) {
        self.inner.held.set(false);
        let waiting = std::mem::take(&mut *self.inner.pending.borrow_mut());
        for answer in waiting {
            answer();
        }
    }

    /// Answers the command held last, and keeps the hold.
    pub fn release_last(&self) {
        let last = self.inner.pending.borrow_mut().pop();
        if let Some(answer) = last {
            answer();
        }
    }

    /// The commands sent so far, in order.
    pub fn sent(&self) -> Vec<RoutineCommand> {
        self.inner.sent.borrow().clone()
    }

    /// How many commands `matches` sent so far.
    pub fn count(&self, matches: impl Fn(&RoutineCommand) -> bool) -> usize {
        self.inner
            .sent
            .borrow()
            .iter()
            .filter(|c| matches(c))
            .count()
    }

    fn reply<T: 'static>(
        &self,
        command: RoutineCommand,
        answer: impl FnOnce(&Inner) -> Result<T, LinkError> + 'static,
    ) -> LocalBoxFuture<'static, Result<T, LinkError>> {
        self.inner.sent.borrow_mut().push(command);
        if !self.inner.held.get() {
            let answered = answer(&self.inner);
            return async move { answered }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        self.inner.pending.borrow_mut().push(Box::new(move || {
            let _ = tx.send(answer(&inner));
        }));
        async move { rx.await.unwrap_or(Err(LinkError::Stopped)) }.boxed_local()
    }
}

impl RoutineCommands for FakeRoutines {
    fn routines(&self) -> LocalBoxFuture<'static, Result<Routines, LinkError>> {
        self.reply(RoutineCommand::Routines, |i| {
            pop(&i.lists).unwrap_or_else(|| i.list.borrow().clone().ok_or(LinkError::NotConnected))
        })
    }

    fn create_routine(
        &self,
        save: SaveRoutine,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>> {
        self.reply(RoutineCommand::Create(save), |i| {
            pop(&i.routine).unwrap_or_else(unanswered)
        })
    }

    fn update_routine(
        &self,
        id: RoutineId,
        save: SaveRoutine,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>> {
        self.reply(RoutineCommand::Update(id, save), |i| {
            pop(&i.routine).unwrap_or_else(unanswered)
        })
    }

    fn delete_routine(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.reply(RoutineCommand::Delete(id), |i| {
            pop(&i.delete).unwrap_or(Ok(()))
        })
    }

    fn set_routine_enabled(
        &self,
        id: RoutineId,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>> {
        self.reply(RoutineCommand::Enabled(id, enabled), |i| {
            pop(&i.routine).unwrap_or_else(unanswered)
        })
    }

    fn routine_runs(
        &self,
        id: RoutineId,
        before: Option<RoutineRunId>,
    ) -> LocalBoxFuture<'static, Result<RoutineRunsPage, LinkError>> {
        self.reply(RoutineCommand::Runs(id, before), |i| {
            pop(&i.runs).unwrap_or(Ok(RoutineRunsPage {
                runs: Vec::new(),
                more: false,
            }))
        })
    }

    fn routine_runs_seen(
        &self,
        until: DateTime<Utc>,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.reply(RoutineCommand::RunsSeen(until), |i| {
            pop(&i.seen).unwrap_or(Ok(()))
        })
    }

    fn routine_seen(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.reply(RoutineCommand::Seen(id), |i| pop(&i.seen).unwrap_or(Ok(())))
    }

    fn check_routine_schedule(
        &self,
        req: ScheduleCheckRequest,
    ) -> LocalBoxFuture<'static, Result<ScheduleCheck, LinkError>> {
        self.reply(RoutineCommand::Check(req), |i| {
            pop(&i.check).unwrap_or_else(unanswered)
        })
    }

    fn preview_run(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<RunPreview, LinkError>> {
        self.reply(RoutineCommand::Preview(id), |i| {
            pop(&i.preview).unwrap_or_else(unanswered)
        })
    }

    fn run_routine(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<RoutineRun, LinkError>> {
        self.reply(RoutineCommand::Run(id), |i| {
            pop(&i.run).unwrap_or_else(unanswered)
        })
    }

    fn cancel_routine_run(
        &self,
        id: RoutineId,
        run: RoutineRunId,
    ) -> LocalBoxFuture<'static, Result<RoutineRun, LinkError>> {
        self.reply(RoutineCommand::Cancel(id, run), |i| {
            pop(&i.cancel).unwrap_or_else(unanswered)
        })
    }

    fn routine_work(
        &self,
        id: RoutineId,
    ) -> LocalBoxFuture<'static, Result<RoutineWork, LinkError>> {
        self.reply(RoutineCommand::Work(id), |i| {
            pop(&i.work).unwrap_or_else(|| {
                Ok(i.work_now.borrow().clone().unwrap_or(RoutineWork {
                    waiting: Vec::new(),
                    unread: Vec::new(),
                    looked_at: 0,
                    more: false,
                }))
            })
        })
    }

    fn run_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.reply(RoutineCommand::RunAgent(id), |i| {
            pop(&i.agents).unwrap_or_else(unanswered)
        })
    }

    /// With nothing queued, the span set, re-dated to the starts asked; a
    /// span with no time in it, else.
    fn schedule_span(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<ScheduleSpan, LinkError>> {
        let asked = starts.clone();
        self.reply(RoutineCommand::ScheduleSpan { starts }, move |i| {
            pop(&i.spans).unwrap_or_else(|| {
                let mut span = i
                    .span_now
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| empty_span(&[]));
                if span.starts.is_empty() {
                    let dated = empty_span(&asked);
                    span.starts = dated.starts;
                    span.days = dated.days;
                }
                Ok(span)
            })
        })
    }

    /// With nothing queued, the days set, or empty days, for the starts
    /// asked.
    fn schedule_days(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<ScheduleDays, LinkError>> {
        let asked = starts.clone();
        self.reply(RoutineCommand::ScheduleDays { starts }, move |i| {
            pop(&i.days).unwrap_or_else(|| {
                Ok(i.days_now
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| empty_days(&asked)))
            })
        })
    }
}

/// A month's answer for `starts` with nothing in it: every day counted.
pub fn empty_days(starts: &[DateTime<Utc>]) -> ScheduleDays {
    let span = empty_span(starts);
    ScheduleDays {
        starts: span.starts,
        days: span.days,
        cut: None,
    }
}

/// A week's answer for `starts` with nothing in it: every day counted.
pub fn empty_span(starts: &[DateTime<Utc>]) -> ScheduleSpan {
    ScheduleSpan {
        starts: starts.to_vec(),
        due: Vec::new(),
        runs: Vec::new(),
        missed: Vec::new(),
        queued: Vec::new(),
        days: vec![
            helmsmith_protocol::routine::DayFacts {
                complete: true,
                ..Default::default()
            };
            starts.len().saturating_sub(1)
        ],
        cut: None,
    }
}

/// Studio's id, in the helpers' lists.
pub const STUDIO_ID: &str = "7c0e6c1e-6f0b-4c53-9d0b-1f6f0f5e2a11";
/// Build box's runtime id, in the helpers' lists.
pub const BUILD_BOX_ID: &str = "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e";

/// Studio, loaded from a scratch file: "Laptop" on this computer, then
/// "build box" (ssh). The list, Studio's id, Laptop's runtime id and build
/// box's.
pub fn studio_with_laptop() -> (
    helmsmith_desktop_app::app::workspaces::WorkspaceList,
    helmsmith_desktop_app::app::workspaces::WorkspaceId,
    helmsmith_desktop_app::app::workspaces::RuntimeId,
    helmsmith_desktop_app::app::workspaces::RuntimeId,
) {
    use helmsmith_desktop_app::app::workspaces::{
        RuntimeId, WorkspaceId, WorkspacesStore, WORKSPACES_FILE,
    };
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch app home: {e}"));
    let build_box = serde_json::json!({"id": BUILD_BOX_ID, "name": "build box", "kind": "ssh",
        "destination": "build@box.example", "port": null, "home": "~/.helmsmith/runtime",
        "data_path": "auto", "https_port": 7443, "https_listen": "0.0.0.0",
        "https_address": null});
    let file = serde_json::json!({"version": 1, "last_opened": null, "workspaces": [
        {"id": STUDIO_ID, "name": "Studio", "runtime": {"kind": "local", "name": "Laptop"},
            "more_runtimes": [build_box]},
    ]});
    std::fs::write(home.path().join(WORKSPACES_FILE), file.to_string())
        .unwrap_or_else(|e| panic!("write the list: {e}"));
    let loaded = WorkspacesStore::new(home.path()).load();
    let studio =
        WorkspaceId::parse(STUDIO_ID).unwrap_or_else(|| panic!("{STUDIO_ID} is a Workspace id"));
    let build_box =
        RuntimeId::parse(BUILD_BOX_ID).unwrap_or_else(|| panic!("{BUILD_BOX_ID} is a runtime id"));
    let laptop = RuntimeId::of_workspace(&studio);
    (loaded.list, studio, laptop, build_box)
}

/// The Routines view's id.
pub const ROUTINES: &str = "routines";

/// Opens routine `id`'s page by its card.
pub fn open_routine(
    cx: &mut gpui_kit::TestAppContext,
    window: gpui_kit::WindowHandle<gpui_kit::base::Root>,
    id: RoutineId,
) {
    let card =
        helmsmith_desktop_app::app::views::full_view_frame::ids::card_id(ROUTINES, &id.to_string());
    super::steps::click(cx, window, card);
}

/// Opens New routine's form by the add card, going back to the cards first
/// when a routine's page shows.
pub fn new_routine(
    cx: &mut gpui_kit::TestAppContext,
    window: gpui_kit::WindowHandle<gpui_kit::base::Root>,
) {
    use gpui_kit::test::TestWindowExt as _;
    use helmsmith_desktop_app::app::views::full_view_frame::ids::{add_card_id, back_id, crumb_id};
    let on_page = |cx: &mut gpui_kit::TestAppContext, id: gpui_kit::ElementId| {
        super::steps::with_window(cx, window, |window, _| window.try_find(id).is_some())
    };
    for back in [crumb_id(ROUTINES), back_id(ROUTINES)] {
        if on_page(cx, back.clone()) {
            super::steps::click(cx, window, back);
            break;
        }
    }
    super::steps::click(cx, window, add_card_id(ROUTINES));
}

/// The routine the list showed first by itself: the first by label (ASCII
/// case ignored, then id).
pub fn first_by_label(routines: &[Routine]) -> Option<RoutineId> {
    routines
        .iter()
        .min_by_key(|r| (r.spec.label.to_ascii_lowercase(), r.id))
        .map(|r| r.id)
}

/// Where the Routines view is: open, and on its page (else its cards).
pub fn routines_at(
    cx: &gpui_kit::TestAppContext,
    shell: &gpui_kit::Entity<helmsmith_desktop_app::app::shell::Shell>,
) -> (bool, bool) {
    let chrome = shell.read_with(cx, |shell, _| shell.services().chrome.clone());
    chrome.read_with(cx, |chrome, _| {
        let open = chrome.full_view() == Some(ROUTINES);
        (
            open,
            open && chrome.full_view_at()
                == helmsmith_desktop_app::app::shell_state::FullViewAt::Page,
        )
    })
}

/// Opens the Routines view by its button, then the page of the routine
/// under the cards' cursor (the first by label), as the view once showed it
/// by itself; with no routine, the cards alone.
pub fn open_first(
    cx: &mut gpui_kit::TestAppContext,
    window: gpui_kit::WindowHandle<gpui_kit::base::Root>,
    shell: &gpui_kit::Entity<helmsmith_desktop_app::app::shell::Shell>,
) {
    use gpui_kit::test::TestWindowExt as _;
    super::steps::click(cx, window, "full-view-routines");
    let cursor = shell
        .read_with(cx, |shell, _| shell.full_view_frame(ROUTINES))
        .map(|frame| frame.read_with(cx, |frame, _| frame.cursor()));
    if cursor.is_some_and(|at| at > 0) {
        super::steps::with_window(cx, window, |window, cx| window.press("enter", cx));
        super::steps::frame(cx, window);
    }
}
