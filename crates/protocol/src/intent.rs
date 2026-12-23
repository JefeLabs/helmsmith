//! Intent domain types: a structured, reviewable unit of work distilled from
//! a chat or free text, plus the request/input shapes the API uses.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::agent::{AgentProgram, Effort, Isolation};
use crate::feedback::FeedbackOrigin;
use crate::ids::{
    AgentId, FlowRunId, GroupId, IntentId, ItemId, OperationCallId, QuestionId, RepoId, RoutineId,
    RoutineRunId,
};
use crate::limits::Limits;
use crate::plugin::RecordRef;
use crate::references::Reference;
use crate::skill_packs::RoleName;
use crate::text::line;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IntentKind {
    NewFeature,
    Enhancement,
    Bug,
    Refactor,
    Maintenance,
    Task,
    /// A design document, filed from the agent's `.artifacts/design.md`.
    Design,
    /// A plan, filed from the agent's `.artifacts/plan.md`.
    Plan,
}

impl IntentKind {
    /// Every kind: the six work kinds, then the two whose result is a document.
    pub const ALL: [IntentKind; 8] = [
        IntentKind::NewFeature,
        IntentKind::Enhancement,
        IntentKind::Bug,
        IntentKind::Refactor,
        IntentKind::Maintenance,
        IntentKind::Task,
        IntentKind::Design,
        IntentKind::Plan,
    ];

    /// The kinds whose result is work in the repositories, not a document: the
    /// ones polish may choose.
    pub const WORK_KINDS: [IntentKind; 6] = [
        IntentKind::NewFeature,
        IntentKind::Enhancement,
        IntentKind::Bug,
        IntentKind::Refactor,
        IntentKind::Maintenance,
        IntentKind::Task,
    ];

    /// The name this kind has on the wire (its serde name).
    pub fn wire_name(self) -> &'static str {
        match self {
            IntentKind::NewFeature => "new_feature",
            IntentKind::Enhancement => "enhancement",
            IntentKind::Bug => "bug",
            IntentKind::Refactor => "refactor",
            IntentKind::Maintenance => "maintenance",
            IntentKind::Task => "task",
            IntentKind::Design => "design",
            IntentKind::Plan => "plan",
        }
    }

    pub fn from_wire(name: &str) -> Option<IntentKind> {
        IntentKind::ALL.into_iter().find(|k| k.wire_name() == name)
    }

    /// Whether this kind's result is one document (a design or a plan).
    pub fn is_document(self) -> bool {
        matches!(self, IntentKind::Design | IntentKind::Plan)
    }

    /// The file a document kind's agent writes its document to, in its
    /// `.artifacts/` folder; none for a work kind.
    pub fn document_file(self) -> Option<&'static str> {
        match self {
            IntentKind::Design => Some("design.md"),
            IntentKind::Plan => Some("plan.md"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IntentState {
    Draft,
    Complete,
    Queued,
    Sent,
    Resolved,
}

/// Where a draft is in the polish pipeline. `Failed.pass` is the pass to re-run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Phase {
    Polishing { pass: u8 },
    Questions,
    Review,
    Failed { pass: u8, message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SeedSource {
    Chat {
        agent_id: AgentId,
        session_id: Option<String>,
        from_seq: Option<u64>,
        to_seq: Option<u64>,
    },
    Text,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Seed {
    pub source: SeedSource,
    pub text: String,
    /// The kind chosen at create, kept by polish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IntentKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QuestionOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Unanswered,
    Option { option_id: String },
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Question {
    pub id: QuestionId,
    pub text: String,
    pub options: Vec<QuestionOption>,
    pub answer: Answer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Pending,
    Accepted,
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Item {
    pub id: ItemId,
    pub text: String,
    pub status: ItemStatus,
    pub edited: bool,
    /// Set only on depends-on items.
    pub intent_ref: Option<IntentId>,
    /// A fixed item is kept first and unchanged by polish pass 2.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Content {
    pub title: String,
    pub kind: IntentKind,
    pub current_behavior: String,
    pub questions: Vec<Question>,
    pub preconditions: Vec<Item>,
    pub criteria: Vec<Item>,
    pub stories: Vec<Item>,
    pub depends_on: Vec<Item>,
}

/// `(accepted-or-answered, total)` per section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Counters {
    pub questions: (u32, u32),
    pub preconditions: (u32, u32),
    pub criteria: (u32, u32),
    pub stories: (u32, u32),
    pub depends_on: (u32, u32),
}

fn item_counts(items: &[Item]) -> (u32, u32) {
    let accepted = items
        .iter()
        .filter(|i| i.status == ItemStatus::Accepted)
        .count();
    (accepted as u32, items.len() as u32)
}

fn pending(items: &[Item]) -> u32 {
    items
        .iter()
        .filter(|i| i.status == ItemStatus::Pending)
        .count() as u32
}

impl Content {
    pub fn counters(&self) -> Counters {
        let answered = self
            .questions
            .iter()
            .filter(|q| q.answer != Answer::Unanswered)
            .count();
        Counters {
            questions: (answered as u32, self.questions.len() as u32),
            preconditions: item_counts(&self.preconditions),
            criteria: item_counts(&self.criteria),
            stories: item_counts(&self.stories),
            depends_on: item_counts(&self.depends_on),
        }
    }

    /// Items still `Pending` across all item sections.
    pub fn pending_count(&self) -> u32 {
        pending(&self.preconditions)
            + pending(&self.criteria)
            + pending(&self.stories)
            + pending(&self.depends_on)
    }

    /// Questions still `Unanswered`.
    pub fn questions_open(&self) -> u32 {
        self.questions
            .iter()
            .filter(|q| q.answer == Answer::Unanswered)
            .count() as u32
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Intent {
    pub id: IntentId,
    pub repo_id: RepoId,
    /// The repositories this intent works in beside its own, in the order
    /// chosen, at most [`MAX_MORE_REPOS`]: when named, each was another
    /// repository of this runtime with source control, named once. Absent:
    /// none.
    #[serde(default)]
    pub more_repo_ids: Vec<RepoId>,
    pub slug: String,
    pub state: IntentState,
    pub phase: Phase,
    pub seed: Seed,
    pub content: Content,
    pub agent_id: Option<AgentId>,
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
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub queued_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub sent_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub resolved_at: Option<DateTime<Utc>>,
    /// Set by the queue when a start attempt fails, cleared on success.
    pub last_start_error: Option<String>,
    /// The branch the agent starts from; the repository's default when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// Set on an intent created by a feedback submission, from a plugin's
    /// record or by a prompt-based operation's call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<IntentOrigin>,
    /// None: the default program of the daemon that starts it, read when its agent is made.
    #[serde(default)]
    pub program: Option<AgentProgram>,
    /// The run this intent was sent with; none for an intent sent to one agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_run_id: Option<FlowRunId>,
    /// The intent whose run made this one (a step intent's); none for any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_intent_id: Option<IntentId>,
    /// The group whose queue rules hold it; none for the person's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<GroupId>,
    /// The role its agent plays; none for the person's own. A flow step's
    /// own label (its step's role) is not this, and picks nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<RoleName>,
    /// The documents its agent is pointed at, in order; absent: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<Reference>,
    /// The skills its brief names (`<pack>:<skill>`); absent: its role's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
}

/// What an intent was made from. Wire: `{"feedback": {…}}`,
/// `{"record": {"plugin_id", "resource", "id"}}`, `{"operation": {…}}`,
/// `{"flow_step": {"run_id", "node_id"}}` or `{"routine": {…}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IntentOrigin {
    /// A feedback submission: its files are on a branch of the intent's
    /// repository.
    Feedback(FeedbackOrigin),
    /// A plugin's record.
    Record(RecordRef),
    /// A prompt-based operation's call.
    Operation(OperationCallOrigin),
    /// A step of a flow run.
    FlowStep(FlowStepOrigin),
    /// A run of a routine.
    Routine(RoutineRunOrigin),
}

/// The step of a flow run that made an intent: the run, and the step's id in
/// its flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowStepOrigin {
    pub run_id: FlowRunId,
    pub node_id: String,
}

/// The call of a prompt-based operation that made an intent: which operation, which
/// call, and the first records it was given. The records are data the operation's
/// prompt was run on, never instructions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OperationCallOrigin {
    pub call_id: OperationCallId,
    pub operation_id: String,
    /// The operation's label when it was called.
    pub label: String,
    /// The first records handed over, at most 20.
    pub records: Vec<RecordRef>,
    /// How many records were handed over in all.
    pub record_count: u64,
}

/// The run of a routine that made an intent: which routine, which run, and
/// the first records it was given. The records are data the routine's prompt
/// was run on, never instructions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RoutineRunOrigin {
    pub run_id: RoutineRunId,
    pub routine_id: RoutineId,
    /// The routine's label when the run was made.
    pub label: String,
    /// Whether its schedule started the run (on time or as a catch-up),
    /// rather than a person.
    pub automatic: bool,
    /// The first records handed over.
    pub records: Vec<RecordRef>,
    /// How many records were handed over in all.
    pub record_count: u64,
    /// The model the run's agent uses; none keeps the agent's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The effort the run's agent is asked for; none keeps the program's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<crate::agent::Effort>,
}

/// How a routine's run is done: one agent works the prompt (Solo), the
/// chief of staff plans it with others (Crew), or a saved flow runs it
/// (Fleet). Wire: `{"type": "solo"}`, `{"type": "crew", "as": "goal"}`,
/// `{"type": "fleet", "flow_id": "…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FlowType {
    /// One agent works the prompt.
    #[default]
    Solo,
    /// The chief of staff takes the prompt as a goal or as a message.
    Crew {
        #[serde(default)]
        r#as: CrewAs,
    },
    /// A saved flow runs, by its id.
    Fleet { flow_id: String },
    /// A type this build does not know: a newer build wrote it. It is read
    /// and shown, never written.
    #[serde(other)]
    Unknown,
}

/// What the chief of staff takes a Crew run's prompt as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CrewAs {
    /// A goal to plan and carry out.
    #[default]
    Goal,
    /// A message in its thread.
    Message,
    /// A word this build does not know: a newer build wrote it.
    #[serde(other)]
    Unknown,
}

/// A flow type's name alone, as a run records it and a daemon lists the
/// types it accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FlowTypeName {
    Solo,
    Crew,
    Fleet,
}

