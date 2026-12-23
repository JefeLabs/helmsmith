//! How many of the selected routine's runs have work not yet pushed or
//! merged: the work line under the detail's buttons, the list of the
//! counted runs it opens, and the watch that reads them.
//!
//! The watch reads when a routine is selected while the view is open, then
//! once more after a trigger: [`WORK_REREAD_GAP`] after the last trigger and
//! no sooner than that after the last read began, never while one is out.
//! Triggers coalesce. They are only a run of the routine changing, an agent
//! of the last answer's or of a held run's closing, and such an agent's
//! turn ending: an agent's other updates are no trigger. Nothing is read
//! while the view is closed or the link is down.
//!
//! The log holds the routine's and agents' ids and the counts: never a
//! worktree's path.

use crate::views::routines_paint::RoutinesPaint;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, TestSupportExt as _, Window,
};
use helmsmith_desktop_model::times::{moment_text, LocalZone};
use helmsmith_protocol::ids::{AgentId, IntentId, RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{RoutineWork, WorkRun};
use helmsmith_routines_model::history_vm::{OPEN_CHAT_LABEL, OPEN_INTENT_LABEL, WORK_TIP_TEXT};
use helmsmith_routines_model::work_vm::{work_line, WorkAction, SHOW_WORKTREE_LABEL};

use crate::folder_show::FolderShow;
use crate::link::routines::RoutineCommandsOf;
use crate::link::CommandSource as _;
use crate::model::{Action, Connection};
use crate::routines::RoutinesAction;
use crate::shell_state::routines::RoutinesOf;
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::views::answered;
use crate::views::routines_view::ROUTINES_VIEW;
use helmsmith_agents_desktop::shell_state::agents::AgentsOf;

/// The least time after the last trigger, and after the last read began,
/// before a work read follows a trigger.
pub const WORK_REREAD_GAP: Duration = Duration::from_secs(5);

/// Element ids of the work line and its list.
pub const WORK_LINE_ID: &str = "routine-work";
pub const WORK_RUNS_ID: &str = "routine-work-runs";

fn named(kind: &str, run: RoutineRunId) -> ElementId {
    ElementId::Name(SharedString::from(format!("routine-work-{kind}-{run}")))
}

/// A counted run's row.
pub fn work_run_id(run: RoutineRunId) -> ElementId {
    named("run", run)
}

/// A counted run's Open chat.
pub fn work_chat_id(run: RoutineRunId) -> ElementId {
    named("chat", run)
}

/// A counted run's Open intent.
pub fn work_intent_id(run: RoutineRunId) -> ElementId {
    named("intent", run)
}

/// A counted run's Show worktree.
pub fn work_show_id(run: RoutineRunId) -> ElementId {
    named("show", run)
}

/// Where a counted run's worktree is, on another machine.
pub fn work_where_id(run: RoutineRunId) -> ElementId {
    named("where", run)
}

/// What a trigger is measured against: the routine's run changes, and each
/// agent's turns ended and whether it is open.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Measure {
    run_changes: u64,
    agents: HashMap<AgentId, (u64, bool)>,
}

impl Measure {
    /// Whether `now` holds a trigger since `self`: a run changed, an agent
    /// open then is closed now, or one's turn ended.
    fn triggered_by(&self, now: &Measure) -> bool {
        if now.run_changes > self.run_changes {
            return true;
        }
        self.agents.iter().any(|(agent, (turns, open))| {
            let (turns_now, open_now) = now.agents.get(agent).copied().unwrap_or((*turns, false));
            turns_now > *turns || (*open && !open_now)
        })
    }
}

