//! The routines' wire types: a routine as it is saved and listed, its runs
//! and their reasons, the schedule's check and its presets.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::{AgentProgram, Effort, Isolation};
use crate::ids::{AgentId, FlowRunId, IntentId, MessageId, RepoId, RoutineId, RoutineRunId};
use crate::intent::{FlowType, FlowTypeName, IntentKind};
use crate::prompt_operation::CapSetting;

/// The most routines a daemon keeps.
pub const MAX_ROUTINES: usize = 100;
/// A label's most characters, after trimming.
pub const LABEL_MAX: usize = 80;
/// A prompt's most bytes: 32 KiB.
pub const PROMPT_MAX_BYTES: usize = 32 * 1024;
/// A schedule's most lines.
pub const MAX_TIMES: usize = 8;
/// The fewest minutes between two due times.
pub const MIN_SPACING_MINUTES: i64 = 15;
/// A due time found no more than this many seconds after it is on time.
pub const ON_TIME_GRACE_SECONDS: i64 = 120;
/// A catch-up is made only for a missed time under this many hours old…
pub const CATCH_UP_WITHIN_HOURS: i64 = 12;
/// …and only when the next due time is at least this many hours away.
pub const CATCH_UP_CLEAR_HOURS: i64 = 1;
/// A held run is bound by this many hours after its due time, or the
/// routine's next due time, whichever is first.
pub const HELD_BOUND_HOURS: i64 = 12;
/// How far the next due time is looked for, and how far back a missed span
/// is walked, in calendar years.
pub const NEVER_RUNS_YEARS: i32 = 5;
/// A routine's own cap when it is `"default"`.
pub const DEFAULT_RUNS_A_DAY: u32 = 24;
/// The highest cap a routine may set.
pub const MAX_RUNS_A_DAY: u32 = 50;
/// How many runs' agents a routine keeps open by default.
pub const DEFAULT_KEEP_RUNS: u32 = 5;
/// The most runs' agents a routine keeps open.
pub const MAX_KEEP_RUNS: u32 = 50;
/// A history page's runs when `limit` is not given.
pub const RUNS_PAGE_DEFAULT: u32 = 50;
/// A history page's most runs.
pub const RUNS_PAGE_MAX: u32 = 200;
/// How long a deleted routine's runs are kept, in days.
pub const DELETED_RUNS_KEPT_DAYS: i64 = 30;

fn task_kind() -> IntentKind {
    IntentKind::Task
}

fn default_keep_runs() -> u32 {
    DEFAULT_KEEP_RUNS
}

/// A routine as `POST` and `PUT` take it, and as it is stored. A key that is
/// not here is refused. Pausing is not in it: that is its own route.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NewRoutine {
    /// 1 to 80 characters, one line; unique on its daemon, case ignored.
    pub label: String,
    /// What its runs are asked, at most 32 KiB. `{now}` and `{last_run}` are
    /// filled in at the run; every other brace is text.
    pub prompt: String,
    /// How a run is done; Solo by default.
    #[serde(default)]
    pub flow_type: FlowType,
    /// When it runs; none: on demand only.
    #[serde(default)]
    pub schedule: Option<RoutineSchedule>,
    /// The repository its runs work in; a schedule needs one.
    #[serde(default)]
    pub repository: Option<RepoId>,
    /// The other repositories its runs' intents name.
    #[serde(default)]
    pub more_repositories: Vec<RepoId>,
    /// The kind of its runs' intents; a task by default.
    #[serde(default = "task_kind")]
    pub kind: IntentKind,
    /// None: the daemon's default program, read at each run.
    #[serde(default)]
    pub program: Option<AgentProgram>,
    /// A model of `program`'s; needs a program.
    #[serde(default)]
    pub model: Option<String>,
    /// A thinking level of `program`'s; needs a program.
    #[serde(default)]
    pub effort: Option<Effort>,
    /// A role for its runs' agents; refused until roles are enforced.
    #[serde(default)]
    pub role: Option<String>,
    /// The routine's own runs a day: `"default"` (24), `{"limit": n}` with n
    /// from 1 to 50, or `"no_limit"`. The daemon's 50 a day always apply.
    #[serde(default)]
    pub runs_a_day: CapSetting,
    /// How many of its last runs keep their agents open: 0 to 50, 5 by
    /// default.
    #[serde(default = "default_keep_runs")]
    pub keep_runs: u32,
}

/// Its flow type only: a routine's label and prompt never reach a log.
impl fmt::Debug for NewRoutine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewRoutine")
            .field("flow_type", &self.flow_type.name())
            .finish_non_exhaustive()
    }
}

/// When a routine runs: five-field cron lines read in a time zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RoutineSchedule {
    /// An IANA zone name, as the daemon's zone data spells it.
    pub zone: String,
    /// 1 to 8 lines: minute, hour, day of month, month, day of week.
    pub times: Vec<String>,
    /// What happens to due times missed while the daemon was down or asleep.
    #[serde(default)]
    pub missed: MissedRuns,
}

/// What a routine does about the due times it missed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MissedRuns {
    /// One catch-up, when the last missed time is recent and the next is not
    /// close.
    #[default]
    Once,
    /// None.
    Skip,
}

/// `POST /v1/routines` and `PUT /v1/routines/{id}`: the routine, and who
/// saved it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SaveRoutine {
    pub routine: NewRoutine,
    #[serde(default)]
    pub by: ChangedBy,
}

/// Who saved a routine last, as the client says: a hint for the person, not
/// a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ChangedBy {
    App,
    #[default]
    Api,
}