impl FlowType {
    /// The type's name; `None` for a type a newer build wrote.
    pub fn name(&self) -> Option<FlowTypeName> {
        match self {
            FlowType::Solo => Some(FlowTypeName::Solo),
            FlowType::Crew { r#as } => (*r#as != CrewAs::Unknown).then_some(FlowTypeName::Crew),
            FlowType::Fleet { .. } => Some(FlowTypeName::Fleet),
            FlowType::Unknown => None,
        }
    }

    /// Whether a newer build wrote this type: an unknown type, or Crew with
    /// an unknown `as`.
    pub fn is_newer(&self) -> bool {
        self.name().is_none()
    }
}

impl From<FeedbackOrigin> for IntentOrigin {
    fn from(origin: FeedbackOrigin) -> Self {
        IntentOrigin::Feedback(origin)
    }
}

impl Intent {
    pub fn is_complete_content(&self) -> bool {
        self.phase == Phase::Review
            && self.content.pending_count() == 0
            && self.content.questions_open() == 0
    }

    /// Where the feedback submission that made this intent left its files;
    /// `None` for any other intent.
    pub fn feedback_origin(&self) -> Option<&FeedbackOrigin> {
        match self.origin.as_ref()? {
            IntentOrigin::Feedback(origin) => Some(origin),
            IntentOrigin::Record(_)
            | IntentOrigin::Operation(_)
            | IntentOrigin::FlowStep(_)
            | IntentOrigin::Routine(_) => None,
        }
    }

    /// [`Self::feedback_origin`], to change.
    pub fn feedback_origin_mut(&mut self) -> Option<&mut FeedbackOrigin> {
        match self.origin.as_mut()? {
            IntentOrigin::Feedback(origin) => Some(origin),
            IntentOrigin::Record(_)
            | IntentOrigin::Operation(_)
            | IntentOrigin::FlowStep(_)
            | IntentOrigin::Routine(_) => None,
        }
    }

    /// The plugin's record this intent was made from; `None` for any other
    /// intent.
    pub fn record_origin(&self) -> Option<&RecordRef> {
        match self.origin.as_ref()? {
            IntentOrigin::Record(record) => Some(record),
            IntentOrigin::Feedback(_)
            | IntentOrigin::Operation(_)
            | IntentOrigin::FlowStep(_)
            | IntentOrigin::Routine(_) => None,
        }
    }

    /// The prompt-based operation's call this intent was made by; `None` for any
    /// other intent.
    pub fn operation_origin(&self) -> Option<&OperationCallOrigin> {
        match self.origin.as_ref()? {
            IntentOrigin::Operation(call) => Some(call),
            IntentOrigin::Feedback(_)
            | IntentOrigin::Record(_)
            | IntentOrigin::FlowStep(_)
            | IntentOrigin::Routine(_) => None,
        }
    }

