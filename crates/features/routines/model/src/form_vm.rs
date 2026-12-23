//! What a routine's form holds and sends: the draft, the app's own checks
//! before any request, How it's done's items, the caps' choices, and the
//! lines in place. The schedule's own parts are [`crate::schedule_form`]'s.

use std::fmt;

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::{AgentProgram, Effort, Repo};
use helmsmith_protocol::ids::{RepoId, RoutineId};
use helmsmith_protocol::intent::{CrewAs, FlowType, FlowTypeName, IntentKind};
use helmsmith_protocol::prompt_operation::CapSetting;
use helmsmith_protocol::routine::{
    ChangedBy, MissedRuns, NewRoutine, Routine, RoutineField, RoutineSchedule, SaveRoutine,
    DEFAULT_KEEP_RUNS,
};

use helmsmith_operations_model::operation_form_vm::repository_items_with;

use crate::schedule_form::{schedule_of, when_of, PresetDraft};

/// The form's titles.
pub const NEW_ROUTINE_TITLE: &str = "New routine";
/// "Edit {label}".
pub fn edit_title(label: &str) -> String {
    format!("Edit {label}")
}

/// The form's labels.
pub const LABEL_LABEL: &str = "Label";
pub const PROMPT_LABEL: &str = "Prompt";
pub const HOW_LABEL: &str = "How it's done";
pub const WHEN_LABEL: &str = "When";
pub const ZONE_LABEL: &str = "Time zone";
pub const MISSED_LABEL: &str = "If a run is missed";
pub const RUNTIME_LABEL: &str = "Runtime";
pub const REPOSITORY_LABEL: &str = "Repository";
pub const MORE_REPOSITORIES_LABEL: &str = "Other repositories";
pub const KIND_LABEL: &str = "Kind";
pub const ADVANCED_LABEL: &str = "Advanced";
pub const PROGRAM_LABEL: &str = "Program";
pub const MODEL_LABEL: &str = "Model";
pub const THINKING_LABEL: &str = "Thinking";
pub const RUNS_A_DAY_LABEL: &str = "Runs a day";
pub const KEEP_RUNS_LABEL: &str = "Runs kept open";

/// How it's done's items.
pub const SOLO_ITEM: &str = "Solo (one agent)";
pub const CREW_ITEM: &str = "Crew (chief of staff)";
pub const CREW_GOAL_ITEM: &str = "New goal";
pub const CREW_MESSAGE_ITEM: &str = "Message";
pub const FLEET_ITEM: &str = "Fleet";
/// A greyed item's reason, on hover.
pub const CREW_LATER_TEXT: &str = "Comes with the chief of staff's turns";
pub const FLEET_LATER_TEXT: &str = "Comes when flows run in the app";

/// When's Custom, and its help.
pub const CUSTOM_LABEL: &str = "Custom";
pub const CUSTOM_HELP: &str = "Cron lines, one per row: minute, hour, day of month, month, day of week. When both days are set, a day matches if either does.";

/// If a run is missed.
pub const MISSED_ONCE_LABEL: &str = "Run once when back";
pub const MISSED_SKIP_LABEL: &str = "Skip";
/// The repository's first item.
pub const AS_SEND_CHOOSES: &str = "As Send chooses";

/// The app's own problems.
pub const LABEL_NEEDED_TEXT: &str = "A routine needs a label.";
pub const PROMPT_NEEDED_TEXT: &str = "A routine needs a prompt.";
pub const REPOSITORY_NEEDED_TEXT: &str = "A scheduled routine needs a repository.";
pub const TIME_UNREADABLE_TEXT: &str = "Write the time as HH:MM, from 00:00 to 23:59.";

/// The lines in place.
pub const FULL_ACCESS_TEXT: &str =
    "A routine's agents have full access, as any intent's agent has.";
pub const NO_LIMIT_TEXT: &str = "No limit lifts only this routine's cap. This runtime still starts at most 50 routine runs and automatic operations a day.";
pub const PLAIN_FOLDER_TEXT: &str =
    "On a plain folder only the last run stays open: the next run resolves it first.";

/// Save, Cancel, and no answer.
pub const SAVE_NEW_LABEL: &str = "Save routine";
pub const SAVE_EDIT_LABEL: &str = "Save changes";
pub const CANCEL_LABEL: &str = "Cancel";
pub const SAVE_SILENT_TEXT: &str =
    "The daemon did not answer in time. Look at the list to see whether the routine was saved.";

/// What the form says when the routine changed or went elsewhere, or a
/// newer Helmsmith made it.
pub const CHANGED_ELSEWHERE_TEXT: &str =
    "This routine changed since you opened it. Save replaces it with what you see here.";
pub const DELETED_ELSEWHERE_TEXT: &str =
    "This routine was deleted elsewhere. Save routine makes it again as a new routine.";