/// A routine as `GET /v1/routines` lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Routine {
    pub id: RoutineId,
    pub spec: NewRoutine,
    /// False while paused.
    pub enabled: bool,
    /// Made by a newer Helmsmith: never fired and never edited here; pausing,
    /// resuming and deleting are allowed.
    pub newer: bool,
    /// None: on demand only, paused, or newer.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub next_due_at: Option<DateTime<Utc>>,
    pub changed_by: ChangedBy,
    /// Saved through the API since a person last opened it.
    pub changed_outside_app: bool,
    pub last_run: Option<RoutineRun>,
    /// Its runs since History was last opened that need a person.
    pub runs_need_you: u32,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub updated_at: DateTime<Utc>,
    /// The form's preset the daemon reads in `spec.schedule`'s lines, as a
    /// schedule check reads them; None for lines no preset says, for none,
    /// and for a newer routine's.
    pub preset: Option<SchedulePreset>,
}

/// The most runs a work read looks at: the newest `started` runs with an
/// agent, after the runs left out (a plain folder's, a working agent's).
pub const WORK_RUNS_MAX: usize = 50;

/// `GET /v1/routines/{id}/work`: which of a routine's runs have work not yet
/// pushed or merged in their copies. Ids, times and counts only: never a
/// path, a branch or a file name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoutineWork {
    /// Newest first.
    pub waiting: Vec<WorkRun>,
    /// Runs a copy of which could not be read, or not by the read's deadline.
    pub unread: Vec<WorkRun>,
    pub looked_at: u32,
    /// More runs were left past [`WORK_RUNS_MAX`]: the counts are "at least".
    pub more: bool,
}

/// One run a work read counted, with what the app needs to open it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkRun {
    pub run: RoutineRunId,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    pub intent: IntentId,
    pub agent: AgentId,
    /// Its agent is not closed.
    pub agent_open: bool,
}

/// `GET /v1/routines`: every routine, and the flow types this daemon accepts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Routines {
    pub routines: Vec<Routine>,
    pub flow_types: Vec<FlowTypeName>,
    /// The daemon's clock just before it read the routines.
    /// `POST /v1/routines/runs-seen` with this `until` clears what this
    /// answer counted, and nothing that changed after it.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub read_at: DateTime<Utc>,
}

/// Where a run of a routine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Claimed, its intent or message being made.
    Starting,
    /// Waiting for the gate to let it start.
    Held,
    Started,
    /// Not started, for a reason a person may act on.
    Skipped,
    NotRun,
    /// Due times that passed while nothing could run them: one row with
    /// their count.
    Missed,
    Failed,
}

/// Who or what started a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StartedBy {
    Person,
    Schedule,
    /// The one run made for due times that were missed.
    CatchUp,
}

/// Why a run did not start, or was missed: a fixed code with its sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RunReason {
    RunsNotBuilt,
    NotRunning,
    Asleep,
    Late,
    StoppedWhileStarting,
    HeldTooLong,
    RoutineDeleted,
    FolderYours,
    FolderRoutine,
    LastRunWorking,
    LastRunQueued,
    LastRunWaiting,
    RoutineCap,
    DaemonCeiling,
    ProgramHeld,
    LimitsHold,
    AtOnce,
    AlertWaits,
    QueueLimit,
    QueueWaits,
    CatchingUp,
    Cancelled,
    RepositoryGone,
    IntentNotMade,
    SendRefused,
    LastRunNotResolved,
    QueuedTooLong,
    RoutinePaused,
    RoutineChanged,
    CouldNotStart,
}

impl RunReason {
    /// Every reason.
    pub const ALL: [RunReason; 30] = [
        RunReason::RunsNotBuilt,
        RunReason::NotRunning,
        RunReason::Asleep,
        RunReason::Late,
        RunReason::StoppedWhileStarting,
        RunReason::HeldTooLong,
        RunReason::RoutineDeleted,
        RunReason::FolderYours,
        RunReason::FolderRoutine,
        RunReason::LastRunWorking,
        RunReason::LastRunQueued,
        RunReason::LastRunWaiting,
        RunReason::RoutineCap,
        RunReason::DaemonCeiling,
        RunReason::ProgramHeld,
        RunReason::LimitsHold,
        RunReason::AtOnce,
        RunReason::AlertWaits,
        RunReason::QueueLimit,
        RunReason::QueueWaits,
        RunReason::CatchingUp,
        RunReason::Cancelled,
        RunReason::RepositoryGone,
        RunReason::IntentNotMade,
        RunReason::SendRefused,
        RunReason::LastRunNotResolved,
        RunReason::QueuedTooLong,
        RunReason::RoutinePaused,
        RunReason::RoutineChanged,
        RunReason::CouldNotStart,
    ];