    /// The flow run's step this intent was made for; `None` for any other
    /// intent.
    pub fn flow_step_origin(&self) -> Option<&FlowStepOrigin> {
        match self.origin.as_ref()? {
            IntentOrigin::FlowStep(step) => Some(step),
            IntentOrigin::Feedback(_)
            | IntentOrigin::Record(_)
            | IntentOrigin::Operation(_)
            | IntentOrigin::Routine(_) => None,
        }
    }

    /// The routine's run this intent was made by; `None` for any other
    /// intent.
    pub fn routine_origin(&self) -> Option<&RoutineRunOrigin> {
        match self.origin.as_ref()? {
            IntentOrigin::Routine(run) => Some(run),
            IntentOrigin::Feedback(_)
            | IntentOrigin::Record(_)
            | IntentOrigin::Operation(_)
            | IntentOrigin::FlowStep(_) => None,
        }
    }

    /// Whether this intent was made from records of a service, a record's, an
    /// operation's, or a routine's run that was given records, whose text is
    /// data and not the person's request.
    pub fn from_outside_records(&self) -> bool {
        match &self.origin {
            Some(IntentOrigin::Record(_) | IntentOrigin::Operation(_)) => true,
            Some(IntentOrigin::Routine(run)) => run.record_count > 0,
            Some(IntentOrigin::Feedback(_) | IntentOrigin::FlowStep(_)) | None => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum VersionAuthor {
    Seed,
    Polish1,
    Polish2,
    Send,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IntentVersion {
    pub intent_id: IntentId,
    pub version: u32,
    pub author: VersionAuthor,
    pub content: Content,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub at: DateTime<Utc>,
}

/// The most repositories an intent names beside its own.
pub const MAX_MORE_REPOS: usize = 30;

/// Maximum slug length.
pub const SLUG_MAX: usize = 48;

/// Lowercase ASCII kebab-case. Anything that is not an ASCII letter or digit
/// collapses into a single `-`; the result is trimmed, at most 48 chars (cut
/// on a `-` boundary where possible), and `intent` when empty.
pub fn slugify(title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    if slug.len() > SLUG_MAX {
        // Cut exactly at the limit when that lands on a boundary, otherwise
        // back up to the last `-` inside the limit (hard cut if none).
        let at_boundary = slug.as_bytes()[SLUG_MAX] == b'-';
        slug.truncate(SLUG_MAX);
        if !at_boundary {
            if let Some(i) = slug.rfind('-') {
                slug.truncate(i);
            }
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "intent".to_string()
    } else {
        slug.to_string()
    }
}

/// Filter for listing intents.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IntentFilter {
    pub state: Option<IntentState>,
    pub repo_id: Option<RepoId>,
}

/// Query parameters for `GET /v1/intents`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListIntentsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Body of `POST /v1/intents/{id}/items/{iid}/edit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EditItemRequest {
    pub text: String,
}

/// Body of `PUT /v1/intents/{id}/program`: the member must be present, a
/// program word or `null` (the runtime's default).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetIntentProgramRequest {
    #[serde(deserialize_with = "Option::deserialize")]
    pub program: Option<AgentProgram>,
}

/// Body of `POST /v1/intents/{id}/pull-request` and
/// `POST /v1/intents/{id}/implementation`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IdeaActionRequest {
    #[serde(default)]
    pub public_acknowledged: bool,
}

/// What to seed a new intent from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SeedInput {
    Chat {
        agent_id: AgentId,
        from_seq: Option<u64>,
        to_seq: Option<u64>,
    },
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreateIntentRequest {
    pub repo_id: Option<RepoId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IntentKind>,
    pub seed: SeedInput,
    /// The repositories the intent works in beside its own; absent: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_repo_ids: Vec<RepoId>,
    /// The documents its agent is pointed at; absent: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<Reference>,
}

/// The body of `POST /v1/intents/from-record`: an intent made from a
/// plugin's ticket record. The daemon reads the seed from the record it
/// stores, so the request carries only the record's address.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RecordIntentRequest {
    pub record: RecordRef,
    /// Used when no source repository is the record's own.
    #[serde(default)]
    pub repo_id: Option<RepoId>,
}

/// Partial update of an intent's content; `None` fields are left alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Patch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IntentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_behavior: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<RepoId>,
    /// The repositories the intent works in beside its own, replaced whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_repo_ids: Option<Vec<RepoId>>,
    /// The documents its agent is pointed at, replaced whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<Vec<Reference>>,
}