pub const NEWER_FORM_TEXT: &str =
    "This routine was made by a newer Helmsmith. Update this app to change it.";

/// Delete's question, its buttons.
pub fn delete_question(label: &str) -> String {
    format!("Delete {label}? A run waiting to start is not run. Runs already started go on.")
}
pub const DELETE_CONFIRM_LABEL: &str = "Delete";
/// Delete's question, as its title and text.
pub fn delete_title(label: &str) -> String {
    format!("Delete {label}?")
}
pub const DELETE_TEXT: &str = "A run waiting to start is not run. Runs already started go on.";

/// The choices of Runs kept open.
pub const KEEP_RUNS_CHOICES: [u32; 8] = [0, 1, 2, 3, 5, 10, 20, 50];
/// The choices of Runs a day, after `Default (24)` and `No limit`.
pub const RUNS_A_DAY_CHOICES: [u32; 10] = [1, 2, 3, 4, 6, 8, 12, 24, 48, 50];

/// When a routine runs, as the form holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    OnDemand,
    /// Cron lines as typed, one per row.
    Custom(String),
    /// One of the form's presets, its fields as typed.
    Preset(PresetDraft),
}

/// A problem the app finds before any request, by field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldProblem {
    pub field: RoutineField,
    pub message: &'static str,
}

/// A routine as its form holds it.
#[derive(Clone, PartialEq)]
pub struct RoutineDraft {
    pub edit_of: Option<RoutineId>,
    pub label: String,
    pub prompt: String,
    pub flow_type: FlowType,
    pub when: When,
    pub zone: String,
    pub missed: MissedRuns,
    pub repository: Option<RepoId>,
    pub more_repositories: Vec<RepoId>,
    pub kind: IntentKind,
    pub program: Option<AgentProgram>,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub runs_a_day: CapSetting,
    pub keep_runs: u32,
    /// Never shown; carried unchanged, since Save replaces the whole routine.
    pub role: Option<String>,
    /// The routine's `updated_at` when the form opened.
    pub base: Option<DateTime<Utc>>,
}

impl fmt::Debug for RoutineDraft {
    /// The routine edited and the flow type's name: never a label, a
    /// prompt, a schedule or a zone.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoutineDraft")
            .field("edit_of", &self.edit_of)
            .field("flow_type", &self.flow_type.name())
            .finish_non_exhaustive()
    }
}

/// A new routine's draft: Solo, on demand, in `app_zone`, run once when
/// missed, a Task, the default caps, 5 runs kept open.
pub fn new_draft(app_zone: &str) -> RoutineDraft {
    RoutineDraft {
        edit_of: None,
        label: String::new(),
        prompt: String::new(),
        flow_type: FlowType::Solo,
        when: When::OnDemand,
        zone: app_zone.to_owned(),
        missed: MissedRuns::Once,
        repository: None,
        more_repositories: Vec::new(),
        kind: IntentKind::Task,
        program: None,
        model: None,
        effort: None,
        runs_a_day: CapSetting::Default,
        keep_runs: DEFAULT_KEEP_RUNS,
        role: None,
        base: None,
    }
}

/// `routine`'s draft, its schedule opened on the daemon's preset.
pub fn draft_of(routine: &Routine) -> RoutineDraft {
    let spec = &routine.spec;
    let (zone, missed) = spec.schedule.as_ref().map_or_else(
        || ("UTC".to_owned(), MissedRuns::Once),
        |schedule| (schedule.zone.clone(), schedule.missed),
    );
    RoutineDraft {
        edit_of: Some(routine.id),
        label: spec.label.clone(),
        prompt: spec.prompt.clone(),
        flow_type: spec.flow_type.clone(),
        when: when_of(spec.schedule.as_ref(), routine.preset.as_ref()),
        zone,
        missed,
        repository: spec.repository,
        more_repositories: spec.more_repositories.clone(),
        kind: spec.kind,
        program: spec.program,
        model: spec.model.clone(),
        effort: spec.effort,
        runs_a_day: spec.runs_a_day.clone(),
        keep_runs: spec.keep_runs,
        role: spec.role.clone(),
        base: Some(routine.updated_at),
    }
}