    /// The code on the wire and in a log line.
    pub fn as_str(self) -> &'static str {
        match self {
            RunReason::RunsNotBuilt => "runs_not_built",
            RunReason::NotRunning => "not_running",
            RunReason::Asleep => "asleep",
            RunReason::Late => "late",
            RunReason::StoppedWhileStarting => "stopped_while_starting",
            RunReason::HeldTooLong => "held_too_long",
            RunReason::RoutineDeleted => "routine_deleted",
            RunReason::FolderYours => "folder_yours",
            RunReason::FolderRoutine => "folder_routine",
            RunReason::LastRunWorking => "last_run_working",
            RunReason::LastRunQueued => "last_run_queued",
            RunReason::LastRunWaiting => "last_run_waiting",
            RunReason::RoutineCap => "routine_cap",
            RunReason::DaemonCeiling => "daemon_ceiling",
            RunReason::ProgramHeld => "program_held",
            RunReason::LimitsHold => "limits_hold",
            RunReason::AtOnce => "at_once",
            RunReason::AlertWaits => "alert_waits",
            RunReason::QueueLimit => "queue_limit",
            RunReason::QueueWaits => "queue_waits",
            RunReason::CatchingUp => "catching_up",
            RunReason::Cancelled => "cancelled",
            RunReason::RepositoryGone => "repository_gone",
            RunReason::IntentNotMade => "intent_not_made",
            RunReason::SendRefused => "send_refused",
            RunReason::LastRunNotResolved => "last_run_not_resolved",
            RunReason::QueuedTooLong => "queued_too_long",
            RunReason::RoutinePaused => "routine_paused",
            RunReason::RoutineChanged => "routine_changed",
            RunReason::CouldNotStart => "could_not_start",
        }
    }

    /// The reason for its code, read back; `None` for a code this build does
    /// not know.
    pub fn from_code(code: &str) -> Option<RunReason> {
        RunReason::ALL.into_iter().find(|r| r.as_str() == code)
    }

    /// The sentence a run's `reason` holds. A held run that waited too long
    /// keeps its own sentence; this one is said only when it had none. For a
    /// reason whose words are the check's own (a cap's count, a hold's
    /// words), the row holds those, and this is said only when it has none.
    pub fn sentence(self) -> &'static str {
        match self {
            RunReason::RunsNotBuilt => {
                "This Helmsmith records due times but does not run routines yet."
            }
            RunReason::NotRunning => "Helmsmith was not running.",
            RunReason::Asleep => "This computer was asleep, or its clock was changed.",
            RunReason::Late => "The routine clock was late.",
            RunReason::StoppedWhileStarting => "the daemon stopped while this run was starting",
            RunReason::HeldTooLong => "it was held too long",
            RunReason::RoutineDeleted => "the routine was deleted",
            RunReason::FolderYours => "your own intent on this folder is not resolved yet",
            RunReason::FolderRoutine => "another routine's run is using this folder",
            RunReason::LastRunWorking => "the last run is still working",
            RunReason::LastRunQueued => "the last run is waiting to start",
            RunReason::LastRunWaiting => "the last run is waiting for your answer",
            RunReason::RoutineCap => "this routine has run as many times in the last 24 hours as its cap",
            RunReason::DaemonCeiling => "this daemon has started 50 routine runs and automatic operations in the last 24 hours, its ceiling",
            RunReason::ProgramHeld => "this routine's program is held on this runtime",
            RunReason::LimitsHold => "this daemon's limits hold new agents now",
            RunReason::AtOnce => "3 automatic runs are already starting or working on this daemon, the most it runs at once",
            RunReason::AlertWaits => "an alert's operation waits for the next free slot of the 3 automatic runs at once",
            RunReason::QueueLimit => "this daemon already has as many agents working as its limit on agents working at once",
            RunReason::QueueWaits => "this daemon's queue starts other intents first",
            RunReason::CatchingUp => "a missed run waits its turn to start",
            RunReason::Cancelled => "cancelled by you",
            RunReason::RepositoryGone => "this routine's repository is no longer added to this runtime",
            RunReason::IntentNotMade => "the run's intent could not be made",
            RunReason::SendRefused => "the run's intent could not start; the intent says why",
            RunReason::LastRunNotResolved => "the last run on this folder could not be resolved",
            RunReason::QueuedTooLong => "this run's intent waited in the queue past its bound",
            RunReason::RoutinePaused => "the routine was paused before this run could start",
            RunReason::RoutineChanged => "the routine was changed and no longer runs on a schedule",
            RunReason::CouldNotStart => {
                "couldn't start: something went wrong while it was starting"
            }
        }
    }
}

/// `POST /v1/routines/{id}/run`: run the routine now, or with `preview`,
/// say what a run would be given, starting nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunNowRequest {
    #[serde(default)]
    pub preview: bool,
}

/// What a run of a routine would be given now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunPreview {
    /// The composed message its intent would hold.
    pub message: String,
    pub repository: RepoId,
    pub more_repositories: Vec<RepoId>,
    /// Where its agent would work.
    pub place: Isolation,
    /// The records it would be given, and how many would be left out.
    pub records: u64,
    pub left_out: u64,
}

/// The answer of `POST /v1/routines/{id}/run`: the preview when one was
/// asked for, else the run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunNowAnswer {
    pub preview: Option<RunPreview>,
    pub run: Option<RoutineRun>,
}

/// One run of a routine, or one row of its missed due times.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoutineRun {
    pub id: RoutineRunId,
    pub routine_id: RoutineId,
    /// The routine's label when the run was made.
    pub label: String,
    /// The routine's flow type when the run was made.
    pub flow_type: FlowTypeName,
    pub started_by: StartedBy,
    /// Started by the schedule, on time or as a catch-up.
    pub automatic: bool,
    pub state: RunState,
    /// The due time; for a missed row, the last one missed.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub due_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub started_at: Option<DateTime<Utc>>,
    /// A missed row's first missed due time.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub first_missed: Option<DateTime<Utc>>,
    /// A missed row's count of due times.
    pub missed_count: u32,
    /// Solo and Fleet: the intent it made.
    pub intent_id: Option<IntentId>,
    /// Fleet: the flow run, and the flow's revision at its start.
    pub flow_run_id: Option<FlowRunId>,
    pub flow_revision: Option<String>,
    /// Crew: the goal or the message it made.
    pub goal_id: Option<String>,
    pub message_id: Option<MessageId>,
    pub record_count: u64,
    pub left_out: u64,
    /// None also for a code a newer build wrote; `reason` still says it.
    pub reason_code: Option<RunReason>,
    pub reason: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub created_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub updated_at: DateTime<Utc>,
}

