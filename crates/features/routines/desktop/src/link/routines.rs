//! The commands the app sends to the daemon about its routines: the list
//! read; a routine made, replaced, paused or resumed and deleted; a routine's
//! runs read, a run previewed, started and cancelled; runs-seen and a
//! routine seen; a schedule checked; and the calendar's week read.
//!
//! The commands tell the model nothing: the caller dispatches the answer it
//! wants kept, and the daemon's `routines_changed` and
//! `routine_run_updated` events carry every change after it. Nothing here
//! logs: a routine's label, prompt and schedule, a run's reason and a
//! preview's message are text the app does not control.

use std::rc::Rc;

use chrono::{DateTime, Utc};
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::ids::{AgentId, RoutineId, RoutineRunId};
use helmsmith_protocol::routine::{
    Routine, RoutineRun, RoutineRunsPage, RoutineWork, Routines, RunPreview, SaveRoutine,
    ScheduleCheck, ScheduleCheckRequest, ScheduleDays, ScheduleSpan,
};

use super::{CommandSource, DaemonLink, LinkError};

/// The commands about routines. [`DaemonLink`] is the production
/// implementation; headless tests inject a fake through
/// `ShellOptions::routine_commands`. The futures are `'static` and need not
/// be `Send`, as for every feature's commands.
pub trait RoutineCommands {
    /// Every routine, the flow types the daemon accepts and when it read them.
    fn routines(&self) -> LocalBoxFuture<'static, Result<Routines, LinkError>>;
    /// Makes a routine.
    fn create_routine(
        &self,
        save: SaveRoutine,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>>;
    /// Replaces routine `id` with `save`.
    fn update_routine(
        &self,
        id: RoutineId,
        save: SaveRoutine,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>>;
    /// Deletes routine `id`.
    fn delete_routine(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// Pauses (`false`) or resumes routine `id`.
    fn set_routine_enabled(
        &self,
        id: RoutineId,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>>;
    /// A page of routine `id`'s runs, newest first, before `before` when given.
    fn routine_runs(
        &self,
        id: RoutineId,
        before: Option<RoutineRunId>,
    ) -> LocalBoxFuture<'static, Result<RoutineRunsPage, LinkError>>;
    /// The runs that changed up to `until` (a list's `read_at`) no longer
    /// need the person.
    fn routine_runs_seen(
        &self,
        until: DateTime<Utc>,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// A person opened routine `id`.
    fn routine_seen(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<(), LinkError>>;
    /// A schedule's check, as a save would make it.
    fn check_routine_schedule(
        &self,
        req: ScheduleCheckRequest,
    ) -> LocalBoxFuture<'static, Result<ScheduleCheck, LinkError>>;
    /// What Run now would give routine `id`'s run; nothing is started.
    fn preview_run(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<RunPreview, LinkError>>;
    /// Runs routine `id` now, for a person.
    fn run_routine(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<RoutineRun, LinkError>>;
    /// Cancels run `run` of routine `id`, held or with its intent queued.
    fn cancel_routine_run(
        &self,
        id: RoutineId,
        run: RoutineRunId,
    ) -> LocalBoxFuture<'static, Result<RoutineRun, LinkError>>;
    /// Which of routine `id`'s runs have work not yet pushed or merged.
    fn routine_work(
        &self,
        id: RoutineId,
    ) -> LocalBoxFuture<'static, Result<RoutineWork, LinkError>>;
    /// A run's agent, open or closed: where its worktree is.
    fn run_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<Agent, LinkError>>;
    /// The calendar's week: the routines' due times, runs and day facts
    /// between `starts`, this computer's local day starts.
    fn schedule_span(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<ScheduleSpan, LinkError>>;
    /// The calendar's month: each day's facts between `starts`.
    fn schedule_days(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<ScheduleDays, LinkError>>;
}

/// The shell's access to [`RoutineCommands`]: what a connection, or the test
/// facade, gives a view to send them with.
pub trait RoutineCommandsOf: CommandSource {
    /// The commands about routines: the ones the shell was given, else the
    /// link's; `None` while there is neither.
    fn routine_commands(&self) -> Option<&dyn RoutineCommands> {
        match self.given().get::<Rc<dyn RoutineCommands>>() {
            Some(commands) => Some(commands.as_ref()),
            None => self.daemon_link().map(|link| link as &dyn RoutineCommands),
        }
    }
}

impl<T: CommandSource + ?Sized> RoutineCommandsOf for T {}

/// An answer that lacks the half asked for: the daemon answered, but not as
/// the app reads it.
fn lacks(half: &str) -> LinkError {
    LinkError::Client(helmsmith_client::ClientError::Decode {
        path: "/v1/routines/{id}/run".into(),
        message: format!("the answer has no {half}"),
    })
}

/// Each command is the client's call with its owned arguments, sent on the
/// link's runtime as the operations' commands are.
impl RoutineCommands for DaemonLink {
    fn routines(&self) -> LocalBoxFuture<'static, Result<Routines, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.routines().await?) })
            .boxed_local()
    }

    fn create_routine(
        &self,
        save: SaveRoutine,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.create_routine(&save).await?) })
            .boxed_local()
    }

    fn update_routine(
        &self,
        id: RoutineId,
        save: SaveRoutine,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.update_routine(id, &save).await?) })
            .boxed_local()
    }

    fn delete_routine(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.delete_routine(id).await?) })
            .boxed_local()
    }