/// Reads the selected routine's work; made by the Routines view.
pub struct WorkWatch {
    services: ShellServices,
    of: Option<RoutineId>,
    task: Option<Task<()>>,
    gap: Option<Task<()>>,
    last_start: Option<Instant>,
    last_trigger: Option<Instant>,
    /// A trigger waits for its read.
    wanted: bool,
    measured: Measure,
    /// The counted runs' list is open.
    list_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl WorkWatch {
    pub fn new(services: ShellServices, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&services.routines(), |this, _, cx| this.check(cx)),
            cx.observe(&services.agents(), |this, _, cx| this.check(cx)),
            cx.observe(&services.chrome, |this, _, cx| this.view_followed(cx)),
        ];
        Self {
            services,
            of: None,
            task: None,
            gap: None,
            last_start: None,
            last_trigger: None,
            wanted: false,
            measured: Measure::default(),
            list_open: false,
            _subscriptions: subscriptions,
        }
    }

    /// Whether the counted runs' list is open.
    pub fn list_open(&self) -> bool {
        self.list_open
    }

    /// Opens or closes the counted runs' list.
    pub fn toggle_list(&mut self, cx: &mut Context<Self>) {
        self.list_open = !self.list_open;
        cx.notify();
    }

    /// Routine `id` is selected (`None`: none is): its work is read now.
    pub fn select(&mut self, id: Option<RoutineId>, cx: &mut Context<Self>) {
        if self.of == id {
            return;
        }
        self.of = id;
        self.task = None;
        self.gap = None;
        self.wanted = false;
        self.list_open = false;
        self.measured = self.measure(cx);
        self.read_now(cx);
        cx.notify();
    }

    fn view_open(&self, cx: &App) -> bool {
        self.services.chrome.read(cx).full_view() == Some(ROUTINES_VIEW)
    }

    /// The view opened with a routine selected reads it; the view closed
    /// drops the read out and the wait.
    fn view_followed(&mut self, cx: &mut Context<Self>) {
        if self.view_open(cx) {
            if self.task.is_none() && self.of.is_some() && self.last_start.is_none() {
                self.read_now(cx);
            }
        } else {
            self.task = None;
            self.gap = None;
            self.last_start = None;
        }
    }

    /// The selected routine's run changes, and its agents' turns ended and
    /// whether they are open: those of the last answer's runs, and those
    /// whose intent is a held run's.
    fn measure(&self, cx: &App) -> Measure {
        let Some(id) = self.of else {
            return Measure::default();
        };
        let model = self.services.routines().read(cx).model();
        let agents = self.services.agents().read(cx);
        let mut ids: Vec<AgentId> = model
            .work(id)
            .map(|work| {
                work.waiting
                    .iter()
                    .chain(&work.unread)
                    .map(|run| run.agent)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(held) = model.runs(id) {
            for run in &held.runs {
                let Some(intent) = run.intent_id else {
                    continue;
                };
                ids.extend(
                    agents
                        .open_agents()
                        .iter()
                        .filter(|agent| agent.intent_id == Some(intent))
                        .map(|agent| agent.id),
                );
            }
        }
        let measured = ids
            .into_iter()
            .map(|agent| (agent, (agents.turns_ended(agent), agents.has_agent(agent))))
            .collect();
        Measure {
            run_changes: model.run_changes(id),
            agents: measured,
        }
    }

    /// A trigger since the last measure asks for a read after the gap.
    fn check(&mut self, cx: &mut Context<Self>) {
        let now = self.measure(cx);
        let triggered = self.measured.triggered_by(&now);
        self.measured = now;
        if triggered && self.of.is_some() {
            self.wanted = true;
            self.last_trigger = Some(cx.background_executor().now());
            self.schedule(cx);
        }
    }

    /// Waits out the gap after the last trigger and the last read's start,
    /// then reads; nothing while a read is out (its answer schedules again).
    fn schedule(&mut self, cx: &mut Context<Self>) {
        if self.task.is_some() || !self.wanted {
            return;
        }
        let executor = cx.background_executor().clone();
        let now = executor.now();
        let due = [self.last_trigger, self.last_start]
            .into_iter()
            .flatten()
            .map(|at| at + WORK_REREAD_GAP)
            .max()
            .unwrap_or(now);
        let timer = executor.timer(due.saturating_duration_since(now));
        self.gap = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.gap = None;
                if this.wanted {
                    this.read_now(cx);
                }
            });
        }));
    }

    /// Reads the selected routine's work now, when the view is open, the
    /// link is up and no read is out.
    fn read_now(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.of else {
            return;
        };
        if self.task.is_some() || !self.view_open(cx) {
            return;
        }
        let (command, timeout) = {
            let conn = self.services.connection.read(cx);
            if conn.connection() != Connection::Connected {
                return;
            }
            (
                conn.routine_commands()
                    .map(|commands| commands.routine_work(id)),
                conn.command_timeout(),
            )
        };
        let Some(command) = command else {
            return;
        };
        let executor = cx.background_executor().clone();
        self.wanted = false;
        self.gap = None;
        self.last_start = Some(executor.now());
        tracing::debug!(routine = %id, "a routine's work read");
        let timer = executor.timer(timeout);
        self.task = Some(cx.spawn(async move |this, cx| {
            let answer = answered(command, timer).await;
            let _ = this.update(cx, |this, cx| {
                this.task = None;
                match answer {
                    Some(Ok(work)) => {
                        tracing::debug!(
                            routine = %id,
                            waiting = work.waiting.len(),
                            unread = work.unread.len(),
                            more = work.more,
                            "a routine's work answered"
                        );
                        ShellDispatcher::dispatch(
                            &this.services,
                            Action::feature(RoutinesAction::WorkRead {
                                routine: id,
                                work: Some(work),
                            }),
                            cx,
                        );
                    }
                    Some(Err(error)) => {
                        tracing::warn!(routine = %id, error = %error.logged(), "a routine's work not read");
                    }
                    None => tracing::warn!(routine = %id, "a routine's work: no answer in time"),
                }
                this.measured = this.measure(cx);
                this.schedule(cx);
            });
        }));
    }

    /// Shows a closed run's worktree: its agent read, its folder shown
    /// through the port. The path is never logged.
    pub fn show_worktree(&mut self, agent: AgentId, cx: &mut Context<Self>) {
        let (command, timeout, folders) = {
            let conn = self.services.connection.read(cx);
            (
                conn.routine_commands()
                    .map(|commands| commands.run_agent(agent)),
                conn.command_timeout(),
                conn.given().get::<Rc<dyn FolderShow>>().cloned(),
            )
        };
        let (Some(command), Some(folders)) = (command, folders) else {
            tracing::debug!(agent = %agent, "work: no way to show a worktree");
            return;
        };
        tracing::debug!(agent = %agent, "work: show worktree");
        let timer = cx.background_executor().timer(timeout);
        cx.spawn(async move |_, cx| match answered(command, timer).await {
            Some(Ok(read)) => {
                cx.update(|cx| folders.show(&read.worktree_path, cx));
            }
            Some(Err(error)) => {
                tracing::warn!(agent = %agent, error = %error.logged(), "work: agent not read");
            }
            None => tracing::warn!(agent = %agent, "work: agent: no answer in time"),
        })
        .detach();
    }
}