/// `GET /v1/routines/{id}/runs`: a page of the history, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoutineRunsPage {
    pub runs: Vec<RoutineRun>,
    /// Older runs follow: ask again with `before` the last run's id.
    pub more: bool,
}

/// `POST /v1/routines/{id}/enabled`: pause (false) or resume (true).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EnabledRequest {
    pub enabled: bool,
}

/// `POST /v1/routines/runs-seen`: History was opened; runs up to `until` no
/// longer need the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunsSeenRequest {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub until: DateTime<Utc>,
}

/// `POST /v1/routines/check-schedule`: a schedule to check as it is typed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleCheckRequest {
    pub schedule: RoutineSchedule,
    #[serde(default)]
    pub runs_a_day: CapSetting,
    /// The app's zone, to give each due time in it too.
    #[serde(default)]
    pub app_zone: Option<String>,
    /// The routine being edited, left out of the daemon's total.
    #[serde(default)]
    pub routine: Option<RoutineId>,
}

/// The check's answer. A schedule with a problem is still a 200: the
/// problem is in the body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleCheck {
    /// None: the schedule can be saved.
    pub problem: Option<RoutineProblem>,
    /// The form's preset the lines are, if any.
    pub preset: Option<SchedulePreset>,
    /// The next due times, at most 5.
    pub next: Vec<DueTime>,
    /// The most runs on one day.
    pub runs_a_day: u32,
    pub warnings: Vec<ScheduleWarning>,
}

/// What a field of a routine cannot be, in a sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoutineProblem {
    pub field: RoutineField,
    pub message: String,
}

/// One due time: the instant, and the local time in the routine's zone and
/// in the app's, each as `YYYY-MM-DDTHH:MM`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DueTime {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
    pub local: String,
    /// None when the app's zone is the routine's, or was not given.
    pub app_local: Option<String>,
}

/// Something a person should know before saving, that does not refuse it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleWarning {
    pub code: WarningCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum WarningCode {
    /// The schedule runs more often in a day than the routine's own cap.
    OverRoutineCap,
    /// The enabled routines together are scheduled past the daemon's 50 a
    /// day.
    OverDaemonCeiling,
}

/// A routine's fields, as a refusal names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RoutineField {
    Label,
    Prompt,
    FlowType,
    Zone,
    Times,
    Missed,
    Repository,
    MoreRepositories,
    Kind,
    Program,
    Model,
    Effort,
    Role,
    RunsADay,
    KeepRuns,
}

/// A refusal of the routines' routes: its code, its sentence and, for a
/// routine that cannot be saved, the field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoutineErrorBody {
    pub error: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<RoutineField>,
}

/// A time of day, 00:00 to 23:59.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClockTime {
    pub hour: u8,
    pub minute: u8,
}

impl ClockTime {
    fn is_valid(self) -> bool {
        self.hour <= 23 && self.minute <= 59
    }
}

/// A day of the week; cron's 0 is Sunday.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DayOfWeek {
    Sunday,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
}

impl DayOfWeek {
    /// Every day, Sunday first, as cron numbers them.
    pub const ALL: [DayOfWeek; 7] = [
        DayOfWeek::Sunday,
        DayOfWeek::Monday,
        DayOfWeek::Tuesday,
        DayOfWeek::Wednesday,
        DayOfWeek::Thursday,
        DayOfWeek::Friday,
        DayOfWeek::Saturday,
    ];

    /// Cron's number for the day: Sunday is 0.
    pub fn number(self) -> u8 {
        match self {
            DayOfWeek::Sunday => 0,
            DayOfWeek::Monday => 1,
            DayOfWeek::Tuesday => 2,
            DayOfWeek::Wednesday => 3,
            DayOfWeek::Thursday => 4,
            DayOfWeek::Friday => 5,
            DayOfWeek::Saturday => 6,
        }
    }
}

/// The hours "every N hours" may take: those that divide a day evenly.
pub const EVERY_HOURS: [u8; 7] = [1, 2, 3, 4, 6, 8, 12];
/// The last day "every month" may name.
pub const MONTHLY_LAST_DAY: u8 = 28;

/// The form's schedules, each written as cron lines and read back from them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "preset", rename_all = "snake_case")]
pub enum SchedulePreset {
    Daily {
        at: ClockTime,
    },
    Weekdays {
        at: ClockTime,
    },
    Weekly {
        day: DayOfWeek,
        at: ClockTime,
    },
    /// Every `hours` hours (1, 2, 3, 4, 6, 8 or 12), counted in local hours,
    /// through `from`.
    EveryHours {
        hours: u8,
        from: ClockTime,
    },
    /// On `day` (1 to 28) of every month.
    Monthly {
        day: u8,
        at: ClockTime,
    },
    /// 2 to 8 times a day.
    TimesOfDay {
        times: Vec<ClockTime>,
    },
}