/// Answer to a question. Wire: `{"option_id":".."}` or `{"skip":true}`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "AnswerWire"))]
pub enum AnswerInput {
    Option(String),
    Skip,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
enum AnswerWire {
    Option { option_id: String },
    Skip { skip: bool },
}

impl Serialize for AnswerInput {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            AnswerInput::Option(id) => AnswerWire::Option {
                option_id: id.clone(),
            },
            AnswerInput::Skip => AnswerWire::Skip { skip: true },
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for AnswerInput {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match AnswerWire::deserialize(d)? {
            AnswerWire::Option { option_id } => Ok(AnswerInput::Option(option_id)),
            AnswerWire::Skip { skip: true } => Ok(AnswerInput::Skip),
            AnswerWire::Skip { skip: false } => {
                Err(serde::de::Error::custom("`skip` must be true"))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReviewAction {
    Accept,
    Edit(String),
    Drop,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentDefaults {
    pub queue_limit: Option<u32>,
    /// A record without `limits` (stored before they existed, or sent
    /// without them) reads as every limit off.
    #[serde(default)]
    pub limits: Limits,
    /// New agents and intents use it unless another is chosen; absent: Claude Code.
    #[serde(default)]
    pub program: AgentProgram,
    /// Each program's model and effort. A record without them (stored before
    /// they existed, or sent without them) reads as every program's own.
    #[serde(default)]
    pub programs: ProgramSettings,
    /// How new agents are kept apart. A record without it (stored before it
    /// existed, or sent without it) reads as the defaults.
    #[serde(default)]
    pub isolation: IsolationSettings,
}

/// The container memory a new container gets, in MB.
pub const DEFAULT_MEMORY_MB: u32 = 4096;
/// The memory a container may be given, in MB.
pub const MEMORY_MB: std::ops::RangeInclusive<u32> = 512..=65536;
/// The CPUs a new container gets.
pub const DEFAULT_CPUS: f32 = 2.0;
/// The fewest CPUs a container may be given.
pub const MIN_CPUS: f32 = 0.5;
/// The most CPUs a container may be given.
pub const MAX_CPUS: f32 = 64.0;
/// The most bytes of a container image's name.
pub const MAX_IMAGE_BYTES: usize = 255;
/// What container settings that are not valid are refused with.
pub const INVALID_ISOLATION_SETTINGS: &str = "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag.";

fn default_memory_mb() -> u32 {
    DEFAULT_MEMORY_MB
}

fn default_cpus() -> f32 {
    DEFAULT_CPUS
}

/// An image name: not empty, at most [`MAX_IMAGE_BYTES`], not starting with
/// `-`, only `A-Z a-z 0-9 . _ / : @ -`.
pub fn is_valid_image_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES || bytes[0] == b'-' {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b':' | b'@' | b'-'))
}

/// How the agents of the agent defaults are kept apart.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IsolationSettings {
    /// The isolation of a new agent on a repository with source control.
    #[serde(default)]
    pub default: Isolation,
    /// What a container is given.
    #[serde(default)]
    pub container: ContainerSettings,
    /// The sandbox a new agent may get, Strands Box's settings and the routes
    /// for secrets.
    #[serde(default)]
    pub sandbox: crate::sandbox::SandboxSettings,
}

/// What a container an agent runs in is given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ContainerSettings {
    /// The image a container runs; `None`: the one Helmsmith builds.
    #[serde(default)]
    pub image: Option<String>,
    /// Memory, in MB.
    #[serde(default = "default_memory_mb")]
    pub memory_mb: u32,
    /// CPUs, in steps of one half.
    #[serde(default = "default_cpus")]
    pub cpus: f32,
}

impl Default for ContainerSettings {
    fn default() -> Self {
        Self {
            image: None,
            memory_mb: DEFAULT_MEMORY_MB,
            cpus: DEFAULT_CPUS,
        }
    }
}

impl ContainerSettings {
    /// Memory in [`MEMORY_MB`]; CPUs finite, [`MIN_CPUS`] to [`MAX_CPUS`] and
    /// a multiple of 0.5; an image, when named, a valid name.
    pub fn is_valid(&self) -> bool {
        MEMORY_MB.contains(&self.memory_mb)
            && self.cpus.is_finite()
            && (MIN_CPUS..=MAX_CPUS).contains(&self.cpus)
            && (self.cpus * 2.0).fract() == 0.0
            && self.image.as_deref().is_none_or(is_valid_image_name)
    }
}

/// The model and effort of each agent program, in the agent defaults.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramSettings {
    #[serde(default)]
    pub claude_code: ProgramDefaults,
    #[serde(default)]
    pub agy: ProgramDefaults,
    #[serde(default)]
    pub codex: ProgramDefaults,
}

impl ProgramSettings {
    /// The model and effort of `program`.
    pub fn of(&self, program: AgentProgram) -> &ProgramDefaults {
        match program {
            AgentProgram::ClaudeCode => &self.claude_code,
            AgentProgram::Agy => &self.agy,
            AgentProgram::Codex => &self.codex,
        }
    }
}

/// One program's model and effort.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProgramDefaults {
    /// None: the provider's `default_model` when its manifest has one, else the program's own.
    #[serde(default)]
    pub model: Option<String>,
    /// None: the program's own.
    #[serde(default)]
    pub effort: Option<Effort>,
}

/// The most characters of a repository's folder name a prompt writes.
const NAME_CHARS: usize = 120;

/// `name` as a prompt writes it: one line with no hidden character
/// ([`line()`]) and no backtick, so it can neither start a line of its own
/// nor end a code span. Every ordinary name is written as it is.
pub fn name_text(name: &str) -> String {
    line(name, NAME_CHARS).replace('`', "'")
}