/// A counted run's row, as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRowVm {
    pub run: RoutineRunId,
    pub when: String,
    pub intent: IntentId,
    pub action: WorkAction,
}

/// The counted runs' rows: the waiting ones, then the unread, each as
/// `action` opens it.
pub fn work_rows(
    work: &RoutineWork,
    action: &dyn Fn(&WorkRun) -> WorkAction,
    now: chrono::DateTime<chrono::Utc>,
    zone: &dyn LocalZone,
) -> Vec<WorkRowVm> {
    work.waiting
        .iter()
        .chain(&work.unread)
        .map(|run| WorkRowVm {
            run: run.run,
            when: moment_text(run.created_at, now, zone),
            intent: run.intent,
            action: action(run),
        })
        .collect()
}

/// What a press calls with `T`.
pub type OnWork<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// What the work line calls.
pub type OnToggle = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the work line and its rows call.
pub struct WorkActions {
    pub toggle: OnToggle,
    pub chat: OnWork<AgentId>,
    pub intent: OnWork<IntentId>,
    pub show: OnWork<AgentId>,
}

/// The work line, and the counted runs while its list is open; `None` with
/// nothing waiting and nothing unread.
pub fn work_part(
    work: &RoutineWork,
    rows: &[WorkRowVm],
    list_open: bool,
    actions: &WorkActions,
    paint: RoutinesPaint,
) -> Option<AnyElement> {
    let text = work_line(work)?;
    let toggle = actions.toggle.clone();
    Some(
        v_flex()
            .gap_1()
            .child(
                div()
                    .id(WORK_LINE_ID)
                    .test_support()
                    .role(Role::Button)
                    .aria_label(text.clone())
                    .aria_description(WORK_TIP_TEXT)
                    .cursor_pointer()
                    .text_sm()
                    .text_color(paint.warning)
                    .child(Label::new(text))
                    .on_click(move |_, window, cx| toggle(window, cx)),
            )
            .when(list_open, |this| {
                this.child(
                    v_flex()
                        .id(WORK_RUNS_ID)
                        .test_support()
                        .gap_1()
                        .children(rows.iter().map(|row| work_row(row, actions, paint))),
                )
            })
            .into_any_element(),
    )
}

fn work_row(row: &WorkRowVm, actions: &WorkActions, paint: RoutinesPaint) -> AnyElement {
    let id = row.run;
    let intent_id = row.intent;
    let intent = actions.intent.clone();
    let row_line = h_flex()
        .id(work_run_id(id))
        .test_support()
        .gap_2()
        .items_center()
        .text_xs()
        .child(Label::new(row.when.clone()).text_color(paint.muted_foreground));
    let row_line = match &row.action {
        WorkAction::OpenChat(agent) => {
            let (agent, chat) = (*agent, actions.chat.clone());
            row_line.child(
                Button::new(work_chat_id(id))
                    .xsmall()
                    .label(OPEN_CHAT_LABEL)
                    .on_click(move |_, window, cx| chat(agent, window, cx)),
            )
        }
        WorkAction::ShowWorktree(agent) => {
            let (agent, show) = (*agent, actions.show.clone());
            row_line.child(
                Button::new(work_show_id(id))
                    .xsmall()
                    .label(SHOW_WORKTREE_LABEL)
                    .on_click(move |_, window, cx| show(agent, window, cx)),
            )
        }
        WorkAction::ElsewhereText(text) => row_line.child(
            div()
                .id(work_where_id(id))
                .test_support()
                .aria_label(text.clone())
                .text_color(paint.muted_foreground)
                .child(Label::new(text.clone())),
        ),
    };
    row_line
        .child(
            Button::new(work_intent_id(id))
                .xsmall()
                .ghost()
                .label(OPEN_INTENT_LABEL)
                .on_click(move |_, window, cx| intent(intent_id, window, cx)),
        )
        .into_any_element()
}