impl SchedulePreset {
    /// The preset's cron lines, in their one written form; `None` for a
    /// preset out of its ranges.
    pub fn lines(&self) -> Option<Vec<String>> {
        let daily = |at: ClockTime, days: &str| format!("{} {} * * {days}", at.minute, at.hour);
        match self {
            SchedulePreset::Daily { at } => at.is_valid().then(|| vec![daily(*at, "*")]),
            SchedulePreset::Weekdays { at } => at.is_valid().then(|| vec![daily(*at, "1-5")]),
            SchedulePreset::Weekly { day, at } => at
                .is_valid()
                .then(|| vec![daily(*at, &day.number().to_string())]),
            SchedulePreset::EveryHours { hours, from } => {
                if !from.is_valid() || !EVERY_HOURS.contains(hours) {
                    return None;
                }
                if *hours == 1 {
                    return Some(vec![format!("{} * * * *", from.minute)]);
                }
                let mut list: Vec<u8> = (0..24 / hours)
                    .map(|k| (from.hour + k * hours) % 24)
                    .collect();
                list.sort_unstable();
                let list: Vec<String> = list.iter().map(u8::to_string).collect();
                Some(vec![format!("{} {} * * *", from.minute, list.join(","))])
            }
            SchedulePreset::Monthly { day, at } => ((1..=MONTHLY_LAST_DAY).contains(day)
                && at.is_valid())
            .then(|| vec![format!("{} {} {day} * *", at.minute, at.hour)]),
            SchedulePreset::TimesOfDay { times } => {
                let mut times = times.clone();
                times.sort_unstable();
                times.dedup();
                let fits =
                    (2..=MAX_TIMES).contains(&times.len()) && times.iter().all(|t| t.is_valid());
                fits.then(|| times.into_iter().map(|t| daily(t, "*")).collect())
            }
        }
    }
}

/// A week's most day starts: 8 days (a week and a clock change's extra hour,
/// rounded up) and the end of the last.
pub const SCHEDULE_WEEK_STARTS_MAX: usize = 9;
/// A month's most day starts: 42 days (a six-week grid) and the end of the last.
pub const SCHEDULE_DAYS_STARTS_MAX: usize = 43;
/// The most hours between two day starts.
pub const SCHEDULE_DAY_MAX_HOURS: i64 = 26;
/// The most due and missed times in a week's answer, together.
pub const SCHEDULE_TIMES_MAX: usize = 10_000;
/// The most runs in a week's answer: at the longest labels (80 characters
/// of four bytes each) and reasons, with every id set, they and
/// [`SCHEDULE_TIMES_MAX`] times leave at least 15% of
/// [`SCHEDULE_ANSWER_MAX_BYTES`] free.
pub const SCHEDULE_RUNS_MAX: usize = 1_200;
/// A week's whole answer, at both caps, stays under this many bytes.
pub const SCHEDULE_ANSWER_MAX_BYTES: usize = 2 * 1024 * 1024;
/// The most times one read counts for the days' facts.
pub const SCHEDULE_COUNT_MAX: usize = 200_000;
/// The most rows one read takes from the store; never on the wire.
pub const SCHEDULE_COUNT_RUNS_MAX: usize = 20_000;

/// The body of `POST /v1/routines/schedule` and `/v1/routines/schedule/days`:
/// the app's local day starts, ascending; the last is the end of the last day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleRequest {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_times")
    )]
    pub starts: Vec<DateTime<Utc>>,
}

/// `POST /v1/routines/schedule`: a week's blocks and its days' facts. Ids,
/// times, states, labels and reasons: never a prompt or a path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleSpan {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_times")
    )]
    pub starts: Vec<DateTime<Utc>>,
    /// Each routine's due times after the routine clock last looked, ascending.
    pub due: Vec<RoutineDue>,
    /// The runs shown in the span ([`RoutineRun::shown_at`]), and the missed
    /// rows whose due times meet it; oldest first.
    pub runs: Vec<RoutineRun>,
    /// The missed rows' due times in the span.
    pub missed: Vec<MissedTime>,
    /// The started runs whose intent is still queued: Waiting, as History says.
    pub queued: Vec<RoutineRunId>,
    /// `days[i]` is [`starts[i]`, `starts[i + 1]`).
    pub days: Vec<DayFacts>,
    /// Every block before `cut.at` is here, none at or after it; none: all of them.
    pub cut: Option<ScheduleCut>,
}

/// `POST /v1/routines/schedule/days`: a month's days' facts only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleDays {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_times")
    )]
    pub starts: Vec<DateTime<Utc>>,
    /// `days[i]` is [`starts[i]`, `starts[i + 1]`).
    pub days: Vec<DayFacts>,
    /// Where the count stopped, and why; none: every day is counted.
    pub cut: Option<ScheduleCut>,
}

/// Where an answer stops, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleCut {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
    pub why: CutWhy,
}

/// Why an answer stops before its last start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CutWhy {
    /// Too many times or runs to hold or count.
    Full,
    /// The runtime ran out of time reading them.
    Late,
}

/// One routine's due times in a span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoutineDue {
    pub routine: RoutineId,
    pub label: String,
    /// Ascending.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_times")
    )]
    pub at: Vec<DateTime<Utc>>,
}

/// One due time of a missed row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MissedTime {
    pub run: RoutineRunId,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
}

/// One day's facts, counted by the daemon for both the week and the month.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DayFacts {
    pub counts: OutcomeCounts,
    /// The busy windows that start in the day.
    pub busy: Vec<BusyWindow>,
    /// The starts the daily limit counts, as the gate counts them.
    pub starts: u32,
    /// False: the count stopped in or before this day.
    pub complete: bool,
}

/// A day's items by what they are on the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OutcomeCounts {
    pub due: u32,
    pub ran: u32,
    pub waiting: u32,
    pub skipped: u32,
    pub missed: u32,
    pub not_run: u32,
}

/// An hour in which more automatic runs are due or ran than start at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BusyWindow {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub from: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub to: DateTime<Utc>,
    /// The most distinct routines in one hour of the window.
    pub routines: u32,
}

/// What a due time or a run is on the calendar, in the legend's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    Due,
    Ran,
    Waiting,
    Skipped,
    Missed,
    NotRun,
}