impl RoutineDraft {
    /// What Save sends, by the app.
    ///
    /// # Errors
    /// The app's own problems, by field, before any request: a blank label
    /// or prompt, a time that does not read, a schedule with no repository,
    /// a flow type a newer Helmsmith wrote.
    pub fn to_save(&self) -> Result<SaveRoutine, Vec<FieldProblem>> {
        let mut problems = Vec::new();
        if self.flow_type.is_newer() {
            problems.push(FieldProblem {
                field: RoutineField::FlowType,
                message: NEWER_FORM_TEXT,
            });
        }
        let label = self.label.trim();
        if label.is_empty() {
            problems.push(FieldProblem {
                field: RoutineField::Label,
                message: LABEL_NEEDED_TEXT,
            });
        }
        if self.prompt.trim().is_empty() {
            problems.push(FieldProblem {
                field: RoutineField::Prompt,
                message: PROMPT_NEEDED_TEXT,
            });
        }
        let schedule = match schedule_of(&self.when, &self.zone, self.missed) {
            Ok(schedule) => schedule,
            Err(found) => {
                problems.extend(found);
                None
            }
        };
        let scheduled = !matches!(self.when, When::OnDemand);
        if scheduled && self.repository.is_none() {
            problems.push(FieldProblem {
                field: RoutineField::Repository,
                message: REPOSITORY_NEEDED_TEXT,
            });
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(SaveRoutine {
            routine: NewRoutine {
                label: label.to_owned(),
                prompt: self.prompt.clone(),
                flow_type: self.flow_type.clone(),
                schedule,
                repository: self.repository,
                more_repositories: self.more_repositories.clone(),
                kind: self.kind,
                program: self.program,
                model: self.model.clone(),
                effort: self.effort,
                role: self.role.clone(),
                runs_a_day: self.runs_a_day.clone(),
                keep_runs: self.keep_runs,
            },
            by: ChangedBy::App,
        })
    }

    /// The schedule the draft holds, when it reads.
    pub fn schedule(&self) -> Option<RoutineSchedule> {
        schedule_of(&self.when, &self.zone, self.missed)
            .ok()
            .flatten()
    }
}

/// Runs kept open's choices, and `chosen` in order when off them.
pub fn keep_runs_items(chosen: u32) -> Vec<u32> {
    let mut items = KEEP_RUNS_CHOICES.to_vec();
    if !items.contains(&chosen) {
        items.push(chosen);
        items.sort_unstable();
    }
    items
}

/// One of How it's done's items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HowItem {
    Solo,
    CrewGoal,
    CrewMessage,
    Fleet,
}

impl HowItem {
    /// The flow type the item sets; Fleet's flow is chosen once flows are
    /// listed, so it sets none yet.
    pub fn flow_type(self) -> Option<FlowType> {
        match self {
            HowItem::Solo => Some(FlowType::Solo),
            HowItem::CrewGoal => Some(FlowType::Crew { r#as: CrewAs::Goal }),
            HowItem::CrewMessage => Some(FlowType::Crew {
                r#as: CrewAs::Message,
            }),
            HowItem::Fleet => None,
        }
    }
}

/// One of How it's done's items, as the menu draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HowItemVm {
    pub item: HowItem,
    pub label: &'static str,
    pub enabled: bool,
    pub reason: Option<&'static str>,
}

/// How it's done's items: Solo; Crew's New goal then Message, on only when
/// the daemon accepts Crew; Fleet, on only when it accepts Fleet.
pub fn how_items(flow_types: &[FlowTypeName]) -> Vec<HowItemVm> {
    let crew = flow_types.contains(&FlowTypeName::Crew);
    let fleet = flow_types.contains(&FlowTypeName::Fleet);
    let item = |item, label, enabled: bool, reason| HowItemVm {
        item,
        label,
        enabled,
        reason: (!enabled).then_some(reason),
    };
    vec![
        HowItemVm {
            item: HowItem::Solo,
            label: SOLO_ITEM,
            enabled: true,
            reason: None,
        },
        item(HowItem::CrewGoal, CREW_GOAL_ITEM, crew, CREW_LATER_TEXT),
        item(
            HowItem::CrewMessage,
            CREW_MESSAGE_ITEM,
            crew,
            CREW_LATER_TEXT,
        ),
        item(HowItem::Fleet, FLEET_ITEM, fleet, FLEET_LATER_TEXT),
    ]
}

/// The line in place under Repository and Runs kept open: a worktree's,
/// a plain folder's, or none without a repository.
pub fn place_line(repo: Option<&Repo>, keep_runs: u32) -> Option<String> {
    let repo = repo?;
    if repo.source_control.is_none() {
        return Some(PLAIN_FOLDER_TEXT.to_owned());
    }
    let kept = match keep_runs {
        0 => "No run stays open.".to_owned(),
        1 => "The last run stays open.".to_owned(),
        n => format!("The last {n} runs stay open."),
    };
    Some(format!(
        "Each run keeps a worktree until the worktree cleanup removes it. {kept}"
    ))
}

/// Repository's items: [`AS_SEND_CHOOSES`], then each repository by its
/// title, and a chosen one no longer added.
pub fn repository_items(chosen: Option<RepoId>, repos: &[Repo]) -> Vec<(Option<RepoId>, String)> {
    repository_items_with(AS_SEND_CHOOSES, chosen, repos)
}

/// Whether `routine` changed since the form opened on it: its `updated_at`
/// moved past the draft's base.
pub fn changed_since(draft: &RoutineDraft, routine: &Routine) -> bool {
    draft.base.is_some_and(|base| routine.updated_at > base)
}