    fn set_routine_enabled(
        &self,
        id: RoutineId,
        enabled: bool,
    ) -> LocalBoxFuture<'static, Result<Routine, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.set_routine_enabled(id, enabled).await?) })
            .boxed_local()
    }

    fn routine_runs(
        &self,
        id: RoutineId,
        before: Option<RoutineRunId>,
    ) -> LocalBoxFuture<'static, Result<RoutineRunsPage, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.routine_runs(id, before, None).await?) })
            .boxed_local()
    }

    fn routine_runs_seen(
        &self,
        until: DateTime<Utc>,
    ) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.routine_runs_seen(until).await?) })
            .boxed_local()
    }

    fn routine_seen(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<(), LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.routine_seen(id).await?) })
            .boxed_local()
    }

    fn check_routine_schedule(
        &self,
        req: ScheduleCheckRequest,
    ) -> LocalBoxFuture<'static, Result<ScheduleCheck, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.check_routine_schedule(&req).await?) })
            .boxed_local()
    }

    fn preview_run(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<RunPreview, LinkError>> {
        self.runner()
            .run(move |c, _| async move {
                c.run_routine(id, true)
                    .await?
                    .preview
                    .ok_or_else(|| lacks("preview"))
            })
            .boxed_local()
    }

    fn run_routine(&self, id: RoutineId) -> LocalBoxFuture<'static, Result<RoutineRun, LinkError>> {
        self.runner()
            .run(move |c, _| async move {
                c.run_routine(id, false)
                    .await?
                    .run
                    .ok_or_else(|| lacks("run"))
            })
            .boxed_local()
    }

    fn cancel_routine_run(
        &self,
        id: RoutineId,
        run: RoutineRunId,
    ) -> LocalBoxFuture<'static, Result<RoutineRun, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.cancel_routine_run(id, run).await?) })
            .boxed_local()
    }

    fn routine_work(
        &self,
        id: RoutineId,
    ) -> LocalBoxFuture<'static, Result<RoutineWork, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.routine_work(id).await?) })
            .boxed_local()
    }

    fn run_agent(&self, id: AgentId) -> LocalBoxFuture<'static, Result<Agent, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.get_agent(id).await?) })
            .boxed_local()
    }

    /// The week's JSON is read on the link's runtime: only the typed answer
    /// crosses to the UI thread.
    fn schedule_span(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<ScheduleSpan, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.routine_schedule(&starts).await?) })
            .boxed_local()
    }

    /// As [`RoutineCommands::schedule_span`], for the month's days.
    fn schedule_days(
        &self,
        starts: Vec<DateTime<Utc>>,
    ) -> LocalBoxFuture<'static, Result<ScheduleDays, LinkError>> {
        self.runner()
            .run(move |c, _| async move { Ok(c.routine_schedule_days(&starts).await?) })
            .boxed_local()
    }
}