impl RunOutcome {
    /// Every outcome, in the legend's order.
    pub const ALL: [RunOutcome; 6] = [
        RunOutcome::Due,
        RunOutcome::Ran,
        RunOutcome::Waiting,
        RunOutcome::Skipped,
        RunOutcome::Missed,
        RunOutcome::NotRun,
    ];

    /// Skipped, Missed or Not run.
    pub fn is_trouble(self) -> bool {
        matches!(
            self,
            RunOutcome::Skipped | RunOutcome::Missed | RunOutcome::NotRun
        )
    }
}

impl OutcomeCounts {
    /// Counts one more item with this outcome.
    pub fn add(&mut self, outcome: RunOutcome) {
        let count = match outcome {
            RunOutcome::Due => &mut self.due,
            RunOutcome::Ran => &mut self.ran,
            RunOutcome::Waiting => &mut self.waiting,
            RunOutcome::Skipped => &mut self.skipped,
            RunOutcome::Missed => &mut self.missed,
            RunOutcome::NotRun => &mut self.not_run,
        };
        *count = count.saturating_add(1);
    }

    /// The items with this outcome.
    pub fn of(&self, outcome: RunOutcome) -> u32 {
        match outcome {
            RunOutcome::Due => self.due,
            RunOutcome::Ran => self.ran,
            RunOutcome::Waiting => self.waiting,
            RunOutcome::Skipped => self.skipped,
            RunOutcome::Missed => self.missed,
            RunOutcome::NotRun => self.not_run,
        }
    }

    /// Every item.
    pub fn total(&self) -> u32 {
        RunOutcome::ALL
            .into_iter()
            .fold(0u32, |sum, o| sum.saturating_add(self.of(o)))
    }

    /// Skipped, missed and not run.
    pub fn trouble(&self) -> u32 {
        RunOutcome::ALL
            .into_iter()
            .filter(|o| o.is_trouble())
            .fold(0u32, |sum, o| sum.saturating_add(self.of(o)))
    }
}

impl RoutineRun {
    /// Where the calendar puts a run that is not a missed row: a scheduled
    /// run at its due time; a catch-up when it started, else when it was
    /// made; a run by hand when it was pressed.
    pub fn shown_at(&self) -> DateTime<Utc> {
        match self.started_by {
            StartedBy::Schedule => self.due_at.unwrap_or(self.created_at),
            StartedBy::CatchUp => self.started_at.unwrap_or(self.created_at),
            StartedBy::Person => self.created_at,
        }
    }