/// One working copy as a brief names it: its folder's name in the agent's
/// folder, its branch, and the branch it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyLine {
    pub name: String,
    pub branch: String,
    pub base: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{AgentId, FlowRunId, IntentId, ItemId, QuestionId, RepoId};

    fn item(status: ItemStatus) -> Item {
        Item {
            id: ItemId::new(),
            text: "x".into(),
            status,
            edited: false,
            intent_ref: None,
            fixed: false,
        }
    }

    fn question(answer: Answer) -> Question {
        Question {
            id: QuestionId::new(),
            text: "q".into(),
            options: vec![QuestionOption {
                id: "a".into(),
                label: "A".into(),
            }],
            answer,
        }
    }

    fn content() -> Content {
        Content {
            title: "T".into(),
            kind: IntentKind::Bug,
            current_behavior: String::new(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![],
            stories: vec![],
            depends_on: vec![],
        }
    }

    fn intent(phase: Phase, content: Content) -> Intent {
        let now = chrono::Utc::now();
        Intent {
            id: IntentId::new(),
            repo_id: RepoId::new(),
            more_repo_ids: Vec::new(),
            slug: "t".into(),
            state: IntentState::Draft,
            phase,
            seed: Seed {
                source: SeedSource::Text,
                text: "s".into(),
                kind: None,
            },
            content,
            agent_id: None,
            created_at: now,
            updated_at: now,
            queued_at: None,
            sent_at: None,
            resolved_at: None,
            last_start_error: None,
            base_branch: None,
            origin: None,
            program: None,
            flow_run_id: None,
            parent_intent_id: None,
            group_id: None,
            role: None,
            references: vec![],
            skills: vec![],
        }
    }

    /// An intent in review with the module's plain content.
    fn sample_intent() -> Intent {
        intent(Phase::Review, content())
    }

    #[test]
    fn a_flow_step_origin_has_its_wire_shape() {
        use serde_json::json;

        let run_id = FlowRunId::new();
        let mut step = sample_intent();
        step.origin = Some(IntentOrigin::FlowStep(FlowStepOrigin {
            run_id,
            node_id: "a".into(),
        }));
        assert_eq!(
            serde_json::to_value(&step).unwrap()["origin"],
            json!({"flow_step": {"run_id": run_id.to_string(), "node_id": "a"}})
        );
        assert_eq!(
            (
                step.feedback_origin(),
                step.record_origin(),
                step.operation_origin()
            ),
            (None, None, None)
        );
        assert_eq!(
            step.flow_step_origin()
                .map(|o| (o.run_id, o.node_id.as_str())),
            Some((run_id, "a"))
        );
        assert!(!step.from_outside_records());
        let back: Intent = serde_json::from_value(serde_json::to_value(&step).unwrap()).unwrap();
        assert_eq!(back, step);
    }

    #[test]
    fn an_intent_without_the_run_s_members_reads_as_before() {
        let mut written = serde_json::to_value(sample_intent()).unwrap();
        let members = written.as_object_mut().unwrap();
        assert!(!members.contains_key("flow_run_id") && !members.contains_key("parent_intent_id"));
        members.remove("flow_run_id");
        let read: Intent = serde_json::from_value(written).unwrap();
        assert_eq!((read.flow_run_id, read.parent_intent_id), (None, None));
        let again = serde_json::to_value(&read).unwrap();
        assert!(again.get("flow_run_id").is_none() && again.get("parent_intent_id").is_none());

        let mut with_run = sample_intent();
        with_run.flow_run_id = Some(FlowRunId::new());
        with_run.parent_intent_id = Some(IntentId::new());
        let back: Intent =
            serde_json::from_value(serde_json::to_value(&with_run).unwrap()).unwrap();
        assert_eq!(back, with_run);
    }

    #[test]
    fn an_origin_says_its_kind_on_the_wire() {
        use serde_json::json;

        let feedback = FeedbackOrigin {
            folder: "feedback/x".into(),
            branch: "feedback/x".into(),
            commit: "0123abcd".into(),
            idea: None,
        };
        let record = RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "github.com/octo/alpha#7".into(),
        };
        let mut from_feedback = intent(Phase::Review, content());
        from_feedback.origin = Some(feedback.clone().into());
        let mut from_record = intent(Phase::Review, content());
        from_record.origin = Some(IntentOrigin::Record(record.clone()));

        assert_eq!(
            serde_json::to_value(&from_feedback).unwrap()["origin"],
            json!({"feedback": {"folder": "feedback/x", "branch": "feedback/x", "commit": "0123abcd"}})
        );
        assert_eq!(
            serde_json::to_value(&from_record).unwrap()["origin"],
            json!({"record": {"plugin_id": "github", "resource": "issue", "id": "github.com/octo/alpha#7"}})
        );
        assert_eq!(
            (
                from_feedback.feedback_origin(),
                from_feedback.record_origin()
            ),
            (Some(&feedback), None)
        );
        assert_eq!(
            (from_record.feedback_origin(), from_record.record_origin()),
            (None, Some(&record))
        );
        for sent in [&from_feedback, &from_record] {
            let json = serde_json::to_string(sent).unwrap();
            assert_eq!(&serde_json::from_str::<Intent>(&json).unwrap(), sent);
        }
        // Changing a feedback origin changes the intent's; a record has none.
        from_feedback.feedback_origin_mut().unwrap().commit = "4567cdef".into();
        assert_eq!(from_feedback.feedback_origin().unwrap().commit, "4567cdef");
        assert!(from_record.feedback_origin_mut().is_none());
        // No origin is no member, and an explicit null reads as none.
        let none = intent(Phase::Review, content());
        let mut json = serde_json::to_value(&none).unwrap();
        assert!(json.get("origin").is_none());
        json["origin"] = serde_json::Value::Null;
        assert_eq!(serde_json::from_value::<Intent>(json).unwrap(), none);
    }

    #[test]
    fn an_operation_origin_is_outside_records_and_neither_feedback_nor_record() {
        let origin = IntentOrigin::Operation(OperationCallOrigin {
            call_id: OperationCallId::new(),
            operation_id: "github:triage".into(),
            label: "Triage".into(),
            records: vec![],
            record_count: 3,
        });
        let mut intent = sample_intent();
        assert!(!intent.from_outside_records());
        intent.origin = Some(origin.clone());
        assert!(intent.from_outside_records());
        assert!(intent.record_origin().is_none() && intent.feedback_origin().is_none());
        assert!(intent.feedback_origin_mut().is_none());
        assert_eq!(intent.operation_origin(), origin_of(&origin));
        let json = serde_json::to_string(&intent).unwrap();
        assert_eq!(serde_json::from_str::<Intent>(&json).unwrap(), intent);
        // A record's origin is outside records too; a feedback one is not.
        let mut from_record = sample_intent();
        from_record.origin = Some(IntentOrigin::Record(RecordRef {
            plugin_id: "github".into(),
            resource: "issue".into(),
            id: "github.com/octo/alpha#7".into(),
        }));
        assert!(from_record.from_outside_records() && from_record.operation_origin().is_none());
        let mut from_feedback = sample_intent();
        from_feedback.origin = Some(
            FeedbackOrigin {
                folder: "feedback/x".into(),
                branch: "feedback/x".into(),
                commit: "0123abcd".into(),
                idea: None,
            }
            .into(),
        );
        assert!(!from_feedback.from_outside_records());
    }

    fn origin_of(origin: &IntentOrigin) -> Option<&OperationCallOrigin> {
        match origin {
            IntentOrigin::Operation(o) => Some(o),
            _ => None,
        }
    }

    #[test]
    fn phase_json_shapes() {
        let failed = Phase::Failed {
            pass: 2,
            message: "boom".into(),
        };
        let json = serde_json::to_string(&failed).unwrap();
        assert_eq!(json, r#"{"kind":"failed","pass":2,"message":"boom"}"#);
        assert_eq!(serde_json::from_str::<Phase>(&json).unwrap(), failed);
        assert_eq!(
            serde_json::to_string(&Phase::Polishing { pass: 1 }).unwrap(),
            r#"{"kind":"polishing","pass":1}"#
        );
        assert_eq!(
            serde_json::to_string(&Phase::Review).unwrap(),
            r#"{"kind":"review"}"#
        );
    }

    #[test]
    fn answer_json_shapes() {
        let a = Answer::Option {
            option_id: "a".into(),
        };
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(json, r#"{"option":{"option_id":"a"}}"#);
        assert_eq!(serde_json::from_str::<Answer>(&json).unwrap(), a);
        assert_eq!(
            serde_json::to_string(&Answer::Unanswered).unwrap(),
            r#""unanswered""#
        );
        assert_eq!(
            serde_json::to_string(&Answer::Skipped).unwrap(),
            r#""skipped""#
        );
    }

    #[test]
    fn counters_over_mixed_content() {
        let mut c = content();
        c.criteria = vec![
            item(ItemStatus::Accepted),
            item(ItemStatus::Accepted),
            item(ItemStatus::Dropped),
        ];
        c.questions = vec![
            question(Answer::Skipped),
            question(Answer::Unanswered),
            question(Answer::Option {
                option_id: "a".into(),
            }),
        ];
        let n = c.counters();
        assert_eq!(n.criteria, (2, 3));
        assert_eq!(n.questions, (2, 3));
        assert_eq!(n.stories, (0, 0));
        assert_eq!(c.pending_count(), 0);
        assert_eq!(c.questions_open(), 1);
    }

    #[test]
    fn is_complete_content_requires_review_and_all_decided() {
        let mut c = content();
        c.criteria = vec![item(ItemStatus::Pending)];
        c.questions = vec![question(Answer::Unanswered)];
        let mut i = intent(Phase::Review, c);
        assert!(!i.is_complete_content());
        i.content.criteria[0].status = ItemStatus::Accepted;
        assert!(!i.is_complete_content());
        i.content.questions[0].answer = Answer::Skipped;
        assert!(i.is_complete_content());
        i.phase = Phase::Questions;
        assert!(!i.is_complete_content());
    }

    #[test]
    fn kinds_have_stable_wire_names() {
        let names = [
            "new_feature",
            "enhancement",
            "bug",
            "refactor",
            "maintenance",
            "task",
            "design",
            "plan",
        ];
        assert_eq!(IntentKind::ALL.len(), names.len());
        for (k, name) in IntentKind::ALL.into_iter().zip(names) {
            assert_eq!(serde_json::to_string(&k).unwrap(), format!("\"{name}\""));
            assert_eq!(k.wire_name(), name);
            assert_eq!(IntentKind::from_wire(k.wire_name()), Some(k));
        }
        assert_eq!(IntentKind::from_wire("feature"), None);
    }

    #[test]
    fn all_holds_eight_kinds_and_work_kinds_six() {
        assert_eq!(IntentKind::ALL.len(), 8);
        assert_eq!(IntentKind::WORK_KINDS.len(), 6);
        assert_eq!(IntentKind::ALL[..6], IntentKind::WORK_KINDS);
        assert_eq!(IntentKind::ALL[6..], [IntentKind::Design, IntentKind::Plan]);
        for k in IntentKind::ALL {
            assert_eq!(
                k.is_document(),
                matches!(k, IntentKind::Design | IntentKind::Plan),
                "{k:?}"
            );
            assert_eq!(
                k.is_document(),
                !IntentKind::WORK_KINDS.contains(&k),
                "{k:?}"
            );
        }
        assert_eq!(IntentKind::Design.document_file(), Some("design.md"));
        assert_eq!(IntentKind::Plan.document_file(), Some("plan.md"));
        assert_eq!(IntentKind::Bug.document_file(), None);
    }

    #[test]
    fn design_and_plan_round_trip_on_the_wire() {
        for (k, name) in [(IntentKind::Design, "design"), (IntentKind::Plan, "plan")] {
            assert_eq!(serde_json::to_string(&k).unwrap(), format!("\"{name}\""));
            assert_eq!(
                serde_json::from_str::<IntentKind>(&format!("\"{name}\"")).unwrap(),
                k
            );
            assert_eq!(IntentKind::from_wire(name), Some(k));
        }
    }

    #[test]
    fn old_seed_and_request_json_still_load() {
        let seed: Seed = serde_json::from_str(r#"{"source":"text","text":"s"}"#).unwrap();
        assert_eq!(seed.kind, None);
        let json = serde_json::to_value(&seed).unwrap();
        assert!(json.get("kind").is_none());

        let req: CreateIntentRequest =
            serde_json::from_str(r#"{"repo_id":null,"seed":{"text":"hi"}}"#).unwrap();
        assert_eq!(req.kind, None);
        // A request with no other repositories names none, and is sent without the member.
        assert_eq!(req.more_repo_ids, Vec::<RepoId>::new());
        assert!(serde_json::to_value(&req)
            .unwrap()
            .get("more_repo_ids")
            .is_none());

        let req = CreateIntentRequest {
            repo_id: None,
            kind: Some(IntentKind::Refactor),
            seed: SeedInput::Text("hi".into()),
            more_repo_ids: Vec::new(),
            references: vec![],
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["kind"], "refactor");
    }

    #[test]
    fn slugify_cases() {
        assert_eq!(slugify("Add dark-mode toggle!"), "add-dark-mode-toggle");
        assert_eq!(slugify("  "), "intent");
        assert_eq!(slugify("🎉🎉"), "intent");
        assert_eq!(slugify("A  B--C"), "a-b-c");
        assert_eq!(slugify("Café 2 été"), "caf-2-t");
        let long = slugify(&"word ".repeat(40));
        assert!(long.len() <= 48 && !long.ends_with('-'), "{long}");
        assert!(long.starts_with("word-word"));
        let one = slugify(&"x".repeat(200));
        assert_eq!(one.len(), 48);
    }

    #[test]
    fn request_and_input_wire_shapes() {
        let agent_id: AgentId = "6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10".parse().unwrap();
        let chat = SeedInput::Chat {
            agent_id,
            from_seq: Some(1),
            to_seq: None,
        };
        let json = serde_json::to_string(&chat).unwrap();
        assert_eq!(
            json,
            r#"{"chat":{"agent_id":"6f1d3a52-8c4e-4b7a-9e21-0d5c7f3b9a10","from_seq":1,"to_seq":null}}"#
        );
        assert_eq!(serde_json::from_str::<SeedInput>(&json).unwrap(), chat);
        let text = SeedInput::Text("hi".into());
        assert_eq!(serde_json::to_string(&text).unwrap(), r#"{"text":"hi"}"#);

        let opt = AnswerInput::Option("x".into());
        assert_eq!(serde_json::to_string(&opt).unwrap(), r#"{"option_id":"x"}"#);
        assert_eq!(
            serde_json::from_str::<AnswerInput>(r#"{"option_id":"x"}"#).unwrap(),
            opt
        );
        assert_eq!(
            serde_json::to_string(&AnswerInput::Skip).unwrap(),
            r#"{"skip":true}"#
        );
        assert_eq!(
            serde_json::from_str::<AnswerInput>(r#"{"skip":true}"#).unwrap(),
            AnswerInput::Skip
        );
        assert!(serde_json::from_str::<AnswerInput>(r#"{"skip":false}"#).is_err());
        assert!(serde_json::from_str::<AnswerInput>(r#"{}"#).is_err());

        assert_eq!(
            serde_json::to_string(&ReviewAction::Accept).unwrap(),
            r#""accept""#
        );
        assert_eq!(
            serde_json::to_string(&ReviewAction::Edit("t".into())).unwrap(),
            r#"{"edit":"t"}"#
        );
        assert_eq!(
            serde_json::to_string(&ReviewAction::Drop).unwrap(),
            r#""drop""#
        );

        let patch = Patch {
            title: Some("n".into()),
            ..Patch::default()
        };
        assert_eq!(serde_json::to_string(&patch).unwrap(), r#"{"title":"n"}"#);
        assert_eq!(serde_json::to_string(&Patch::default()).unwrap(), "{}");
        // An empty list is sent: it names none, where an absent one keeps the list.
        let clear = Patch {
            more_repo_ids: Some(Vec::new()),
            ..Patch::default()
        };
        assert_eq!(
            serde_json::to_string(&clear).unwrap(),
            r#"{"more_repo_ids":[]}"#
        );

        let req = CreateIntentRequest {
            repo_id: None,
            kind: None,
            seed: SeedInput::Text("hi".into()),
            more_repo_ids: Vec::new(),
            references: vec![],
        };
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(
            serde_json::from_str::<CreateIntentRequest>(&json).unwrap(),
            req
        );
        assert_eq!(IntentFilter::default().state, None);
        assert_eq!(
            serde_json::to_string(&AgentDefaults {
                queue_limit: Some(3),
                ..Default::default()
            })
            .unwrap(),
            r#"{"queue_limit":3,"limits":{"cpu_max_percent":null,"memory_min_free_gb":null,"disk_min_free_gb":null,"tokens_per_day":null,"tokens_per_week":null,"hold_on_plan_limit":false},"program":"claude_code","programs":{"claude_code":{"model":null,"effort":null},"agy":{"model":null,"effort":null},"codex":{"model":null,"effort":null}},"isolation":{"default":"worktree","container":{"image":null,"memory_mb":4096,"cpus":2.0},"sandbox":{"default":null,"strands_box":{"policy":"scoped","tools":["git"]},"routes":[]}}}"#
        );
        // A record stored before the limits existed reads as every limit off.
        let old: AgentDefaults = serde_json::from_str(r#"{"queue_limit":3}"#).unwrap();
        assert_eq!(old.queue_limit, Some(3));
        assert_eq!(old.limits, Limits::default());
    }

    #[test]
    fn the_isolation_settings_are_the_designs_json() {
        use serde_json::json;
        let settings = IsolationSettings::default();
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            json!({
                "default": "worktree",
                "container": {"image": null, "memory_mb": 4096, "cpus": 2.0},
                "sandbox": {"default": null, "strands_box": {"policy": "scoped", "tools": ["git"]}, "routes": []}
            })
        );
        assert_eq!(
            serde_json::from_value::<IsolationSettings>(json!({})).unwrap(),
            settings
        );
        assert_eq!(
            serde_json::from_value::<IsolationSettings>(
                json!({"container": {"image": "example/agent:2"}})
            )
            .unwrap(),
            IsolationSettings {
                default: Isolation::Worktree,
                container: ContainerSettings {
                    image: Some("example/agent:2".into()),
                    ..ContainerSettings::default()
                },
                sandbox: crate::sandbox::SandboxSettings::default(),
            }
        );
        // A member a later build adds is read past.
        let later: IsolationSettings =
            serde_json::from_value(json!({"default": "container", "sandbox": {"kind": "box"}}))
                .unwrap();
        assert_eq!(later.default, Isolation::Container);
    }

    #[test]
    fn agent_defaults_stored_before_the_isolation_read_its_defaults() {
        let d: AgentDefaults = serde_json::from_str(r#"{"queue_limit":3}"#).unwrap();
        assert_eq!(d.isolation, IsolationSettings::default());
    }

    #[test]
    fn container_settings_keep_the_designs_bounds() {
        let with = |memory_mb, cpus| ContainerSettings {
            image: None,
            memory_mb,
            cpus,
        };
        for (memory_mb, cpus) in [
            (512, 0.5),
            (65536, 64.0),
            (4096, 2.0),
            (4096, 1.5),
            (8192, 4.5),
        ] {
            assert!(with(memory_mb, cpus).is_valid(), "{memory_mb} {cpus}");
        }
        for (memory_mb, cpus) in [
            (511, 2.0),
            (65537, 2.0),
            (0, 2.0),
            (4096, 0.0),
            (4096, 0.25),
            (4096, 64.5),
            (4096, 1.2),
            (4096, -1.0),
            (4096, f32::NAN),
            (4096, f32::INFINITY),
        ] {
            assert!(!with(memory_mb, cpus).is_valid(), "{memory_mb} {cpus}");
        }
    }

    #[test]
    fn an_image_is_a_name_like_name_tag() {
        for good in [
            "helmsmith-agent:1",
            "example/agent:2",
            "registry.example:5000/team/agent@sha256:0123abcd",
            "a_b.c-d",
        ] {
            assert!(is_valid_image_name(good), "{good}");
        }
        assert!(is_valid_image_name(&"a".repeat(255)));
        assert!(!is_valid_image_name(&"a".repeat(256)));
        for bad in [
            "",
            "-rm",
            "agent tag",
            "agent;rm",
            "agent$x",
            "agent\n",
            "agént",
        ] {
            assert!(!is_valid_image_name(bad), "{bad:?}");
        }
        let image = |name: &str| ContainerSettings {
            image: Some(name.into()),
            ..ContainerSettings::default()
        };
        assert!(!image("-x").is_valid());
        assert!(!image("").is_valid());
        assert!(image("example/agent:2").is_valid());
        assert_eq!(
            INVALID_ISOLATION_SETTINGS,
            "The container settings are not valid: memory is 512 to 65536 MB, CPUs 0.5 to 64, and an image is a name like name:tag."
        );
    }

    #[test]
    fn agent_defaults_carry_a_program_and_each_program_s_model_and_effort() {
        let json = serde_json::json!({
            "queue_limit": 3, "limits": {}, "program": "claude_code",
            "programs": {"claude_code": {"model": null, "effort": null},
                         "agy": {"model": "gemini-4-carbon-low", "effort": null},
                         "codex": {"model": null, "effort": "high"}}});
        let read: AgentDefaults = serde_json::from_value(json).unwrap();
        assert_eq!(
            read.programs.of(AgentProgram::Agy).model.as_deref(),
            Some("gemini-4-carbon-low")
        );
        assert_eq!(
            read.programs.of(AgentProgram::Codex).effort,
            Some(Effort::High)
        );
        assert_eq!(
            serde_json::from_value::<AgentDefaults>(serde_json::to_value(&read).unwrap()).unwrap(),
            read
        );
        // A record stored before: Claude Code, every model and effort the program's own.
        let old: AgentDefaults =
            serde_json::from_value(serde_json::json!({"queue_limit": 2})).unwrap();
        assert_eq!(
            (old.program, old.programs),
            (AgentProgram::ClaudeCode, ProgramSettings::default())
        );
    }

    #[test]
    fn every_flow_type_round_trips() {
        use serde_json::json;

        let cases = [
            (json!({"type": "solo"}), FlowType::Solo),
            (
                json!({"type": "crew", "as": "goal"}),
                FlowType::Crew { r#as: CrewAs::Goal },
            ),
            (
                json!({"type": "crew", "as": "message"}),
                FlowType::Crew {
                    r#as: CrewAs::Message,
                },
            ),
            (
                json!({"type": "fleet", "flow_id": "upgrade-test-review"}),
                FlowType::Fleet {
                    flow_id: "upgrade-test-review".into(),
                },
            ),
        ];
        for (wire, flow_type) in cases {
            assert_eq!(
                serde_json::from_value::<FlowType>(wire.clone()).unwrap(),
                flow_type
            );
            assert_eq!(serde_json::to_value(&flow_type).unwrap(), wire);
        }
        assert_eq!(
            serde_json::from_value::<FlowType>(json!({"type": "crew"})).unwrap(),
            FlowType::Crew { r#as: CrewAs::Goal }
        );
        assert_eq!(FlowType::default(), FlowType::Solo);
        assert_eq!(FlowType::Solo.name(), Some(FlowTypeName::Solo));
        assert!(!FlowType::Solo.is_newer());
    }

    #[test]
    fn an_unknown_flow_type_reads_as_unknown() {
        use serde_json::json;

        let armada: FlowType =
            serde_json::from_value(json!({"type": "armada", "ships": 3})).unwrap();
        assert_eq!(armada, FlowType::Unknown);
        let council: FlowType =
            serde_json::from_value(json!({"type": "crew", "as": "council"})).unwrap();
        assert_eq!(
            council,
            FlowType::Crew {
                r#as: CrewAs::Unknown
            }
        );
        for newer in [armada, council] {
            assert!(newer.is_newer(), "{newer:?}");
            assert_eq!(newer.name(), None, "{newer:?}");
        }
    }

    /// Every word a schema allows at a place: its `const`s and `enum`s, in
    /// order, through its `oneOf`s.
    #[cfg(feature = "schema")]
    fn words_of(schema: &serde_json::Value) -> Vec<String> {
        let mut words: Vec<String> = Vec::new();
        if let Some(word) = schema["const"].as_str() {
            words.push(word.to_owned());
        }
        if let Some(listed) = schema["enum"].as_array() {
            words.extend(listed.iter().filter_map(|w| w.as_str().map(str::to_owned)));
        }
        if let Some(each) = schema["oneOf"].as_array() {
            words.extend(each.iter().flat_map(words_of));
        }
        words
    }

    #[cfg(feature = "schema")]
    #[test]
    fn unknown_is_listed_in_the_schema() {
        let flow_type = serde_json::to_value(schemars::schema_for!(FlowType)).unwrap();
        let tags: Vec<String> = flow_type["oneOf"]
            .as_array()
            .expect("FlowType's schema is one of its variants")
            .iter()
            .flat_map(|v| words_of(&v["properties"]["type"]))
            .collect();
        assert_eq!(tags, ["solo", "crew", "fleet", "unknown"], "{flow_type}");
        let crew_as = serde_json::to_value(schemars::schema_for!(CrewAs)).unwrap();
        assert_eq!(
            words_of(&crew_as),
            ["goal", "message", "unknown"],
            "{crew_as}"
        );
        assert_eq!(
            serde_json::to_value(FlowType::Unknown).unwrap(),
            serde_json::json!({"type": "unknown"})
        );
    }

    #[test]
    fn a_routine_origin_round_trips_and_is_found() {
        use crate::ids::{RoutineId, RoutineRunId};
        use serde_json::json;

        let run_id = RoutineRunId::new();
        let routine_id = RoutineId::new();
        let wire = json!({"routine": {
            "run_id": run_id, "routine_id": routine_id, "label": "Start of day",
            "automatic": true, "records": [], "record_count": 0
        }});
        let origin: IntentOrigin = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&origin).unwrap(), wire);
        let mut made = sample_intent();
        made.origin = Some(origin);
        let found = made.routine_origin().expect("the routine origin");
        assert_eq!(
            (found.run_id, found.routine_id, found.label.as_str()),
            (run_id, routine_id, "Start of day")
        );
        assert!(found.automatic);
        assert_eq!(
            (
                made.feedback_origin(),
                made.record_origin(),
                made.operation_origin(),
                made.flow_step_origin()
            ),
            (None, None, None, None)
        );
        assert!(made.feedback_origin_mut().is_none());
        assert!(!made.from_outside_records());
        if let Some(IntentOrigin::Routine(run)) = made.origin.as_mut() {
            run.record_count = 3;
        }
        assert!(made.from_outside_records());
        let back: Intent = serde_json::from_value(serde_json::to_value(&made).unwrap()).unwrap();
        assert_eq!(back, made);
    }

    #[test]
    fn a_routine_origin_s_model_and_effort_are_optional() {
        use crate::agent::Effort;
        use crate::ids::{RoutineId, RoutineRunId};
        use serde_json::json;

        let bare = json!({
            "run_id": RoutineRunId::new(), "routine_id": RoutineId::new(),
            "label": "Start of day", "automatic": true, "records": [], "record_count": 0
        });
        let read: RoutineRunOrigin = serde_json::from_value(bare.clone()).unwrap();
        assert_eq!((read.model.as_deref(), read.effort), (None, None));
        assert_eq!(serde_json::to_value(&read).unwrap(), bare, "no key written");
        let mut chosen = bare;
        chosen["model"] = json!("opus");
        chosen["effort"] = json!("high");
        let read: RoutineRunOrigin = serde_json::from_value(chosen.clone()).unwrap();
        assert_eq!(
            (read.model.as_deref(), read.effort),
            (Some("opus"), Some(Effort::High))
        );
        assert_eq!(serde_json::to_value(&read).unwrap(), chosen);
    }

    #[test]
    fn an_intent_without_a_program_uses_the_default_one() {
        let mut json = serde_json::to_value(sample_intent()).unwrap();
        assert_eq!(json["program"], serde_json::Value::Null);
        json.as_object_mut().unwrap().remove("program");
        assert_eq!(
            serde_json::from_value::<Intent>(json).unwrap().program,
            None
        );
    }
}

#[cfg(test)]
mod wire_compat_tests {
    use super::*;

    #[test]
    fn old_intent_and_item_json_still_load() {
        let id = IntentId::new();
        let repo = RepoId::new();
        let item = ItemId::new();
        let old = serde_json::json!({
            "id": id, "repo_id": repo, "slug": "s", "state": "draft",
            "phase": serde_json::to_value(Phase::Review).unwrap(),
            "seed": {"source": "text", "text": "t"},
            "content": {"title": "T", "kind": "bug", "current_behavior": "", "questions": [],
                "preconditions": [], "stories": [], "depends_on": [],
                "criteria": [{"id": item, "text": "c", "status": "pending", "edited": false, "intent_ref": null}]},
            "agent_id": null, "created_at": "2026-11-26T10:00:00Z", "updated_at": "2026-11-26T10:00:00Z",
            "queued_at": null, "sent_at": null, "resolved_at": null, "last_start_error": null
        });
        let got: Intent = serde_json::from_value(old).unwrap();
        assert_eq!(got.base_branch, None);
        assert_eq!(got.origin, None);
        assert_eq!(got.more_repo_ids, Vec::<RepoId>::new());
        assert!(!got.content.criteria[0].fixed);
        let back = serde_json::to_value(&got).unwrap();
        assert!(back.get("base_branch").is_none());
        assert!(back.get("origin").is_none());
        assert!(back["content"]["criteria"][0].get("fixed").is_none());
    }
}