    /// What the run is on the calendar; `queued`: its intent still waits.
    pub fn outcome(&self, queued: bool) -> RunOutcome {
        match self.state {
            RunState::Starting => RunOutcome::Ran,
            RunState::Started if queued => RunOutcome::Waiting,
            RunState::Started => RunOutcome::Ran,
            RunState::Held => RunOutcome::Waiting,
            RunState::Skipped => RunOutcome::Skipped,
            RunState::Missed => RunOutcome::Missed,
            RunState::NotRun | RunState::Failed => RunOutcome::NotRun,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn at(hour: u8, minute: u8) -> ClockTime {
        ClockTime { hour, minute }
    }

    #[test]
    fn a_new_routine_reads_with_its_defaults() {
        let routine: NewRoutine =
            serde_json::from_value(json!({"label": "Triage", "prompt": "Triage new issues"}))
                .unwrap();
        assert_eq!(routine.label, "Triage");
        assert_eq!(routine.prompt, "Triage new issues");
        assert_eq!(routine.flow_type, FlowType::Solo);
        assert_eq!(routine.schedule, None);
        assert_eq!(routine.repository, None);
        assert!(routine.more_repositories.is_empty());
        assert_eq!(routine.kind, IntentKind::Task);
        assert_eq!(routine.program, None);
        assert_eq!(routine.model, None);
        assert_eq!(routine.effort, None);
        assert_eq!(routine.role, None);
        assert_eq!(routine.runs_a_day, CapSetting::Default);
        assert_eq!(routine.keep_runs, 5);
        assert_eq!(routine.keep_runs, DEFAULT_KEEP_RUNS);
    }

    #[test]
    fn a_new_routine_refuses_an_unknown_key() {
        for extra in [json!({"colour": "red"}), json!({"enabled": true})] {
            let mut body = json!({"label": "Triage", "prompt": "Triage new issues"});
            for (key, value) in extra.as_object().unwrap() {
                body[key] = value.clone();
            }
            assert!(
                serde_json::from_value::<NewRoutine>(body.clone()).is_err(),
                "{body}"
            );
        }
    }

    #[test]
    fn the_design_example_reads() {
        let example = json!({
            "label": "Start of day",
            "prompt": "Plan my day from {data.my_tickets}. Since {last_run}: …",
            "flow_type": { "type": "solo" },
            "schedule": {
                "zone": "America/New_York",
                "times": ["50 8 * * 1-5"],
                "missed": "once"
            },
            "repository": "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35",
            "more_repositories": [],
            "kind": "task",
            "program": null, "model": null, "effort": null,
            "role": null,
            "runs_a_day": "default",
            "keep_runs": 5
        });
        let routine: NewRoutine = serde_json::from_value(example.clone()).unwrap();
        assert_eq!(
            routine.schedule,
            Some(RoutineSchedule {
                zone: "America/New_York".into(),
                times: vec!["50 8 * * 1-5".into()],
                missed: MissedRuns::Once,
            })
        );
        assert_eq!(serde_json::to_value(&routine).unwrap(), example);
    }

    #[test]
    fn presets_write_canonical_lines() {
        let cases: [(SchedulePreset, &[&str]); 6] = [
            (
                SchedulePreset::EveryHours {
                    hours: 6,
                    from: at(8, 0),
                },
                &["0 2,8,14,20 * * *"],
            ),
            (
                SchedulePreset::EveryHours {
                    hours: 1,
                    from: at(0, 30),
                },
                &["30 * * * *"],
            ),
            (
                SchedulePreset::Weekdays { at: at(8, 50) },
                &["50 8 * * 1-5"],
            ),
            (
                SchedulePreset::Weekly {
                    day: DayOfWeek::Sunday,
                    at: at(9, 0),
                },
                &["0 9 * * 0"],
            ),
            (
                SchedulePreset::Monthly {
                    day: 15,
                    at: at(8, 0),
                },
                &["0 8 15 * *"],
            ),
            (
                SchedulePreset::TimesOfDay {
                    times: vec![at(17, 0), at(9, 0), at(9, 0)],
                },
                &["0 9 * * *", "0 17 * * *"],
            ),
        ];
        for (preset, lines) in cases {
            let lines: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
            assert_eq!(preset.lines(), Some(lines), "{preset:?}");
        }
        assert_eq!(
            SchedulePreset::Daily { at: at(9, 5) }.lines(),
            Some(vec!["5 9 * * *".to_owned()])
        );
    }

    #[test]
    fn a_preset_out_of_range_has_no_lines() {
        let nine: Vec<ClockTime> = (0..9).map(|h| at(h * 2, 0)).collect();
        let cases = [
            SchedulePreset::EveryHours {
                hours: 0,
                from: at(8, 0),
            },
            SchedulePreset::EveryHours {
                hours: 5,
                from: at(8, 0),
            },
            SchedulePreset::Daily { at: at(24, 0) },
            SchedulePreset::Daily { at: at(9, 60) },
            SchedulePreset::Monthly {
                day: 29,
                at: at(8, 0),
            },
            SchedulePreset::TimesOfDay {
                times: vec![at(9, 0)],
            },
            SchedulePreset::TimesOfDay { times: nine },
        ];
        for preset in cases {
            assert_eq!(preset.lines(), None, "{preset:?}");
        }
    }

    /// The due times' reasons, then the first of the runs'.
    fn reasons_of_due_times() -> Vec<(RunReason, &'static str, &'static str)> {
        vec![
            (
                RunReason::RunsNotBuilt,
                "runs_not_built",
                "This Helmsmith records due times but does not run routines yet.",
            ),
            (
                RunReason::NotRunning,
                "not_running",
                "Helmsmith was not running.",
            ),
            (
                RunReason::Asleep,
                "asleep",
                "This computer was asleep, or its clock was changed.",
            ),
            (RunReason::Late, "late", "The routine clock was late."),
            (
                RunReason::StoppedWhileStarting,
                "stopped_while_starting",
                "the daemon stopped while this run was starting",
            ),
            (
                RunReason::HeldTooLong,
                "held_too_long",
                "it was held too long",
            ),
            (
                RunReason::RoutineDeleted,
                "routine_deleted",
                "the routine was deleted",
            ),
            (
                RunReason::FolderYours,
                "folder_yours",
                "your own intent on this folder is not resolved yet",
            ),
            (
                RunReason::FolderRoutine,
                "folder_routine",
                "another routine's run is using this folder",
            ),
            (
                RunReason::LastRunWorking,
                "last_run_working",
                "the last run is still working",
            ),
        ]
    }

    /// The gate's reasons.
    fn reasons_of_the_gate() -> Vec<(RunReason, &'static str, &'static str)> {
        vec![
            (
                RunReason::LastRunQueued,
                "last_run_queued",
                "the last run is waiting to start",
            ),
            (
                RunReason::LastRunWaiting,
                "last_run_waiting",
                "the last run is waiting for your answer",
            ),
            (
                RunReason::RoutineCap,
                "routine_cap",
                "this routine has run as many times in the last 24 hours as its cap",
            ),
            (
                RunReason::DaemonCeiling,
                "daemon_ceiling",
                "this daemon has started 50 routine runs and automatic operations in the last 24 \
                 hours, its ceiling",
            ),
            (
                RunReason::ProgramHeld,
                "program_held",
                "this routine's program is held on this runtime",
            ),
            (
                RunReason::LimitsHold,
                "limits_hold",
                "this daemon's limits hold new agents now",
            ),
            (
                RunReason::AtOnce,
                "at_once",
                "3 automatic runs are already starting or working on this daemon, the most it \
                 runs at once",
            ),
            (
                RunReason::AlertWaits,
                "alert_waits",
                "an alert's operation waits for the next free slot of the 3 automatic runs at \
                 once",
            ),
            (
                RunReason::QueueLimit,
                "queue_limit",
                "this daemon already has as many agents working as its limit on agents working \
                 at once",
            ),
            (
                RunReason::QueueWaits,
                "queue_waits",
                "this daemon's queue starts other intents first",
            ),
        ]
    }

    /// The runs' own reasons.
    fn reasons_of_the_runs() -> Vec<(RunReason, &'static str, &'static str)> {
        vec![
            (
                RunReason::CatchingUp,
                "catching_up",
                "a missed run waits its turn to start",
            ),
            (RunReason::Cancelled, "cancelled", "cancelled by you"),
            (
                RunReason::RepositoryGone,
                "repository_gone",
                "this routine's repository is no longer added to this runtime",
            ),
            (
                RunReason::IntentNotMade,
                "intent_not_made",
                "the run's intent could not be made",
            ),
            (
                RunReason::SendRefused,
                "send_refused",
                "the run's intent could not start; the intent says why",
            ),
            (
                RunReason::LastRunNotResolved,
                "last_run_not_resolved",
                "the last run on this folder could not be resolved",
            ),
            (
                RunReason::QueuedTooLong,
                "queued_too_long",
                "this run's intent waited in the queue past its bound",
            ),
            (
                RunReason::RoutinePaused,
                "routine_paused",
                "the routine was paused before this run could start",
            ),
            (
                RunReason::RoutineChanged,
                "routine_changed",
                "the routine was changed and no longer runs on a schedule",
            ),
            (
                RunReason::CouldNotStart,
                "could_not_start",
                "couldn't start: something went wrong while it was starting",
            ),
        ]
    }

    #[test]
    fn every_run_reason_has_its_word_and_sentence() {
        let table: Vec<_> = [
            reasons_of_due_times(),
            reasons_of_the_gate(),
            reasons_of_the_runs(),
        ]
        .concat();
        assert_eq!(table.len(), RunReason::ALL.len());
        for ((reason, word, sentence), listed) in table.into_iter().zip(RunReason::ALL) {
            assert_eq!(reason, listed, "ALL keeps the order");
            assert_eq!(reason.as_str(), word);
            assert_eq!(RunReason::from_code(word), Some(reason));
            assert_eq!(serde_json::to_value(reason).unwrap(), json!(word));
            assert_eq!(reason.sentence(), sentence);
        }
    }

    #[test]
    fn a_run_now_request_reads_with_preview_off() {
        let read: RunNowRequest = serde_json::from_value(json!({})).unwrap();
        assert!(!read.preview);
        let read: RunNowRequest = serde_json::from_value(json!({"preview": true})).unwrap();
        assert!(read.preview);
    }

    #[test]
    fn a_run_now_request_refuses_an_unknown_key() {
        assert!(serde_json::from_value::<RunNowRequest>(json!({"previw": true})).is_err());
    }

    fn schedule_run(state: RunState, started_by: StartedBy) -> RoutineRun {
        let made = "2027-01-11T08:00:00Z".parse().unwrap();
        RoutineRun {
            id: RoutineRunId::new(),
            routine_id: RoutineId::new(),
            label: "Start of day".to_owned(),
            flow_type: FlowTypeName::Solo,
            started_by,
            automatic: started_by != StartedBy::Person,
            state,
            due_at: None,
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
            created_at: made,
            updated_at: made,
        }
    }

    #[test]
    fn every_run_state_has_its_outcome() {
        let table = [
            (RunState::Starting, false, RunOutcome::Ran),
            (RunState::Started, false, RunOutcome::Ran),
            (RunState::Started, true, RunOutcome::Waiting),
            (RunState::Held, false, RunOutcome::Waiting),
            (RunState::Skipped, false, RunOutcome::Skipped),
            (RunState::Missed, false, RunOutcome::Missed),
            (RunState::NotRun, false, RunOutcome::NotRun),
            (RunState::Failed, false, RunOutcome::NotRun),
        ];
        for (state, queued, outcome) in table {
            let run = schedule_run(state, StartedBy::Schedule);
            assert_eq!(run.outcome(queued), outcome, "{state:?}, queued {queued}");
        }
    }

    #[test]
    fn a_run_is_shown_by_how_it_started() {
        let at = |s: &str| -> DateTime<Utc> { s.parse().unwrap() };
        let mut scheduled = schedule_run(RunState::Started, StartedBy::Schedule);
        scheduled.due_at = Some(at("2027-01-11T08:50:00Z"));
        scheduled.started_at = Some(at("2027-01-11T08:51:00Z"));
        scheduled.created_at = at("2027-01-11T08:50:30Z");
        assert_eq!(scheduled.shown_at(), at("2027-01-11T08:50:00Z"));

        let mut catch_up = schedule_run(RunState::Started, StartedBy::CatchUp);
        catch_up.due_at = Some(at("2027-01-11T02:00:00Z"));
        catch_up.created_at = at("2027-01-11T07:00:00Z");
        catch_up.started_at = Some(at("2027-01-11T07:05:00Z"));
        assert_eq!(catch_up.shown_at(), at("2027-01-11T07:05:00Z"));
        catch_up.started_at = None;
        assert_eq!(catch_up.shown_at(), at("2027-01-11T07:00:00Z"));

        let mut by_hand = schedule_run(RunState::Started, StartedBy::Person);
        by_hand.created_at = at("2027-01-11T10:12:00Z");
        by_hand.started_at = Some(at("2027-01-11T14:00:00Z"));
        assert_eq!(by_hand.shown_at(), at("2027-01-11T10:12:00Z"));
    }

    #[test]
    fn outcome_counts_add_up() {
        let mut counts = OutcomeCounts::default();
        for (outcome, times) in RunOutcome::ALL.into_iter().zip(1..) {
            for _ in 0..times {
                counts.add(outcome);
            }
        }
        for (outcome, times) in RunOutcome::ALL.into_iter().zip(1..) {
            assert_eq!(counts.of(outcome), times, "{outcome:?}");
        }
        assert_eq!(counts.total(), 21);
        assert_eq!(counts.trouble(), 4 + 5 + 6);
        let trouble: Vec<_> = RunOutcome::ALL
            .into_iter()
            .filter(|o| o.is_trouble())
            .collect();
        assert_eq!(
            trouble,
            [RunOutcome::Skipped, RunOutcome::Missed, RunOutcome::NotRun]
        );
        assert_eq!(
            serde_json::to_value(RunOutcome::NotRun).unwrap(),
            json!("not_run")
        );
    }
}
